//! Native surfaces. A drawn control owns its hit rectangle and action.
//! Input uses the last rendered frame, including source names and scene ids.
use super::*;
pub mod channel;
mod input;
pub mod motion;
mod panel;
mod settings;
mod widgets;
pub use input::{cancel_drag, input, tick_hold};
use input::{Action, Scroll, Setting, Slider};
const SUB: u32 = 0x23201e;
const LINE: u32 = 0x34302e;
const MUTED: u32 = 0x978f8a;
const GREEN: u32 = 0xaddd78;
const RED: u32 = 0x8284ff;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Panel,
    Settings,
    Chat,
    Mixer,
    Editor,
}
impl View {
    fn for_window(h: HWND) -> Self {
        if h == SET.get() {
            Self::Settings
        } else {
            layout::view(h).unwrap_or(Self::Panel)
        }
    }
    pub fn size(self) -> (i32, i32) {
        match self {
            Self::Panel => (
                BW,
                FRAME
                    .lock()
                    .ok()
                    .and_then(|v| v.as_deref().map(panel::height))
                    .unwrap_or(panel::OFFLINE),
            ),
            Self::Settings => (SW, BH),
            Self::Chat => (336, 362),
            Self::Mixer => (336, 260),
            Self::Editor => (336, if layout::editing() { 214 } else { 56 }),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Area(i32, i32, i32, i32);
impl Area {
    fn contains(self, x: i32, y: i32) -> bool {
        let Self(l, t, w, h) = self;
        (l..l + w).contains(&x) && (t..t + h).contains(&y)
    }
}
#[derive(Clone, Debug)]
struct Hit {
    area: Area,
    action: Action,
}
#[derive(Default)]
struct Map {
    w: i32,
    h: i32,
    hits: Vec<Hit>,
    meters: Vec<panel::Meter>,
    scroll: Vec<(Area, Scroll)>,
}
thread_local! {
 static MAPS:RefCell<[Map;5]>=Default::default();
 static AUDIO_OFFSET:Cell<usize>=const{Cell::new(0)};
 static CHAT_OFFSET:Cell<usize>=const{Cell::new(0)};
 static SOURCE_OFFSET:Cell<usize>=const{Cell::new(0)};
 static FILTER_OFFSET:Cell<usize>=const{Cell::new(0)};
 static RULE_OFFSET:Cell<usize>=const{Cell::new(0)};
}
struct Canvas {
    dc: HDC,
    cursor: (i32, i32),
    map: Map,
}
impl Canvas {
    fn fill(&self, a: Area, c: u32, r: i32) {
        unsafe { rect(self.dc, a.0, a.1, a.2, a.3, c, r * 2) }
    }
    fn line(&self, x: i32, y: i32, w: i32) {
        self.fill(Area(x, y, w, 1), LINE, 0)
    }
    fn label(&self, x: i32, y: i32, w: i32, s: &str, c: u32, size: i32) {
        unsafe { aligned(self.dc, x, y, w, s, c, size, DT_LEFT) }
    }
    fn center(&self, x: i32, y: i32, w: i32, s: &str, c: u32, size: i32) {
        unsafe { aligned(self.dc, x, y, w, s, c, size, DT_CENTER) }
    }
    fn right(&self, x: i32, y: i32, w: i32, s: &str, c: u32, size: i32) {
        unsafe { aligned(self.dc, x, y, w, s, c, size, DT_RIGHT) }
    }
    fn glyph(&self, x: i32, y: i32, s: &str, c: u32, size: i32) {
        self.center(x - 15, y, 30, s, c, size)
    }
    fn over(&self, a: Area) -> bool {
        a.contains(self.cursor.0, self.cursor.1)
    }
    fn add(&mut self, area: Area, action: Action) -> bool {
        self.map.hits.push(Hit { area, action });
        self.over(area)
    }
    fn hover(&self, a: Area) -> f32 {
        ease(self.dc, a.0, a.1, self.over(a) as u8 as f32)
    }
    fn icon(&mut self, x: i32, y: i32, s: &str, c: u32, act: Action) {
        let a = Area(x - 16, y - 16, 32, 32);
        self.add(a, act);
        let v = self.hover(a);
        if v > 0.01 {
            self.fill(a, blend(BG, HOVER, v), 8)
        }
        self.glyph(x, y, s, blend(c, FG, v), 16)
    }
    fn button(&mut self, a: Area, s: &str, selected: bool, action: Action) {
        self.add(a, action);
        let h = self.hover(a);
        self.fill(
            a,
            blend(if selected { accent_bg() } else { BAR }, HOVER, h * 0.68),
            8,
        );
        self.center(
            a.0 + 6,
            a.1 + a.3 / 2,
            a.2 - 12,
            s,
            if selected { accent() } else { FG },
            14,
        )
    }
    fn switch(&mut self, x: i32, y: i32, w: i32, s: &str, on: bool, action: Action) {
        let a = Area(x, y - 17, w, 34);
        self.add(a, action);
        self.label(x, y, w - 56, s, blend(FG, accent(), self.hover(a)), 14);
        let k = ease(self.dc, x + w - 37, y, if on { 1. } else { 0. });
        self.fill(
            Area(x + w - 38, y - 11, 38, 22),
            blend(HOVER, accent(), k),
            11,
        );
        self.fill(
            Area(x + w - 35 + (16. * k) as i32, y - 8, 16, 16),
            blend(FG, BG, k),
            8,
        )
    }
    fn track(&mut self, x: i32, y: i32, w: i32, v: f32, kind: Slider, muted: bool) {
        let a = Area(x - 6, y - 9, w + 12, 19);
        let over = self.over(a) || input::moving(&kind);
        let v = input::display(&kind, v.clamp(0., 1.));
        self.add(a, Action::Slide(kind, x, w));
        let k = (v * w as f32).round() as i32;
        self.fill(Area(x, y - 2, w, 4), HOVER, 2);
        self.fill(
            Area(x, y - 2, k, 4),
            if muted { MUTED } else { accent() },
            2,
        );
        let r = if over { 7 } else { 5 };
        self.fill(Area(x + k - r, y - r, 2 * r, 2 * r), FG, r);
    }
    fn pager(
        &mut self,
        right: i32,
        y: i32,
        offset: usize,
        count: usize,
        visible: usize,
        scroll: Scroll,
    ) {
        if count <= visible {
            return;
        }
        self.right(
            right - 146,
            y,
            72,
            &format!("{} / {}", offset / visible + 1, count.div_ceil(visible)),
            GREY,
            12,
        );
        for (x, back, enabled, s) in [
            (right - 50, true, offset > 0, "\u{e76b}"),
            (right - 16, false, offset + visible < count, "\u{e76c}"),
        ] {
            if enabled {
                self.icon(x, y, s, FG, Action::Page(scroll, back))
            } else {
                self.glyph(x, y, s, HOVER, 15)
            }
        }
    }
}
unsafe fn draw(dc: HDC, view: View, size: (i32, i32), cursor: (i32, i32)) -> Map {
    let (w, h) = size;
    SetMapMode(dc, 8);
    SetWindowExtEx(dc, w, h, null_mut());
    SetViewportExtEx(dc, w * 2, h * 2, null_mut());
    let mut c = Canvas {
        dc,
        cursor,
        map: Map {
            w,
            h,
            ..Default::default()
        },
    };
    c.fill(Area(0, 0, w, h), BG, 0);
    let data = if matches!(view, View::Editor | View::Chat) {
        None
    } else {
        snapshot()
    };
    match view {
        View::Panel => panel::draw(&mut c, data.as_deref()),
        View::Settings => settings::draw(&mut c, data.as_deref()),
        _ => widgets::draw(&mut c, view, data.as_deref()),
    }
    SetMapMode(dc, 1);
    c.map
}
// A level change only invalidates the meter strips. The scene image and
// label glyphs stay in the cached back buffer between full updates.
pub unsafe fn invalidate_meters(h: HWND, view: View) {
    let mut client = RECT::default();
    if GetClientRect(h, &mut client) == 0 {
        return;
    }
    MAPS.with_borrow_mut(|maps| {
        let m = &mut maps[view as usize];
        if m.w == 0 || m.h == 0 {
            return;
        }
        for meter in &mut m.meters {
            if !meter.changed() {
                continue;
            }
            let r = RECT {
                left: (m.w - 116) * client.right / m.w,
                top: (meter.y + 4) * client.bottom / m.h,
                right: (m.w - 16) * client.right / m.w + 1,
                bottom: (meter.y + 16) * client.bottom / m.h + 1,
            };
            InvalidateRect(h, &r, 0);
        }
    });
}
pub unsafe fn paint(h: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dst = BeginPaint(h, &mut ps);
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    let v = View::for_window(h);
    let (w, ht) = v.size();
    if let Some(dc) = buffer(dst, v as usize, w * 2, ht * 2) {
        let partial = ps.rcPaint.left > r.right / 2
            && MAPS.with_borrow(|maps| {
                let m = &maps[v as usize];
                if m.meters.is_empty() || m.w != w || m.h != ht {
                    return false;
                }
                SetMapMode(dc, 8);
                SetWindowExtEx(dc, w, ht, null_mut());
                SetViewportExtEx(dc, w * 2, ht * 2, null_mut());
                for meter in &m.meters {
                    meter.draw(dc, w);
                }
                SetMapMode(dc, 1);
                true
            });
        if !partial {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            ScreenToClient(h, &mut pt);
            let map = draw(
                dc,
                v,
                (w, ht),
                (pt.x * w / r.right.max(1), pt.y * ht / r.bottom.max(1)),
            );
            MAPS.with_borrow_mut(|maps| maps[v as usize] = map);
        }
        SetStretchBltMode(dst, HALFTONE);
        SetBrushOrgEx(dst, 0, 0, null_mut());
        let p = ps.rcPaint;
        if partial && r.right > 0 && r.bottom > 0 {
            let sx = |x| (x * 2 * w + r.right / 2) / r.right;
            let sy = |y| (y * 2 * ht + r.bottom / 2) / r.bottom;
            StretchBlt(
                dst,
                p.left,
                p.top,
                p.right - p.left,
                p.bottom - p.top,
                dc,
                sx(p.left),
                sy(p.top),
                sx(p.right) - sx(p.left),
                sy(p.bottom) - sy(p.top),
                SRCCOPY,
            );
        } else {
            StretchBlt(
                dst,
                0,
                0,
                r.right,
                r.bottom,
                dc,
                0,
                0,
                w * 2,
                ht * 2,
                SRCCOPY,
            );
        }
    }
    EndPaint(h, &ps);
}

#[cfg(test)]
mod tests;

use super::*;
pub(super) unsafe fn rect(dc: HDC, x: i32, y: i32, w: i32, h: i32, col: u32, r: i32) {
    if w <= 0 || h <= 0 {
        return;
    }
    let b = GetStockObject(DC_BRUSH);
    SetDCBrushColor(dc, col);
    let a = SelectObject(dc, b);
    let pen = SelectObject(dc, GetStockObject(NULL_PEN));
    RoundRect(dc, x, y, x + w + 1, y + h + 1, r, r);
    SelectObject(dc, pen);
    SelectObject(dc, a);
}
struct BackBuffer {
    size: (i32, i32),
    dc: HDC,
    bitmap: HBITMAP,
    original: HGDIOBJ,
}
impl Drop for BackBuffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.original);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
#[derive(Default)]
struct UiResources {
    buffers: [Option<BackBuffer>; 6],
    fonts: HashMap<(i32, bool), HFONT>,
    transitions: HashMap<(usize, i32, i32), (Instant, f32)>,
}
impl Drop for UiResources {
    fn drop(&mut self) {
        for (_, font) in self.fonts.drain() {
            unsafe {
                DeleteObject(font);
            }
        }
    }
}
thread_local! {
    static UI_RES:std::cell::RefCell<UiResources>=Default::default();
}
pub(super) unsafe fn buffer(dst: HDC, slot_id: usize, width: i32, height: i32) -> Option<HDC> {
    UI_RES.with_borrow_mut(|res| {
        let slot = &mut res.buffers[slot_id];
        if let Some(b) = slot.as_ref().filter(|b| b.size == (width, height)) {
            return Some(b.dc);
        }
        let dc = CreateCompatibleDC(dst);
        if dc.is_null() {
            return None;
        }
        let bitmap = CreateCompatibleBitmap(dst, width, height);
        if bitmap.is_null() {
            DeleteDC(dc);
            return None;
        }
        let original = SelectObject(dc, bitmap);
        if original.is_null() {
            DeleteObject(bitmap);
            DeleteDC(dc);
            return None;
        }
        *slot = Some(BackBuffer {
            size: (width, height),
            dc,
            bitmap,
            original,
        });
        Some(dc)
    })
}
pub(super) fn ease(dc: HDC, x: i32, y: i32, goal: f32) -> f32 {
    UI_RES.with_borrow_mut(|res| {
        let now = Instant::now();
        let (last, v) = res
            .transitions
            .entry((dc as usize, x, y))
            .or_insert((now, goal));
        let dt = now.duration_since(*last).as_secs_f32().min(0.024);
        *last = now;
        if MS.get() == 0 {
            *v = goal
        } else {
            *v += (goal - *v) * (1.0 - (-dt * 34.0).exp());
        }
        if (goal - *v).abs() < 0.002 {
            *v = goal
        }
        *v
    })
}
pub(super) fn blend(a: u32, b: u32, t: f32) -> u32 {
    let ch = |v: u32, k: u32| ((v >> k) & 255) as f32;
    [0, 8, 16].into_iter().fold(0, |v, k| {
        v | (((ch(a, k) * (1. - t) + ch(b, k) * t).round() as u32) << k)
    })
}
pub(super) unsafe fn ui_font(size: i32, s: &str) -> HFONT {
    let glyph = s.starts_with(|c: char| (0xe000..=0xf8ff).contains(&(c as u32)));
    UI_RES.with_borrow_mut(|res| {
        *res.fonts
            .entry((size, glyph))
            .or_insert_with(|| make_font(size, s))
    })
}
unsafe fn make_font(size: i32, s: &str) -> HFONT {
    CreateFontW(
        -size,
        0,
        0,
        0,
        if size >= 15 && !s.starts_with(|c: char| (0xe000..=0xf8ff).contains(&(c as u32))) {
            600
        } else {
            400
        },
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        wide(
            if s.starts_with(|c: char| (0xe000..=0xf8ff).contains(&(c as u32))) {
                "Segoe MDL2 Assets"
            } else if size > 14 {
                "Segoe UI Variable Display"
            } else {
                "Segoe UI Variable Text"
            },
        )
        .as_ptr(),
    )
}
pub(super) unsafe fn aligned(
    dc: HDC,
    x: i32,
    y: i32,
    w: i32,
    s: &str,
    col: u32,
    size: i32,
    align: u32,
) {
    let font = ui_font(size, s);
    let old = SelectObject(dc, font);
    SetTextColor(dc, col);
    SetBkMode(dc, 1);
    DrawTextW(
        dc,
        wide(s).as_ptr(),
        -1,
        &mut RECT {
            left: x,
            top: y - 14,
            right: x + w,
            bottom: y + 14,
        },
        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX | align,
    );
    SelectObject(dc, old);
}

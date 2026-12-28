//! Fade each tool window independently. A second click reverses from the
//! current opacity. The timer runs only while a surface is changing.
use super::*;
#[derive(Clone, Copy)]
struct Fade {
    at: Instant,
    from: f32,
    to: f32,
}
impl Fade {
    fn value(self) -> (f32, bool) {
        let ms = MS.get().min(250) as f32 * if self.to == 0. { 0.65 } else { 1. };
        let t = (self.at.elapsed().as_secs_f32() * 1000. / ms.max(1.)).min(1.);
        if t >= 1. || ms == 0. {
            return (self.to, true);
        }
        (
            self.from + (self.to - self.from) * (1. - (1. - t).powi(3)),
            false,
        )
    }
}
thread_local! {
 static FADES:RefCell<HashMap<HWND,Fade>>=RefCell::new(HashMap::new());
 static REPAINT:RefCell<HashMap<HWND,Instant>>=RefCell::new(HashMap::new());
}
pub unsafe fn shown(h: HWND) -> bool {
    FADES
        .with_borrow(|a| a.get(&h).map(|f| f.to > 0.))
        .unwrap_or_else(|| IsWindowVisible(h) != 0)
}
pub unsafe fn animate(h: HWND) {
    if MS.get() == 0 {
        return;
    }
    let start = REPAINT.with_borrow_mut(|a| a.insert(h, Instant::now()).is_none());
    if start {
        SetTimer(PANEL.get(), 5, 15, None);
    }
}
pub unsafe fn show(h: HWND, on: bool) {
    if h.is_null() {
        return;
    }
    if shown(h) != on {
        let from = FADES
            .with_borrow(|a| a.get(&h).map(|f| f.value().0))
            .unwrap_or(if on { 0. } else { 1. });
        if MS.get() > 0 {
            FADES.with_borrow_mut(|a| {
                a.insert(
                    h,
                    Fade {
                        at: Instant::now(),
                        from,
                        to: if on { 1. } else { 0. },
                    },
                )
            });
            SetLayeredWindowAttributes(h, 0, (255. * from) as u8, LWA_ALPHA);
            SetTimer(PANEL.get(), 5, 15, None);
        } else {
            FADES.with_borrow_mut(|a| a.remove(&h));
            SetLayeredWindowAttributes(h, 0, 255, LWA_ALPHA);
            if !on {
                ShowWindow(h, SW_HIDE);
            }
        }
    }
    if on {
        SetWindowPos(
            h,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        InvalidateRect(h, null(), 0);
    }
}
pub unsafe fn tick() {
    let mut done = Vec::new();
    FADES.with_borrow_mut(|a| {
        a.retain(|&h, f| {
            let (k, end) = f.value();
            SetLayeredWindowAttributes(h, 0, (255. * k) as u8, LWA_ALPHA);
            if end && f.to == 0. {
                done.push(h)
            }
            !end
        })
    });
    for h in done {
        ShowWindow(h, SW_HIDE);
    }
    REPAINT.with_borrow_mut(|a| {
        a.retain(|&h, t| {
            if IsWindowVisible(h) == 0 {
                return false;
            }
            InvalidateRect(h, null(), 0);
            t.elapsed().as_millis() < MS.get().min(185) as u128
        })
    });
    if FADES.with_borrow(HashMap::is_empty) && REPAINT.with_borrow(HashMap::is_empty) {
        KillTimer(PANEL.get(), 5);
    }
}

//! Persistent, non-activating prompts. The island owns the clock and display selection.
use super::*;
use crate::diagnostics::{is_enabled, ImportantRun};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Prompt {
    Fertilizer(u64),
}
impl Prompt {
    fn text(self) -> &'static str {
        match self {
            Self::Fertilizer(_) => "肥料发酵完成",
        }
    }
    fn confirm(self) {
        match self {
            Self::Fertilizer(end) => {
                if end > now_ms() || STATE.with_borrow(|s| s.deadline) != Some(end) {
                    log("ignored", "stale");
                    return;
                }
                if !CONFIRM.with(|cb| cb.get().is_some_and(|emit| emit(end))) {
                    log("retry", "delivery_failed");
                    return;
                }
                finish("complete", "confirmation_sent");
                let _ = change(|s| {
                    if s.deadline == Some(end) {
                        s.deadline = None;
                    }
                });
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Card {
    prompt: Prompt,
    x: i32,
    y: i32,
    dpi: i32,
    dark: bool,
}
impl Card {
    fn new(prompt: Prompt, screen: RECT, dpi: i32, dark: bool) -> Self {
        let w = screen.right - screen.left;
        let h = screen.bottom - screen.top;
        let dpi = dpi.min(w * 96 / 284).min(h * 96 / 212).max(1);
        let (width, height) = paint::important_size(dpi);
        // The centre of the card lies on the upper golden section of the entire screen.
        Self {
            prompt,
            x: screen.left + w / 2 - width / 2,
            y: screen.top + (h as f64 * 0.381_966_011_25).round() as i32 - height / 2,
            dpi,
            dark,
        }
    }
    fn hit(self, lp: LPARAM) -> bool {
        let x = lp as i16 as i32;
        let y = (lp >> 16) as i16 as i32;
        paint::important_hit(self.dpi, x, y)
    }
}
thread_local! {
    static HWND_ALERT: Cell<HWND> = const { Cell::new(null_mut()) };
    static CARD: Cell<Option<Card>> = const { Cell::new(None) };
    static PRESSED: Cell<bool> = const { Cell::new(false) };
    static RUN: RefCell<Option<ImportantRun>> = const { RefCell::new(None) };
}
fn log(event: &'static str, reason: &'static str) {
    if is_enabled() {
        RUN.with_borrow_mut(|run| run.get_or_insert_with(ImportantRun::new).log(event, reason));
    }
}
fn finish(event: &'static str, reason: &'static str) {
    if let Some(mut run) = RUN.take() {
        run.log(event, reason);
    }
}
pub(super) fn stop(reason: &'static str) {
    finish("stop", reason);
}
pub(super) fn schedule(previous: Option<u64>, next: Option<u64>) {
    if previous.is_some() {
        stop(if next.is_some() {
            "rescheduled"
        } else {
            "cleared"
        });
    }
    if next.is_some() {
        log("start", "scheduled");
    }
}
unsafe fn disarm(hwnd: HWND) {
    PRESSED.set(false);
    if !hwnd.is_null() && GetCapture() == hwnd {
        ReleaseCapture();
    }
}
pub(super) unsafe fn hide() {
    let hwnd = HWND_ALERT.get();
    if CARD.take().is_some() {
        disarm(hwnd);
        ShowWindow(hwnd, SW_HIDE);
    }
}
pub(super) unsafe fn wait(reason: &'static str) {
    hide();
    log("waiting", reason);
}
pub(super) unsafe fn close() {
    hide();
    let hwnd = HWND_ALERT.replace(null_mut());
    if !hwnd.is_null() {
        DestroyWindow(hwnd);
    }
}
pub(super) unsafe fn show(prompt: Prompt, screen: RECT, dpi: i32, dark: bool) {
    let card = Card::new(prompt, screen, dpi, dark);
    if CARD.get() == Some(card) {
        return;
    }
    let mut hwnd = HWND_ALERT.get();
    if hwnd.is_null() {
        let Ok(window) = create_overlay(w!("PlanetToolboxImportant"), Some(proc), 0) else {
            log("retry", "create_failed");
            return;
        };
        hwnd = window;
        exclude(hwnd);
        HWND_ALERT.set(hwnd);
    }
    disarm(hwnd);
    let (width, height) = paint::important_size(card.dpi);
    let diameter = 36 * card.dpi / 96;
    let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
    if SetWindowRgn(hwnd, region, 0) == 0 {
        DeleteObject(region);
    }
    CARD.set(Some(card));
    if SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        card.x,
        card.y,
        width,
        height,
        SWP_NOACTIVATE | SWP_NOCOPYBITS,
    ) == 0
    {
        hide();
        log("retry", "placement_failed");
        return;
    }
    InvalidateRect(hwnd, null(), 0);
    #[cfg(not(test))]
    {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if IsWindowVisible(hwnd) == 0 {
            hide();
            log("retry", "show_failed");
            return;
        }
    }
    UpdateWindow(hwnd);
    log("shown", "due");
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_CLOSE => 0,
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let over_button = GetCursorPos(&mut pt) != 0
                && CARD.get().is_some_and(|card| {
                    paint::important_hit(card.dpi, pt.x - card.x, pt.y - card.y)
                });
            SetCursor(LoadCursorW(
                null_mut(),
                if over_button { IDC_HAND } else { IDC_ARROW },
            ));
            1
        }
        WM_LBUTTONDOWN => {
            if CARD.get().is_some_and(|card| card.hit(lp)) {
                SetCapture(hwnd);
                PRESSED.set(true);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            disarm(hwnd);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONUP => {
            let pressed = PRESSED.get();
            disarm(hwnd);
            if let Some(card) = CARD.get().filter(|card| pressed && card.hit(lp)) {
                card.prompt.confirm();
            }
            0
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            if let Some(card) = CARD.get() {
                paint::important(dc, card.prompt.text(), card.dpi, card.dark, PRESSED.get());
            }
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
#[cfg(test)]
pub(super) fn visible() -> bool {
    CARD.get().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centred_on_upper_golden_section_with_negative_and_odd_monitor_origins() {
        for (x, y, w, h, dpi) in [
            (0, 0, 1920, 1080, 96),
            (-2561, -300, 2561, 1441, 144),
            (1920, -1080, 3840, 2160, 192),
            (0, 0, 720, 800, 192),
            (0, 0, 360, 400, 192),
        ] {
            let r = RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            };
            let card = Card::new(Prompt::Fertilizer(1), r, dpi, false);
            let (width, height) = paint::important_size(card.dpi);
            assert_eq!(card.x + width / 2, x + w / 2);
            let offset = (card.y - y + height / 2) as f64;
            assert!((offset - h as f64 * 0.381966).abs() <= 0.51);
            assert!(card.x >= x && card.x + width <= x + w);
            assert!(card.y >= y && card.y + height <= y + h);
            assert!(paint::important_hit(card.dpi, width / 2, height * 3 / 4));
            assert!(!paint::important_hit(card.dpi, width / 2, height / 2));
        }
    }

    #[test]
    fn due_prompt_survives_hiding_and_requires_a_full_click_on_the_current_button() {
        unsafe {
            let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            TEST_SCREEN.set(Some(null_mut()));
            let attempts = std::rc::Rc::new(Cell::new(0));
            let count = attempts.clone();
            on_confirm(move |end| {
                count.set(count.get() + 1);
                count.get() == 2 && end == 2
            });
            fertilizer_set(Some(1)).unwrap();
            assert!(!visible());
            TEST_SCREEN.set(Some(monitor));
            assert!(continuous(true));
            assert!(!visible());
            assert!(continuous(false));
            assert!(visible());
            assert!(VIEW.with_borrow(Option::is_none));
            let hwnd = HWND_ALERT.get();
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            assert_ne!(style & WS_EX_NOACTIVATE, 0);
            assert_ne!(style & WS_EX_TOPMOST, 0);
            assert_eq!(style & WS_EX_TRANSPARENT, 0);
            assert_eq!(
                SendMessageW(hwnd, WM_MOUSEACTIVATE, 0, 0),
                MA_NOACTIVATE as isize
            );
            let mut r = RECT::default();
            assert_ne!(GetWindowRect(hwnd, &mut r), 0);
            let (w, h) = paint::important_size(CARD.get().unwrap().dpi);
            assert_eq!((r.right - r.left, r.bottom - r.top), (w, h));
            let at = |y| ((y as isize) << 16) | (w / 2) as isize;
            let btn = at(h * 3 / 4);
            let body = at(h / 2);
            let send = |msg, xy| SendMessageW(hwnd, msg, 0, xy);
            send(WM_CLOSE, 0);
            send(WM_LBUTTONUP, btn);
            send(WM_LBUTTONDOWN, body);
            send(WM_LBUTTONUP, btn);
            send(WM_LBUTTONDOWN, btn);
            send(WM_LBUTTONUP, body);
            send(WM_LBUTTONDOWN, btn);
            {
                let _hidden = hide_for_capture();
                assert!(!visible());
            }
            send(WM_LBUTTONUP, btn);
            assert!(visible());
            TEST_SCREEN.set(Some(null_mut()));
            refresh();
            assert!(!visible());
            TEST_SCREEN.set(Some(monitor));
            change(|s| s.dark = true).unwrap();
            assert!(CARD.get().unwrap().dark);
            send(WM_LBUTTONDOWN, btn);
            fertilizer_set(Some(2)).unwrap();
            send(WM_LBUTTONUP, btn);
            Prompt::Fertilizer(1).confirm();
            assert_eq!(attempts.get(), 0);
            Notice::General.notify("普通消息", 5000);
            assert!(visible());
            for _ in 0..10 {
                refresh();
            }
            send(WM_LBUTTONDOWN, btn);
            send(WM_LBUTTONUP, btn);
            assert_eq!(attempts.get(), 1);
            assert!(visible());
            send(WM_LBUTTONDOWN, btn);
            send(WM_LBUTTONUP, btn);
            assert_eq!(attempts.get(), 2);
            assert!(STATE.with_borrow(|s| s.deadline.is_none()));
            assert!(!visible());
            assert_eq!(IsWindow(hwnd), 0);
            assert!(VIEW.with_borrow(Option::is_some));
            dismiss();
            assert!(WINDOW.get().is_null());
        }
    }
}

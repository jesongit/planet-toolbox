//! On-demand WGC/GDI source. Only post-request frames can authorize input.
//! For the optimized, isolated CPU comparison see scaler.rs.
use crate::{
    codex::win,
    diagnostics::{self as diag, Feature, Reason},
};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::GetWindowThreadProcessId,
};

pub(crate) mod scaler;
use scaler::{Area, Scaler, H, W};
const MAX_AGE: Duration = Duration::from_millis(500);
const CHANGED: &str = "窗口位置或尺寸变化，已停止采集";
const BAD: &str = "请使用至少 1280×720 的 16:9 游戏窗口";

pub(crate) struct Capture<'a> {
    pub(crate) reel_timing: Option<(Duration, Duration)>,
    pub(crate) bgra: &'a [u8],
    pub(crate) captured: Instant,
    pub(crate) seq: u64,
    // Original top-down BGRX and its absolute desktop coordinates.
    pub(crate) raw: &'a [u8],
    pub(crate) rect: RECT,
}

pub(crate) struct Source {
    reader: win::WindowReader,
    usage: win::CaptureUse,
    target: Vec<u8>,
    hwnd: HWND,
    pid: u32,
    rect: RECT,
    scale: Scaler,
    seq: u64,
    protected: Option<fn(RECT) -> Option<RECT>>,
}
impl Source {
    pub(crate) fn new(hwnd: HWND, rect: RECT) -> Result<Self, &'static str> {
        let (w, h) = dimensions(rect)?;
        Self::bind(hwnd, rect, None, Scaler::new(w, h))
    }
    pub(crate) fn shop(hwnd: HWND, rect: RECT) -> Result<Self, &'static str> {
        let mut source = Self::new(hwnd, rect)?;
        source.usage = win::CaptureUse::Shop;
        Ok(source)
    }
    pub(crate) fn cooking(hwnd: HWND, rect: RECT) -> Result<Self, &'static str> {
        let mut source = Self::new(hwnd, rect)?;
        source.usage = win::CaptureUse::Cooking;
        Ok(source)
    }
    pub(crate) fn reel(hwnd: HWND, rect: RECT) -> Result<Self, &'static str> {
        let mut source = Self::new(hwnd, rect)?;
        source.usage = win::CaptureUse::Reel;
        Ok(source)
    }
    pub(crate) fn with_region(
        hwnd: HWND,
        rect: RECT,
        protected: Option<fn(RECT) -> Option<RECT>>,
        dialogue: bool,
        skip: bool,
        gather: bool,
    ) -> Result<Self, &'static str> {
        let (w, h) = dimensions(rect)?;
        Self::bind(
            hwnd,
            rect,
            protected,
            Scaler::assists(w, h, protected.is_some(), dialogue, skip).gather(gather),
        )
    }
    fn bind(
        hwnd: HWND,
        rect: RECT,
        protected: Option<fn(RECT) -> Option<RECT>>,
        scale: Scaler,
    ) -> Result<Self, &'static str> {
        let mut pid = 0;
        if hwnd.is_null() || unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } == 0 || pid == 0 {
            return Err(CHANGED);
        }
        let source = Self {
            reader: win::WindowReader::default(),
            usage: win::CaptureUse::Realtime,
            target: vec![0; W * H * 4],
            hwnd,
            pid,
            rect,
            scale,
            protected,
            seq: 0,
        };
        validate(hwnd, pid, rect, protected)?;
        Ok(source)
    }
    pub(crate) fn next(&mut self) -> Result<Option<Capture<'_>>, &'static str> {
        self.next_with_raw(None)
    }
    pub(crate) fn next_with_raw(
        &mut self,
        extra: Option<RECT>,
    ) -> Result<Option<Capture<'_>>, &'static str> {
        let check = || {
            validate(self.hwnd, self.pid, self.rect, self.protected)
                .inspect_err(|_| diag::blocked(Feature::Capture, Reason::Blocked))
        };
        let (rect, area) = capture_area(self.rect, self.scale.crop, extra)?;
        let logging = diag::is_enabled();
        let started = Instant::now();
        // These consumers need only the scaled plane. Packed WGC rows can
        // avoid a second full-frame copy. Padded rows still use the safe copy.
        let direct = matches!(self.usage, win::CaptureUse::Cooking | win::CaptureUse::Reel)
            && extra.is_none();
        let mut copied = None;
        let mut scaled = None;
        let mut render = |src: &[u8]| {
            copied = logging.then(Instant::now);
            self.scale.render(src, area, &mut self.target);
            scaled = copied.map(|start| start.elapsed());
        };
        let sample = unsafe {
            self.reader.poll_frame(
                self.hwnd,
                self.rect,
                rect,
                self.usage,
                check,
                direct.then_some(&mut render as &mut dyn FnMut(&[u8])),
            )
        }
        .inspect_err(|_| diag::blocked(Feature::Capture, Reason::Failed))?;
        let Some((raw, captured)) = sample else {
            return Ok(None);
        };
        if !(direct && raw.is_empty()) {
            if raw.len() != (area.2 - area.0) * (area.3 - area.1) * 4 {
                diag::blocked(Feature::Capture, Reason::Failed);
                return Err(CHANGED);
            }
            render(raw);
        }
        check()?;
        let elapsed = captured.elapsed();
        if let (Some(copied), Some(scaled)) = (copied, scaled) {
            diag::timing(Feature::Copy, copied.duration_since(started));
            diag::timing(Feature::Scale, scaled);
            diag::resolution(self.scale.w as u32, self.scale.h as u32);
            diag::timing(Feature::Capture, elapsed);
        }
        if elapsed > MAX_AGE {
            diag::blocked(Feature::Capture, Reason::Timeout);
            return Err("画面采集超时，已丢弃过期帧");
        }
        self.seq += 1;
        Ok(Some(Capture {
            reel_timing: if matches!(self.usage, win::CaptureUse::Reel) {
                copied
                    .zip(scaled)
                    .map(|(at, scale)| (at.duration_since(started), scale))
            } else {
                None
            },
            bgra: &self.target,
            raw,
            rect,
            captured,
            seq: self.seq,
        }))
    }
}
fn validate(
    hwnd: HWND,
    pid: u32,
    rect: RECT,
    protected: Option<fn(RECT) -> Option<RECT>>,
) -> Result<(), &'static str> {
    let r = unsafe { win::checked_client(hwnd, pid, protected) }?;
    if !same_rect(r, rect) {
        return Err(CHANGED);
    }
    Ok(())
}
fn capture_area(
    client: RECT,
    mut area: Area,
    extra: Option<RECT>,
) -> Result<(RECT, Area), &'static str> {
    if let Some(r) = extra {
        if r.left < client.left
            || r.top < client.top
            || r.right > client.right
            || r.bottom > client.bottom
            || r.left >= r.right
            || r.top >= r.bottom
        {
            return Err(CHANGED);
        }
        area.0 = area.0.min((r.left - client.left) as usize);
        area.1 = area.1.min((r.top - client.top) as usize);
        area.2 = area.2.max((r.right - client.left) as usize);
        area.3 = area.3.max((r.bottom - client.top) as usize);
    }
    Ok((
        RECT {
            left: client.left + area.0 as i32,
            top: client.top + area.1 as i32,
            right: client.left + area.2 as i32,
            bottom: client.top + area.3 as i32,
        },
        area,
    ))
}
fn same_rect(a: RECT, b: RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}
fn dimensions(rect: RECT) -> Result<(usize, usize), &'static str> {
    let w = rect.right.checked_sub(rect.left).ok_or(BAD)?;
    let h = rect.bottom.checked_sub(rect.top).ok_or(BAD)?;
    if w < W as i32
        || h < H as i32
        || (w as f64 / h as f64 - 16. / 9.).abs() > 0.006
        || i64::from(w) * i64::from(h) > 33_554_432
    {
        return Err(BAD);
    }
    Ok((w as usize, h as usize))
}

#[test]
fn dimensions_and_origins() {
    let mut r = RECT {
        left: -2000,
        top: -400,
        right: -80,
        bottom: 680,
    };
    assert_eq!(dimensions(r), Ok((1920, 1080)));
    let plan = Scaler::experience(1920, 1080);
    let mut request = RECT {
        left: -545,
        top: -320,
        right: -80,
        bottom: 650,
    };
    let (region, area) = capture_area(r, plan.crop, Some(request)).unwrap();
    assert_eq!(area, Area(403, 80, 1920, 1080));
    assert_eq!(
        (region.left, region.top, region.right, region.bottom),
        (-1597, -320, -80, 680)
    );
    request.right += 1;
    assert!(capture_area(r, plan.crop, Some(request)).is_err());
    request.right = request.left;
    assert!(capture_area(r, plan.crop, Some(request)).is_err());
    r.bottom += 120;
    assert!(dimensions(r).is_err());
    r.left = i32::MIN;
    r.right = i32::MAX;
    assert!(dimensions(r).is_err());
    assert!(Source::new(std::ptr::null_mut(), r).is_err());
}

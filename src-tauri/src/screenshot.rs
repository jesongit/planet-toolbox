//! Alt+S is the only path that writes game pixels to disk. No WebView IPC accepts a path or frame.
use crate::{codex::win, timing::capture::MANUAL_TIMEOUT};
use std::{
    fs,
    io::{BufWriter, ErrorKind, Write},
    path::Path,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::Instant,
};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

pub struct ScreenshotKey(bool);
static SAVING: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicU64 = AtomicU64::new(1);
pub(crate) const FOLDER: &str = "星笺工具箱";
const WRITE_ERROR: &str = "无法保存截图，请检查图片文件夹权限和磁盘空间";
const MALFORMED: &str = "截图数据不完整";

// The task owns its slot until failure, cancellation or the end of the PNG write.
struct Saving<'a>(&'a AtomicBool);
impl<'a> Saving<'a> {
    fn take(flag: &'a AtomicBool) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| Self(flag))
    }
}
impl Drop for Saving<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

type Game = (usize, u32);
fn foreground() -> Option<Game> {
    unsafe { win::foreground_game() }.map(|(hwnd, pid)| (hwnd as usize, pid))
}

struct Request {
    game: Game,
    focus: u64,
    start: Instant,
}
impl Request {
    fn reject(
        &self,
        game: Option<Game>,
        focus: u64,
        continuous: bool,
        now: Instant,
    ) -> Option<&'static str> {
        if continuous {
            Some("continuous")
        } else if game != Some(self.game) || focus != self.focus {
            Some("focus_lost")
        } else if now.duration_since(self.start) >= MANUAL_TIMEOUT {
            Some("expired")
        } else {
            None
        }
    }
}

#[tauri::command]
pub fn screenshot_hotkey_ready(key: State<'_, ScreenshotKey>) -> bool {
    key.0
}

pub fn register(app: &AppHandle) {
    let shortcut = Shortcut::new(Some(Modifiers::ALT), Code::KeyS);
    let registration = app
        .global_shortcut()
        .on_shortcut(shortcut, |app, _, event| {
            if event.state() != ShortcutState::Pressed {
                return;
            }
            let trace = win::CaptureTrace::new("alt_s", NEXT.fetch_add(1, Ordering::Relaxed), 1);
            trace.log("start", "pressed");
            if crate::codex::blocks(app, "alt_s") {
                trace.log("rejected", "continuous");
                return;
            }
            let focus = win::focus_generation();
            let Some(game) = foreground() else {
                trace.log("rejected", "not_foreground_game");
                return;
            };
            let anchor = win::notice_anchor();
            let Some(slot) = Saving::take(&SAVING) else {
                trace.log("rejected", "screenshot_busy");
                notice(app, anchor, trace, "上一张截图仍在处理中".into(), 1500);
                return;
            };
            let request = Request {
                game,
                focus,
                start: Instant::now(),
            };
            tauri::async_runtime::spawn(capture(app.clone(), request, slot, anchor, trace));
        });
    if let Err(error) = &registration {
        eprintln!("无法注册 Alt+S: {error}")
    }
    app.manage(ScreenshotKey(registration.is_ok()));
}

fn notice(
    app: &AppHandle,
    anchor: win::NoticeAnchor,
    trace: win::CaptureTrace,
    message: String,
    ms: u32,
) {
    if app
        .run_on_main_thread(move || {
            if !win::island::Notice::Screenshot.show(anchor, &message, ms) {
                trace.log("failed", "notice_failed");
            }
        })
        .is_err()
    {
        trace.log("failed", "notice_dispatch_failed");
    }
}

async fn capture(
    app: AppHandle,
    request: Request,
    slot: Saving<'static>,
    anchor: win::NoticeAnchor,
    trace: win::CaptureTrace,
) {
    let Some(window) = app.get_webview_window("main") else {
        trace.log("failed", "window_missing");
        return;
    };
    let bytes = match win::capture_frame(&window, request.game, trace).await {
        Ok(bytes) => bytes,
        Err(error) => {
            notice(&app, anchor, trace, error.message, 5500);
            return;
        }
    };
    // The capture was asynchronous. A newly active continuous scan or a focus
    // change (even away and back) invalidates the pending save authorization.
    if let Some(reason) = request.reject(
        foreground(),
        win::focus_generation(),
        crate::codex::blocks(&app, "alt_s"),
        Instant::now(),
    ) {
        trace.log("cancelled", reason);
        if reason != "continuous" {
            let message = if reason == "expired" {
                "截图已过期，未保存"
            } else {
                "游戏失焦，截图未保存"
            };
            notice(&app, anchor, trace, message.into(), 5500);
        }
        return;
    }
    let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut now) };
    let stem = format!(
        "星布谷地-{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond, now.wMilliseconds
    );
    trace.log("progress", "save_started");
    tauri::async_runtime::spawn_blocking(move || {
        let _slot = slot;
        let result = dirs::picture_dir()
            .ok_or("未找到 Windows 图片文件夹")
            .and_then(|pictures| save(&pictures, &stem, &bytes));
        let message = match result {
            Ok((name, w, h)) => {
                trace.log("complete", "saved");
                format!("游戏截图已保存 · {w}×{h}\n图片\\{FOLDER}\\{name}")
            }
            Err(reason) => {
                trace.log(
                    "failed",
                    match reason {
                        WRITE_ERROR => "write_failed",
                        MALFORMED => "malformed_frame",
                        _ => "pictures_missing",
                    },
                );
                format!("游戏截图未保存\n{reason}")
            }
        };
        notice(&app, anchor, trace, message, 3000);
    });
}

// The shared native capture starts with little-endian dimensions and tightly packed RGBA.
fn save(pictures: &Path, stem: &str, frame: &[u8]) -> Result<(String, u32, u32), &'static str> {
    let header = frame.get(..8).ok_or(MALFORMED)?;
    let w = u32::from_le_bytes(header[..4].try_into().unwrap());
    let h = u32::from_le_bytes(header[4..].try_into().unwrap());
    let count = u64::from(w) * u64::from(h);
    if count == 0 || count > 33_554_432 || frame.len() - 8 != count as usize * 4 {
        return Err(MALFORMED);
    }
    let folder = pictures.join(FOLDER);
    fs::create_dir_all(&folder).map_err(|_| WRITE_ERROR)?;
    let mut temp = tempfile::NamedTempFile::new_in(&folder).map_err(|_| WRITE_ERROR)?;
    {
        let mut stream = BufWriter::new(temp.as_file_mut());
        let mut encoder = png::Encoder::new(&mut stream, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(|_| WRITE_ERROR)?;
        writer
            .write_image_data(&frame[8..])
            .map_err(|_| WRITE_ERROR)?;
        writer.finish().map_err(|_| WRITE_ERROR)?;
        stream.flush().map_err(|_| WRITE_ERROR)?;
    }
    for index in 0..1000 {
        let name = if index == 0 {
            format!("{stem}.png")
        } else {
            format!("{stem}-{index}.png")
        };
        match temp.persist_noclobber(folder.join(&name)) {
            Ok(_) => return Ok((name, w, h)),
            Err(err) if err.error.kind() == ErrorKind::AlreadyExists => temp = err.file,
            Err(_) => return Err(WRITE_ERROR),
        }
    }
    Err(WRITE_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;

    #[test]
    fn saving_slot_is_released_on_cancel_and_excludes_duplicate_hotkeys() {
        let flag = AtomicBool::new(false);
        let slot = Saving::take(&flag).unwrap();
        assert!(Saving::take(&flag).is_none());
        assert!(flag.load(Ordering::Acquire));
        drop(slot);
        assert!(Saving::take(&flag).is_some());
    }

    #[test]
    fn only_current_foreground_capture_can_be_submitted_to_save() {
        let start = Instant::now();
        let request = Request {
            game: (7, 42),
            focus: 3,
            start,
        };
        let game = Some(request.game);
        assert_eq!(request.reject(game, 3, false, start), None);
        assert_eq!(request.reject(game, 3, true, start), Some("continuous"));
        for changed in [None, Some((8, 42)), Some((7, 43))] {
            assert_eq!(request.reject(changed, 3, false, start), Some("focus_lost"));
        }
        assert_eq!(request.reject(game, 4, false, start), Some("focus_lost"));
        assert_eq!(
            request.reject(game, 3, false, start + MANUAL_TIMEOUT),
            Some("expired")
        );
    }

    fn frame(w: u32, h: u32) -> Vec<u8> {
        let mut data = Vec::with_capacity((w * h * 4 + 8) as usize);
        data.extend_from_slice(&w.to_le_bytes());
        data.extend_from_slice(&h.to_le_bytes());
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&[x as u8, y as u8, 91, 255]);
            }
        }
        data
    }
    #[test]
    fn lossless_native_size_across_aspect_ratios() {
        let pictures = tempfile::tempdir().unwrap();
        for (w, h) in [
            (800, 450),
            (1024, 768),
            (1280, 720),
            (1920, 1080),
            (1920, 1200),
            (2560, 1440),
            (3440, 1440),
            (3840, 2160),
        ] {
            let raw = frame(w, h);
            let (name, _, _) = save(pictures.path(), &format!("截图-{w}-{h}"), &raw).unwrap();
            let file = fs::File::open(pictures.path().join(FOLDER).join(name)).unwrap();
            let mut reader = png::Decoder::new(BufReader::new(file)).read_info().unwrap();
            let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut pixels).unwrap();
            assert_eq!(
                (info.width, info.height, info.color_type),
                (w, h, png::ColorType::Rgba)
            );
            assert!(pixels == raw[8..]);
        }
    }
    #[test]
    fn same_timestamp_does_not_replace_existing_picture() {
        let pictures = tempfile::tempdir().unwrap();
        let folder = pictures.path().join(FOLDER);
        fs::create_dir(&folder).unwrap();
        let original = folder.join("游戏.png");
        fs::write(&original, b"original").unwrap();
        assert_eq!(
            save(pictures.path(), "游戏", &frame(23, 17)).unwrap().0,
            "游戏-1.png"
        );
        assert_eq!(fs::read(original).unwrap(), b"original");
        assert_eq!(fs::read_dir(folder).unwrap().count(), 2);
    }
    #[test]
    fn rejects_bad_frame_and_unwritable_destination() {
        let pictures = tempfile::tempdir().unwrap();
        let folder = pictures.path().join(FOLDER);
        for data in [&[][..], &[0; 8], &[255; 8], &frame(2, 2)[..12]] {
            assert!(save(pictures.path(), "bad", data).is_err());
        }
        assert!(!folder.exists());
        fs::write(&folder, b"occupied").unwrap();
        assert_eq!(save(pictures.path(), "bad", &frame(4, 4)), Err(WRITE_ERROR));
        assert_eq!(fs::read(folder).unwrap(), b"occupied");
    }
}

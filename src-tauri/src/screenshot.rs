//! Alt+S is the only path that writes game pixels to disk. No WebView IPC accepts a path or frame.
use crate::codex::win;
use std::{
    fs,
    io::{BufWriter, ErrorKind, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

pub struct ScreenshotKey(bool);
static SAVING: AtomicBool = AtomicBool::new(false);
pub(crate) const FOLDER: &str = "星笺工具箱";
const WRITE_ERROR: &str = "无法保存截图，请检查图片文件夹权限和磁盘空间";

#[tauri::command]
pub fn screenshot_hotkey_ready(key: State<'_, ScreenshotKey>) -> bool {
    key.0
}

pub fn register(app: &AppHandle) {
    let shortcut = Shortcut::new(Some(Modifiers::ALT), Code::KeyS);
    let registration = app
        .global_shortcut()
        .on_shortcut(shortcut, |app, _, event| {
            if event.state() != ShortcutState::Pressed
                || crate::codex::blocks(app, "alt_s")
                || !win::game_foreground()
                || SAVING.swap(true, Ordering::AcqRel)
            {
                return;
            }
            // Notice timers and the temporarily hidden toolbox belong to the UI thread.
            let handle = app.clone();
            if app.run_on_main_thread(move || capture(handle)).is_err() {
                SAVING.store(false, Ordering::Release)
            }
        });
    if let Err(error) = &registration {
        eprintln!("无法注册 Alt+S: {error}")
    }
    app.manage(ScreenshotKey(registration.is_ok()));
}

fn capture(app: AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        SAVING.store(false, Ordering::Release);
        return;
    };
    if crate::codex::blocks(&app, "alt_s") || !win::game_foreground() {
        SAVING.store(false, Ordering::Release);
        return;
    }
    let anchor = win::notice_anchor();
    let bytes = match win::capture(&window) {
        Ok(bytes) => bytes,
        Err(reason) => {
            SAVING.store(false, Ordering::Release);
            win::island::Notice::Screenshot.show(anchor, &reason, 5500);
            return;
        }
    };
    let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut now) };
    let stem = format!(
        "星布谷地-{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond, now.wMilliseconds
    );
    tauri::async_runtime::spawn_blocking(move || {
        let result = dirs::picture_dir()
            .ok_or("未找到 Windows 图片文件夹")
            .and_then(|pictures| save(&pictures, &stem, &bytes));
        let message = match result {
            Ok((name, w, h)) => format!("游戏截图已保存 · {w}×{h}\n图片\\{FOLDER}\\{name}"),
            Err(reason) => format!("游戏截图未保存\n{reason}"),
        };
        SAVING.store(false, Ordering::Release);
        let _ = app.run_on_main_thread(move || {
            win::island::Notice::Screenshot.show(anchor, &message, 3000);
        });
    });
}

// The shared native capture starts with little-endian dimensions and tightly packed RGBA.
fn save(pictures: &Path, stem: &str, frame: &[u8]) -> Result<(String, u32, u32), &'static str> {
    let malformed = "截图数据不完整";
    let header = frame.get(..8).ok_or(malformed)?;
    let w = u32::from_le_bytes(header[..4].try_into().unwrap());
    let h = u32::from_le_bytes(header[4..].try_into().unwrap());
    let count = u64::from(w) * u64::from(h);
    if count == 0 || count > 33_554_432 || frame.len() - 8 != count as usize * 4 {
        return Err(malformed);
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

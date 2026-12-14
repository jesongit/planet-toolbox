use windows::{
    core::HSTRING,
    Globalization::Language,
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
};

// Only the cropped, normalized nickname reaches Windows OCR. A light border
// keeps the first and last character clear of the detector's image edges.
fn recognize(width: usize, pixels: &[u8]) -> windows::core::Result<String> {
    let stride = width + 30;
    let mut data = vec![255; stride * 75];
    for (row, line) in pixels.chunks_exact(width).enumerate() {
        let start = (row + 15) * stride + 15;
        data[start..start + width].copy_from_slice(line);
    }
    let writer = DataWriter::new()?;
    writer.WriteBytes(&data)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer()?,
        BitmapPixelFormat::Gray8,
        stride as i32,
        75,
    )?;
    let language = Language::CreateLanguage(&HSTRING::from("zh-CN"))?;
    let engine = OcrEngine::TryCreateFromLanguage(&language)?;
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    Ok(result.Text()?.to_string_lossy().replace(' ', ""))
}

#[tauri::command]
pub async fn recognize_nickname(width: usize, pixels: Vec<u8>) -> Result<String, &'static str> {
    if !(12..=540).contains(&width) || pixels.len() != width * 45 {
        return Err("昵称区域异常");
    }
    tauri::async_runtime::spawn_blocking(move || recognize(width, &pixels))
        .await
        .map_err(|_| "昵称识别失败")?
        .map_err(|_| "请安装 Windows 简体中文 OCR 或在设置中填写昵称")
}

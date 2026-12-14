use super::vision::{detect, Screen};
use crate::realtime::scaler::Scaler;
use std::{
    fs,
    io::BufReader,
    path::{Path, PathBuf},
};

fn load(path: &Path) -> Vec<u8> {
    let mut reader = png::Decoder::new(BufReader::new(fs::File::open(path).unwrap()))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    Scaler::new(info.width as usize, info.height as usize).normalize(&buf[..info.buffer_size()])
}
fn samples(path: PathBuf) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(path)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "png"))
        .collect();
    files.sort();
    files
}
#[test]
fn replay_shop() {
    let root = if let Some(dir) = std::env::var_os("SHOP_BUY_SCREENSHOTS") {
        PathBuf::from(dir)
    } else {
        let Some(dir) = dirs::picture_dir() else {
            return;
        };
        let root = dir.join("星笺工具箱");
        if !root.join("商店购买").is_dir() || !root.join("自动上架格连商店").is_dir() {
            eprintln!("未提供本机商店回放样本");
            return;
        }
        root
    };
    let images = samples(root.join("商店购买"));
    let store = Screen::Store {
        coins: 9445,
        slots: [Some((988, 201)), Some((1148, 201)), Some((668, 386))],
    };
    let mut menu = load(&images[0]);
    assert_eq!(detect(&menu), Some(store));
    let mut popup = load(&images[1]);
    assert_eq!(
        detect(&popup),
        Some(Screen::Dialog {
            coins: 9445,
            item: 0,
            quantity: 1,
            plus: true
        })
    );
    assert_eq!(detect(&load(&images[2])), Some(Screen::Reward(0)));
    for y in 440..465 {
        popup[(y * 1280 + 820) * 4..(y * 1280 + 892) * 4].fill(0)
    }
    assert_eq!(detect(&popup), None);
    for y in 25..55 {
        menu[(y * 1280 + 920) * 4..(y * 1280 + 1175) * 4].fill(0)
    }
    assert_eq!(detect(&menu), None);
    let mut seen = 0;
    for path in samples(root.join("自动上架格连商店")) {
        let name = path.file_name().unwrap().to_string_lossy();
        let expected = if name.contains("170903-310") {
            Some(store)
        } else if ["备忘所需", "170906-683", "170911-610", "170914-626"]
            .iter()
            .any(|v| name.contains(*v))
        {
            None
        } else {
            continue;
        };
        assert_eq!(detect(&load(&path)), expected, "{name}");
        seen += 1;
    }
    assert_eq!(seen, 5);
}

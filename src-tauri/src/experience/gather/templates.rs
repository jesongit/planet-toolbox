//! Only the nickname immediately to the left of an identified switch is read.
//! The game font and the generated masks live for one pass, never on disk.
use super::{
    vision::{Frame, Row},
    win, GatherWhitelist,
};
use ab_glyph::{point, Font, FontRef};
use std::{io::Read, path::PathBuf};

const W: usize = 166;
const H: usize = 30;
const EM: f32 = 39.5; // render at 2x the 720p reference size
const FONT: &str =
    "PetitPlanet_Data/StreamingAssets/MiHoYoSDKRes/HttpServerResources/font/zh-cn.ttf";
type Error = &'static str;

#[derive(Default)]
pub(super) struct Templates {
    names: Vec<(String, Vec<Mask>)>,
    font: Vec<u8>,
    pub(super) unsupported: bool,
}

impl Templates {
    pub(super) fn new(pid: u32, list: &GatherWhitelist) -> Result<Self, Error> {
        Self::load(list, || win::game_folder(pid).map(|dir| dir.join(FONT)))
    }

    pub(super) fn load(
        list: &GatherWhitelist,
        path: impl FnOnce() -> Option<PathBuf>,
    ) -> Result<Self, Error> {
        let mut result = Self::default();
        if !list.enabled || list.names.is_empty() {
            return Ok(result);
        }
        let file =
            std::fs::File::open(path().ok_or("game_path_missing")?).map_err(|_| "font_missing")?;
        let mut data = Vec::new();
        const MAX: u64 = 16 * 1024 * 1024;
        file.take(MAX + 1)
            .read_to_end(&mut data)
            .map_err(|_| "font_read")?;
        if data.len() > MAX as usize {
            return Err("font_invalid");
        }
        let font = FontRef::try_from_slice(&data).map_err(|_| "font_invalid")?;
        for name in &list.names {
            if let Some(masks) = render(&font, name) {
                result.names.push((name.clone(), masks));
            } else {
                result.unsupported = true;
            }
        }
        if result.names.is_empty() {
            return Err("no_templates");
        }
        result.font = data;
        Ok(result)
    }

    pub(super) fn identify(&self, p: &[u8], row: &Row) -> Result<String, Error> {
        self.compare(&strip(p, row)?)
    }
    fn compare(&self, observed: &Mask) -> Result<String, Error> {
        let mut found = None;
        let mut reason = "name_length_mismatch";
        for (name, variants) in &self.names {
            if !variants
                .iter()
                .any(|m| m.width.abs_diff(observed.width) <= 2)
            {
                continue;
            }
            reason = "name_text_mismatch";
            if let Some(error) = score(variants, observed) {
                if found.is_some() {
                    return Err("name_ambiguous");
                }
                found = Some((name, error));
            }
        }
        let (name, error) = found.ok_or(reason)?;
        // A single entry is not evidence of uniqueness. Challenge it with
        // single-character confusables even when those aren't on the list.
        let font = FontRef::try_from_slice(&self.font).map_err(|_| "font_invalid")?;
        for (pos, ch) in name.char_indices() {
            let mut rivals = String::new();
            if ch.is_ascii_alphabetic() {
                rivals.push(if ch.is_ascii_lowercase() {
                    ch.to_ascii_uppercase()
                } else {
                    ch.to_ascii_lowercase()
                });
            }
            for group in [
                "Ii1l|Ⅰ",
                "O0o",
                "Z2",
                "S5",
                "B8",
                "未末",
                "土士",
                "日曰",
                "目自",
                "人入",
                "大太犬",
                "王玉主",
                "口囗",
                "己已巳",
                "木本",
                "西酉",
                "菜莱",
                "牛午",
                "干千",
                "鸟乌",
                "白百",
            ] {
                if group.contains(ch) {
                    rivals.push_str(group);
                }
            }
            for c in rivals.chars().filter(|c| *c != ch) {
                let mut other = name.clone();
                other.replace_range(pos..pos + ch.len_utf8(), &c.to_string());
                if let Some(alt) = render(&font, &other).and_then(|m| score(&m, observed)) {
                    if alt <= error + 0.006 {
                        return Err("name_ambiguous");
                    }
                }
            }
        }
        Ok(name.clone())
    }
}

fn strip(p: &[u8], row: &Row) -> Result<Mask, Error> {
    let f = Frame(p);
    let top = row.y as usize - 13;
    let mut values = vec![0; W * H];
    for y in 0..H {
        for x in 0..W {
            let g = f.g(115 + x, top + y);
            if (y == 0 || y == H - 1) && g < 224 {
                return Err("name_obscured");
            }
            values[y * W + x] = ((251u16.saturating_sub(g as u16) * 255 / 181).min(255)) as u8;
        }
    }
    let mask = Mask::new(values).ok_or("name_missing")?;
    if !(4..=17).contains(&mask.left) || mask.left + mask.width > 163 {
        return Err("name_obscured");
    }
    Ok(mask)
}

fn render(font: &FontRef<'_>, name: &str) -> Option<Vec<Mask>> {
    // These sequences cannot be distinguished reliably from clipped names.
    if name.contains('…') || name.ends_with("..") {
        return None;
    }
    let unit = 1. / font.units_per_em()?;
    let mut pen = 12.;
    let mut edges = Vec::new();
    let mut image = vec![0u8; 4 * W * H];
    for ch in name.chars() {
        let id = font.glyph_id(ch);
        let em = if ch.is_ascii() { 40.5 } else { EM };
        let scale = ab_glyph::PxScale {
            x: em * unit * font.height_unscaled(),
            y: EM * unit * font.height_unscaled(),
        };
        let advance = font.h_advance_unscaled(id) * unit * em;
        if id.0 == 0 || advance < 4. || pen + advance > 2. * W as f32 {
            return None;
        }
        let glyph = font.outline_glyph(id.with_scale_and_position(scale, point(pen, 44.)))?;
        let b = glyph.px_bounds();
        if b.min.x < 1.
            || b.min.y < 1.
            || b.max.x >= 2. * W as f32 - 1.
            || b.max.y >= 2. * H as f32 - 1.
        {
            return None;
        }
        glyph.draw(|x, y, a| {
            let i = (b.min.y as usize + y as usize) * 2 * W + b.min.x as usize + x as usize;
            image[i] = image[i].max((a * 255.) as u8);
        });
        pen += advance;
        edges.push((pen / 2.).round() as usize);
    }
    // The UI can land on either half-pixel on each axis. Preserve the same
    // phase across the whole line, including all inter-character spacing.
    let mut masks = Vec::new();
    for offset in [0, 1, 2 * W, 2 * W + 1] {
        let mut pixels = vec![0; W * H];
        for y in 0..H - 1 {
            for x in 0..W - 1 {
                let i = offset + 4 * W * y + 2 * x;
                pixels[y * W + x] = ((image[i] as u16
                    + image[i + 1] as u16
                    + image[i + 2 * W] as u16
                    + image[i + 2 * W + 1] as u16
                    + 2)
                    / 4) as u8;
            }
        }
        let mut mask = Mask::new(pixels)?;
        mask.edges = edges.clone();
        masks.push(mask);
    }
    Some(masks)
}

struct Mask {
    pixels: Vec<u8>,
    left: usize,
    top: usize,
    width: usize,
    height: usize,
    edges: Vec<usize>,
}
fn score(masks: &[Mask], other: &Mask) -> Option<f32> {
    masks.iter().filter_map(|m| m.score(other)).reduce(f32::min)
}
impl Mask {
    fn new(pixels: Vec<u8>) -> Option<Self> {
        let (mut left, mut top, mut right, mut bottom) = (W, H, 0, 0);
        for (i, &value) in pixels.iter().enumerate() {
            if value > 120 {
                left = left.min(i % W);
                right = right.max(i % W);
                top = top.min(i / W);
                bottom = bottom.max(i / W);
            }
        }
        if left == W {
            return None;
        }
        Some(Self {
            pixels,
            left,
            top,
            width: right + 1 - left,
            height: bottom + 1 - top,
            edges: vec![],
        })
    }
    fn score(&self, other: &Self) -> Option<f32> {
        if self.width.abs_diff(other.width) > 2 || self.height.abs_diff(other.height) > 2 {
            return None;
        }
        let mut best = f32::INFINITY;
        // Test a shared translation only. No independent stretching, deletion
        // or alignment of individual characters to force a fit.
        for dx in -1isize..=1 {
            for dy in -1isize..=1 {
                if (dx + self.width as isize - other.width as isize).abs() > 1
                    || (dy + self.height as isize - other.height as isize).abs() > 1
                {
                    continue;
                }
                let sx = other.left as isize - self.left as isize + dx;
                let sy = other.top as isize - self.top as isize + dy;
                if let Some(error) = self.aligned(other, sx, sy) {
                    best = best.min(error);
                }
            }
        }
        best.is_finite().then_some(best)
    }
    fn aligned(&self, other: &Self, sx: isize, sy: isize) -> Option<f32> {
        let mut total = 0.;
        let mut start = self.left.saturating_sub(2);
        for (index, &edge) in self.edges.iter().enumerate() {
            let end = if index + 1 == self.edges.len() {
                (self.left + self.width + 2).min(W)
            } else {
                edge
            };
            let (mut error, mut energy) = (0u32, 0u32);
            for y in self.top.saturating_sub(2)..(self.top + self.height + 2).min(H) {
                let oy = y.wrapping_add_signed(sy);
                for x in start..end {
                    let ox = x.wrapping_add_signed(sx);
                    let a = self.pixels[y * W + x] as u32;
                    let b = if ox < W && oy < H {
                        other.pixels[oy * W + ox] as u32
                    } else {
                        0
                    };
                    error += a.abs_diff(b).pow(2);
                    energy += a * a + b * b;
                }
            }
            if energy == 0 || error as f32 > 0.065 * energy as f32 {
                return None;
            }
            total += error as f32 / energy as f32;
            start = end;
        }
        Some(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differences_in_one_character_cannot_be_hidden_by_a_long_prefix() {
        let mut pixels = vec![0; W * H];
        for x in 6..146 {
            for y in 6..24 {
                if x % 20 < 12 {
                    pixels[y * W + x] = 255;
                }
            }
        }
        let mut original = Mask::new(pixels.clone()).unwrap();
        original.edges = (1..=7).map(|i| 6 + 20 * i).collect();
        assert_eq!(original.score(&original), Some(0.));
        for y in 7..23 {
            pixels[y * W + 127..y * W + 131].fill(0);
        }
        assert!(original.score(&Mask::new(pixels).unwrap()).is_none());
        let mut bg = vec![251; 1280 * 720 * 4];
        let row = Row {
            y: 315,
            enabled: false,
        };
        for (x, y) in [(115, 316), (277, 302), (280, 316)] {
            let i = 4 * (y * 1280 + x) + 1;
            bg[i] = 70;
            assert_eq!(strip(&bg, &row).err(), Some("name_obscured"));
            bg[i] = 251;
        }
    }

    #[test]
    #[ignore = "本机 GATHER_FONT，正例、近形字、大小写和名单外昵称"]
    fn font_replay() {
        let path = || std::env::var_os("GATHER_FONT").map(PathBuf::from);
        let bytes = std::fs::read(path().unwrap()).unwrap();
        let font = FontRef::try_from_slice(&bytes).unwrap();
        for (actual, other) in [
            ("青菜园", "青莱园"),
            ("西风铃", "酉风铃"),
            ("可心", "牙心"),
            ("fox", "f0x"),
            ("iceBox", "IceBox"),
        ] {
            let build = |s: &str| {
                Templates::load(
                    &GatherWhitelist {
                        enabled: true,
                        names: vec![s.into()],
                    },
                    path,
                )
                .unwrap()
            };
            let correct = build(actual);
            let outsider = build(other);
            for mask in render(&font, actual).unwrap() {
                assert!(correct.compare(&mask).is_ok());
                assert!(outsider.compare(&mask).is_err());
            }
        }
        for s in ["甲…", "乙..", "\u{10ffff}", "天地玄黄宇宙洪荒日月"] {
            assert!(render(&font, s).is_none());
        }
    }
}

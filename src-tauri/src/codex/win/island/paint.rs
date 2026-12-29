//! Native island painting. The owner supplies the clip region and the viewport origin.
use super::{Roster, PER_PAGE};
use std::ptr::null_mut;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{RECT, SIZE},
        Graphics::Gdi::*,
    },
};

// RGB as written in theme.css. A top-down BGRX DIB uses these values directly.
struct Theme {
    card: u32,
    ink: u32,
    muted: u32,
    line: u32,
    blue: u32,
    green: u32,
    coral: u32,
    lavender: u32,
}
const DAY: Theme = Theme {
    card: 0xfffdf7,
    ink: 0x493c2e,
    muted: 0x9b8873,
    line: 0xdfd1b3,
    blue: 0x355888,
    green: 0x276e42,
    coral: 0xa83344,
    lavender: 0x4f429e,
};
const NIGHT: Theme = Theme {
    card: 0x1a2642,
    ink: 0xf6efe0,
    muted: 0x8f9bb8,
    line: 0x3d5485,
    blue: 0x9cc8ff,
    green: 0x8ee3a8,
    coral: 0xffaca0,
    lavender: 0xc7bfff,
};

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u32,
    width: i32,
    height: i32,
}
impl Surface {
    unsafe fn new(target: HDC, width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 || width.checked_mul(height)? > 16_777_216 {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut surface = Self {
            dc: CreateCompatibleDC(target),
            bitmap: null_mut(),
            previous: null_mut(),
            bits: null_mut(),
            width,
            height,
        };
        if surface.dc.is_null() {
            return None;
        }
        let mut ptr = null_mut();
        surface.bitmap =
            CreateDIBSection(surface.dc, &info, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
        if surface.bitmap.is_null() || ptr.is_null() {
            return None;
        }
        surface.bits = ptr.cast();
        surface.previous = SelectObject(surface.dc, surface.bitmap);
        if surface.previous.is_null() {
            return None;
        }
        SetBkMode(surface.dc, TRANSPARENT as i32);
        Some(surface)
    }
    // Only access the DIB before GDI painting, or after flushing the thread's GDI batch.
    unsafe fn pixels(&mut self) -> &mut [u32] {
        std::slice::from_raw_parts_mut(self.bits, (self.width * self.height) as usize)
    }
    unsafe fn present(&self, target: HDC, visible: i32) {
        BitBlt(
            target,
            0,
            0,
            visible,
            self.height,
            self.dc,
            self.width / 2 - visible / 2,
            0,
            SRCCOPY,
        );
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
        }
    }
}

struct Font(HDC, HFONT, HGDIOBJ);
impl Font {
    unsafe fn select(dc: HDC, size: i32, weight: i32) -> Self {
        let font = CreateFontW(
            -size,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            w!("Microsoft YaHei UI"),
        );
        Self(
            dc,
            font,
            if font.is_null() {
                null_mut()
            } else {
                SelectObject(dc, font)
            },
        )
    }
}
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            if !self.2.is_null() {
                SelectObject(self.0, self.2);
            }
            if !self.1.is_null() {
                DeleteObject(self.1);
            }
        }
    }
}

unsafe fn label(dc: HDC, text: &str, rgb: u32, mut rect: RECT, flags: u32) {
    if text.is_empty() || rect.left >= rect.right {
        return;
    }
    let utf: Vec<_> = text.encode_utf16().collect();
    SetTextColor(dc, rgb.swap_bytes() >> 8);
    DrawTextW(
        dc,
        utf.as_ptr(),
        utf.len() as i32,
        &mut rect,
        flags | DT_NOPREFIX,
    );
}

fn mix(a: u32, b: u32, amount: f32) -> u32 {
    let t = (amount.clamp(0., 1.) * 256.).round() as u32;
    let channel = |shift: u32| {
        ((((a >> shift) & 255) * (256 - t) + ((b >> shift) & 255) * t + 128) >> 8) << shift
    };
    channel(16) | channel(8) | channel(0)
}

// Transparent offline neighbor portraits, one square per row. Row zero is 云果.
pub(super) const PORTRAITS: usize = 17;
const SIDE: usize = 48;
fn portrait(index: usize) -> &'static [u8] {
    const BYTES: usize = SIDE * SIDE * 4;
    static FACES: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let pixels = FACES.get_or_init(|| {
        let png = std::io::Cursor::new(include_bytes!("neighbors.png").as_slice());
        let mut reader = png::Decoder::new(png).read_info().expect("友邻头像");
        let mut data = vec![0; BYTES * PORTRAITS];
        let info = reader.next_frame(&mut data).expect("解码友邻头像");
        assert_eq!(
            (info.width, info.height, info.color_type),
            (SIDE as u32, (SIDE * PORTRAITS) as u32, png::ColorType::Rgba)
        );
        data
    });
    &pixels[index * BYTES..(index + 1) * BYTES]
}

fn avatar(pixels: &mut [u32], width: i32, cx: i32, top: i32, size: i32, index: usize) {
    let face = portrait(index);
    for y in 0..size {
        let row = (top - size) / 2 + y;
        if row < 0 || row >= top {
            continue;
        }
        for x in 0..size {
            let col = cx - size / 2 + x;
            if col < 0 || col >= width {
                continue;
            }
            let Some(dest) = pixels.get_mut((row * width + col) as usize) else {
                continue;
            };
            // Average premultiplied samples so transparent edges stay clean on both themes.
            let mut rgb = [0u32; 3];
            let mut alpha = 0;
            let sample = |n: i32| ((n * 2 + 1) * SIDE as i32 / (size * 4)) as usize;
            for v in [sample(y * 2), sample(y * 2 + 1)] {
                for u in [sample(x * 2), sample(x * 2 + 1)] {
                    let k = (v * SIDE + u) * 4;
                    let a = face[k + 3] as u32;
                    alpha += a;
                    for i in 0..3 {
                        rgb[i] += face[k + i] as u32 * a;
                    }
                }
            }
            let channel = |i: usize, shift: u32| {
                ((rgb[i] + ((*dest >> shift) & 255) * (1020 - alpha) + 510) / 1020) << shift
            };
            *dest = channel(0, 16) | channel(1, 8) | channel(2, 0);
        }
    }
}

const WRAP: u32 = DT_WORDBREAK | DT_NOPREFIX | DT_LEFT | DT_EDITCONTROL;
fn scaled(n: i32, dpi: i32) -> i32 {
    (n * dpi.clamp(1, 960) + 48) / 96
}

// DrawText may widen DT_CALCRECT past the requested width for unbroken words.
// Fall back to explicit UTF-16 line breaks only for those paragraphs.
unsafe fn layout(dc: HDC, text: &str, limit: i32) -> (Vec<u16>, i32, i32) {
    let calc = |chars: &[u16]| {
        let mut rect = RECT {
            right: limit,
            ..Default::default()
        };
        DrawTextW(
            dc,
            chars.as_ptr(),
            chars.len() as i32,
            &mut rect,
            WRAP | DT_CALCRECT,
        );
        (rect.right - rect.left, rect.bottom - rect.top)
    };
    let mut utf: Vec<_> = text.encode_utf16().collect();
    let (w, h) = calc(&utf);
    if w <= limit {
        return (utf, w, h);
    }
    let mut out = Vec::with_capacity(utf.len());
    for (i, line) in utf.split(|&c| c == 10).enumerate() {
        if i != 0 {
            out.push(10);
        }
        let mut rest = line.strip_suffix(&[13]).unwrap_or(line);
        if calc(rest).0 > limit {
            while !rest.is_empty() {
                let mut fit = 0;
                if GetTextExtentExPointW(
                    dc,
                    rest.as_ptr(),
                    rest.len() as i32,
                    limit,
                    &mut fit,
                    null_mut(),
                    &mut SIZE::default(),
                ) == 0
                {
                    break;
                }
                let mut end = fit.max(1) as usize;
                if end >= rest.len() {
                    break;
                }
                if (0xd800..=0xdbff).contains(&rest[end - 1]) {
                    end = if end == 1 { 2 } else { end - 1 };
                }
                if end >= rest.len() {
                    break;
                }
                out.extend_from_slice(&rest[..end]);
                out.push(10);
                rest = &rest[end..];
            }
        }
        out.extend_from_slice(rest);
    }
    utf = out;
    let (_, h) = calc(&utf);
    (utf, limit, h)
}

const HEAD: i32 = 30;
const BASE: i32 = 270;
pub(super) fn compact(dpi: i32, max_width: i32) -> (i32, i32) {
    (scaled(BASE, dpi).min(max_width.max(1)), scaled(HEAD, dpi))
}
fn header(width: i32, dpi: i32) -> ([i32; 5], [i32; 4]) {
    let base = scaled(BASE, dpi).min(width);
    let left = width / 2 - base / 2;
    let x = |n| left + base * n / BASE;
    (
        [x(0), x(66), x(136), x(218), x(BASE)],
        [x(16), x(82), x(150), x(233)],
    )
}

// The separator is also used between proficiency levels within one group.
fn added_group(text: &str) -> Option<std::ops::Range<usize>> {
    let line = text.lines().next().filter(|s| s.starts_with("已录入"))?;
    let start = line.find("　新增 ")? + '　'.len_utf8();
    let end = line[start..]
        .find("　·　升星 ")
        .map_or(line.len(), |n| start + n);
    Some(start..end)
}

struct TextRun {
    range: std::ops::Range<usize>,
    x: i32,
    y: i32,
    weight: i32,
}

// All measurements and drawing use the same line breaks, even for a long
// uninterrupted path. The tag occupies only the first row of the card.
struct Block {
    text: Vec<u16>,
    runs: Vec<TextRun>,
    rect: RECT,
    size: i32,
    weight: i32,
}
impl Block {
    unsafe fn new(
        dc: HDC,
        text: &str,
        size: i32,
        weight: i32,
        left: i32,
        top: i32,
        width: i32,
    ) -> Self {
        let weight = if text.starts_with("已录入") {
            400
        } else {
            weight
        };
        if let Some(added) = added_group(text) {
            let parts = [
                (&text[..added.start], 400),
                (&text[added.clone()], 700),
                (&text[added.end..], 400),
            ];
            let mut block = Self {
                text: Vec::new(),
                runs: Vec::new(),
                size,
                weight,
                rect: RECT {
                    left,
                    top,
                    right: left + width,
                    bottom: top,
                },
            };
            if block.layout_runs(dc, parts) {
                return block;
            }
        }
        let _font = Font::select(dc, size, weight);
        let (text, _, h) = layout(dc, text, width.max(1));
        Self {
            text,
            runs: Vec::new(),
            size,
            weight,
            rect: RECT {
                left,
                top,
                right: left + width,
                bottom: top + h,
            },
        }
    }
    // DrawTextW only accepts one font. Fit each run in its actual font, and
    // reuse the exact positions for painting at any DPI.
    unsafe fn layout_runs(&mut self, dc: HDC, parts: [(&str, i32); 3]) -> bool {
        let mut x = self.rect.left;
        let mut y = self.rect.top;
        let mut height = 0;
        for (part, weight) in parts {
            let _font = Font::select(dc, self.size, weight);
            for (i, line) in part.split('\n').enumerate() {
                if i > 0 {
                    self.text.push(10);
                    y += height;
                    x = self.rect.left;
                }
                let mut start = self.text.len();
                self.text.extend(line.encode_utf16());
                while start < self.text.len() {
                    let rest = &self.text[start..];
                    let mut fit = 0;
                    let mut size = SIZE::default();
                    if GetTextExtentExPointW(
                        dc,
                        rest.as_ptr(),
                        rest.len() as i32,
                        self.rect.right - x,
                        &mut fit,
                        null_mut(),
                        &mut size,
                    ) == 0
                    {
                        return false;
                    }
                    let mut len = fit as usize;
                    if len > 0 && (0xd800..=0xdbff).contains(&rest[len - 1]) {
                        len -= 1;
                    }
                    if len == 0 && x == self.rect.left {
                        return false;
                    }
                    height = height.max(size.cy);
                    if len > 0 {
                        self.runs.push(TextRun {
                            range: start..start + len,
                            x,
                            y,
                            weight,
                        });
                        start += len;
                    }
                    if start < self.text.len() {
                        y += height;
                        x = self.rect.left;
                    } else {
                        x += size.cx;
                    }
                }
            }
        }
        self.rect.bottom = y + height;
        true
    }
    unsafe fn paint(&self, dc: HDC, color: u32, center: bool) {
        if self.text.is_empty() {
            return;
        }
        SetTextColor(dc, color.swap_bytes() >> 8);
        if !self.runs.is_empty() {
            for run in &self.runs {
                let _font = Font::select(dc, self.size, run.weight);
                let chars = &self.text[run.range.clone()];
                TextOutW(dc, run.x, run.y, chars.as_ptr(), chars.len() as i32);
            }
            return;
        }
        let _font = Font::select(dc, self.size, self.weight);
        let mut rect = self.rect;
        DrawTextW(
            dc,
            self.text.as_ptr(),
            self.text.len() as i32,
            &mut rect,
            WRAP | if center { DT_CENTER } else { 0 },
        );
    }
}
unsafe fn extent(dc: HDC, text: &str) -> i32 {
    let utf: Vec<_> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    GetTextExtentPoint32W(dc, utf.as_ptr(), utf.len() as i32, &mut size);
    size.cx
}
struct Body {
    divider: i32,
    badge: RECT,
    name: Block,
    summary: Block,
    detail: Option<Block>,
    bottom: i32,
}
unsafe fn body(
    dc: HDC,
    dpi: i32,
    width: i32,
    divider: i32,
    name: &str,
    summary: &str,
    detail: &str,
) -> Body {
    let px = |n| scaled(n, dpi);
    let pad = px(12);
    let content = (width - 2 * pad).max(1);
    let top = divider + (px(HEAD + 7) - px(HEAD));
    let tag_w = {
        let _font = Font::select(dc, px(12), 600);
        (extent(dc, name) + px(14)).min(content / 2).max(1)
    };
    let mut name = Block::new(
        dc,
        name,
        px(12),
        600,
        pad + px(5),
        top,
        (tag_w - px(10)).max(1),
    );
    let tag_h = (name.rect.bottom - top + px(4)).max(px(21));
    let badge = RECT {
        left: pad,
        top,
        right: pad + tag_w,
        bottom: top + tag_h,
    };
    let name_dy = (tag_h - (name.rect.bottom - top)) / 2;
    name.rect.top += name_dy;
    name.rect.bottom += name_dy;
    let x = badge.right + px(8);
    let mut summary = Block::new(dc, summary, px(13), 600, x, top, (width - pad - x).max(1));
    let dy = ((tag_h - (summary.rect.bottom - top)) / 2).max(0);
    summary.rect.top += dy;
    summary.rect.bottom += dy;
    for run in &mut summary.runs {
        run.y += dy;
    }
    let first = badge.bottom.max(summary.rect.bottom);
    let detail = (!detail.is_empty())
        .then(|| Block::new(dc, detail, px(12), 400, pad, first + px(4), content));
    let bottom = detail.as_ref().map_or(first, |d| d.rect.bottom) + px(9);
    Body {
        divider,
        badge,
        name,
        summary,
        detail,
        bottom,
    }
}

// Use the same wrapping for sizing and painting. The top block can change height
// at any DPI without moving the clock or covering the receipt below it.
unsafe fn stack(
    dc: HDC,
    dpi: i32,
    width: i32,
    tracking: &str,
    name: &str,
    summary: &str,
    detail: &str,
) -> [Option<Body>; 2] {
    let top = scaled(HEAD, dpi);
    let banner = (!tracking.is_empty()).then(|| {
        body(
            dc,
            dpi,
            width,
            top,
            super::Notice::Tracking.title(),
            tracking,
            "",
        )
    });
    let divider = banner.as_ref().map_or(top, |b| b.bottom);
    let task = (!name.is_empty()).then(|| body(dc, dpi, width, divider, name, summary, detail));
    [banner, task]
}

pub(super) unsafe fn measure(
    dc: HDC,
    dpi: i32,
    max_width: i32,
    tracking: &str,
    name: &str,
    summary: &str,
    detail: &str,
    roster: &Roster,
) -> (i32, i32) {
    let px = |n| scaled(n, dpi);
    let limit = max_width.max(1).min(px(404));
    if tracking.is_empty() && name.is_empty() && !roster.expanded() {
        return compact(dpi, limit);
    }
    let natural = |text: &str, size, weight| {
        let weight = if text.starts_with("已录入") {
            400
        } else {
            weight
        };
        let _font = Font::select(dc, px(size), weight);
        text.lines()
            .map(|line| {
                if let Some(added) = added_group(line) {
                    let normal = extent(dc, &line[..added.start]) + extent(dc, &line[added.end..]);
                    let _bold = Font::select(dc, px(size), 700);
                    normal + extent(dc, &line[added])
                } else {
                    extent(dc, line)
                }
            })
            .max()
            .unwrap_or(0)
    };
    let row = |label: &str, text: &str| {
        let _font = Font::select(dc, px(12), 600);
        extent(dc, label) + px(14) + px(8) + natural(text, 13, 600)
    };
    let mut content = row(name, summary).max(natural(detail, 12, 400));
    if !tracking.is_empty() {
        content = content.max(row(super::Notice::Tracking.title(), tracking));
    }
    let width = (px(26) + content).max(px(306)).min(limit);
    let bottom = stack(dc, dpi, width, tracking, name, summary, detail)
        .iter()
        .flatten()
        .next_back()
        .map_or(px(HEAD), |b| b.bottom);
    (width, bottom + roster_height(roster, dpi))
}

// Analytic antialiasing keeps the tiny clock hands and leaf readable at 125%.
fn segment(x: f32, y: f32, dx: f32, dy: f32) -> f32 {
    let t = ((x * dx + y * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
    (x - t * dx).hypot(y - t * dy)
}
fn icon(kind: usize, x: f32, y: f32, scale: f32, t: &Theme) -> u32 {
    let ink = |base, c, d: f32| mix(base, c, 0.5 - d * scale);
    if kind == 3 {
        // A warm paw with four separated toes and a softly lobed pad.
        let u = x.abs();
        let toes = ((u - 2.05).hypot((y + 4.65) * 0.81) - 1.65)
            .min((u - 5.45).hypot((y + 1.7) * 0.82) - 1.58);
        let pad = ((u - 2.).hypot((y - 3.45) * 0.95) - 2.85).min(x.hypot(y - 1.7) - 2.95);
        return ink(
            t.card,
            if t.card == DAY.card {
                0xbd6442
            } else {
                0xffb488
            },
            toes.min(pad),
        );
    }
    if kind == 1 {
        let r = x.hypot(y);
        let face = ink(t.card, mix(t.card, t.blue, 0.09), r - 6.);
        let d = (r - 5.9)
            .abs()
            .min(segment(x, y, 0., -3.4))
            .min(segment(x, y, 2.7, 1.6));
        return ink(face, t.blue, d - 0.73);
    }
    // A sprout in a small clay pot, matching the fermentation countdown.
    let leaf = |u: f32, v: f32| {
        (0.86 * u - 0.51 * v).abs() * 0.55 + (0.51 * u + 0.86 * v).abs().powf(1.6) * 0.53 - 1.86
    };
    let stem = segment(x, y - 2., 0., -4.6) - 0.72;
    let d = leaf(x - 2.9, y + 4.3)
        .min(leaf(-x - 2.7, y + 2.8))
        .min(stem);
    let plant = ink(t.card, t.green, d);
    let rim = segment(x + 4.8, y - 1.5, 9.6, 0.) - 0.93;
    let pot = (x.abs() + 0.23 * (y - 2.) - 4.5).max((y - 4.).abs() - 2.4);
    ink(
        plant,
        if t.card == DAY.card {
            0xad6632
        } else {
            0xf2bd7e
        },
        rim.min(pot),
    )
}

pub(super) fn page_at(total: usize, dpi: i32, width: i32, x: i32, bottom: i32) -> Option<usize> {
    let pad = scaled(14, dpi);
    let span = width - 2 * pad;
    if total <= PER_PAGE || span <= 0 || !(1..=scaled(18, dpi)).contains(&bottom) {
        return None;
    }
    Some((x - pad).clamp(0, span - 1) as usize * total.div_ceil(PER_PAGE) / span as usize)
}
pub(super) fn roster_height(roster: &Roster, dpi: i32) -> i32 {
    if !roster.expanded() {
        return 0;
    }
    scaled(if roster.list_len() > PER_PAGE { 51 } else { 40 }, dpi)
        + scaled(23, dpi) * roster.list_len().clamp(1, PER_PAGE) as i32
}
unsafe fn draw_roster(canvas: &mut Surface, t: &Theme, dpi: i32, top: i32, roster: &Roster) {
    let history = roster.recorded();
    let rows = roster.rows.as_deref().unwrap_or_default();
    let px = |x| scaled(x, dpi);
    let w = canvas.width;
    let dc = canvas.dc;
    let line = |left, right, y, h| RECT {
        left,
        top: y,
        right,
        bottom: y + h,
    };
    let text = DT_SINGLELINE | DT_VCENTER;
    let pad = px(14);
    let edge = w - pad;
    let heading = top + px(7);
    let mut y = top + px(32);
    let row = px(23);
    let brush = CreateSolidBrush(mix(t.card, t.line, 0.76).swap_bytes() >> 8);
    FillRect(dc, &line(pad, edge, top, px(1).max(1)), brush);
    DeleteObject(brush);
    let tag = line(pad, pad + px(63), heading, px(21));
    let tag_brush = CreateSolidBrush(mix(t.card, t.blue, 0.13).swap_bytes() >> 8);
    let clip = CreateRoundRectRgn(
        tag.left,
        tag.top,
        tag.right + 1,
        tag.bottom + 1,
        px(12),
        px(12),
    );
    FillRgn(dc, clip, tag_brush);
    DeleteObject(clip);
    DeleteObject(tag_brush);
    let _font = Font::select(dc, px(12), 600);
    let (title, count) = if history.is_some() {
        (
            "本轮录入",
            format!("共 {} 项 · 最近优先", roster.list_len()),
        )
    } else {
        (
            "今日生物",
            format!("解锁 / 升星 · {} 种", roster.list_len()),
        )
    };
    label(dc, title, t.blue, tag, text | DT_CENTER);
    label(
        dc,
        &count,
        t.ink,
        line(tag.right + px(8), edge, heading, px(21)),
        text,
    );
    if roster.list_len() > PER_PAGE {
        let pages = roster.list_len().div_ceil(PER_PAGE) as i32;
        let x = |n| pad + (edge - pad) * n / pages;
        let track = top + roster_height(roster, dpi) - px(12);
        for i in 0..pages {
            let c = if i == roster.page as i32 {
                t.blue
            } else {
                mix(t.card, t.line, 0.82)
            };
            let brush = CreateSolidBrush(c.swap_bytes() >> 8);
            FillRect(
                dc,
                &line(x(i), (x(i + 1) - px(2)).max(x(i) + 1), track, px(4)),
                brush,
            );
            DeleteObject(brush);
        }
        label(
            dc,
            &format!(
                "{} / {}",
                roster.page + 1,
                roster.list_len().div_ceil(PER_PAGE)
            ),
            mix(t.ink, t.muted, 0.5),
            line(pad, edge, heading, px(21)),
            text | DT_RIGHT,
        );
    }
    let _font = Font::select(dc, px(13), 400);
    if roster.list_len() == 0 {
        label(
            dc,
            if history.is_some() {
                "本轮还没有新记录"
            } else {
                "今天还没有新记录"
            },
            mix(t.ink, t.muted, 0.45),
            line(pad, edge, y, row),
            text | DT_CENTER,
        );
    }
    if let Some(entries) = history {
        for entry in entries {
            let limit = {
                let _small = Font::select(dc, px(12), 400);
                let limit = edge - extent(dc, &entry.detail) - px(10);
                label(
                    dc,
                    &entry.detail,
                    t.blue,
                    line(limit, edge, y, row),
                    text | DT_RIGHT,
                );
                limit
            };
            let available = (limit - pad - px(2)).max(1);
            let natural = extent(dc, &entry.name).max(1);
            let fitted = (px(13) * available / natural).clamp(px(9), px(13));
            let _fit = (natural > available).then(|| Font::select(dc, fitted, 400));
            label(
                dc,
                &entry.name,
                t.ink,
                line(pad + px(2), limit, y, row),
                text,
            );
            y += row;
        }
        return;
    }
    for entry in rows {
        let radiant = entry.stars == 4;
        let limit = edge - px(if radiant { 88 } else { 52 });
        let available = (limit - pad).max(1);
        let natural = extent(dc, &entry.name).max(1);
        let fitted = (px(13) * available / natural).clamp(px(9), px(13));
        let font = (natural > available).then(|| Font::select(dc, fitted, 400));
        label(
            dc,
            &entry.name,
            t.ink,
            line(pad + px(2), limit, y, row),
            text,
        );
        drop(font);
        if radiant {
            let _small = Font::select(dc, px(11), 600);
            label(
                dc,
                "焕彩",
                t.lavender,
                line(limit, edge - px(52), y, row),
                text | DT_RIGHT,
            );
        }
        let _stars = Font::select(dc, px(16), 600);
        for n in 0..entry.stars.min(3) as i32 {
            let color = if radiant {
                [t.lavender, t.blue, t.coral][n as usize]
            } else if t.card == DAY.card {
                0xd88a18
            } else {
                0xffcb65
            };
            label(
                dc,
                "★",
                color,
                line(edge - px(16 * (n + 1)), edge - px(16 * n), y, row),
                text | DT_CENTER,
            );
        }
        y += row;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn draw(
    dc: HDC,
    visible: i32,
    layout_width: i32,
    opacity: f32,
    height: i32,
    dpi: i32,
    dark: bool,
    face: usize,
    engine: &str,
    clock: &str,
    fertilizer: &str,
    tracking: &str,
    name: &str,
    summary: &str,
    detail: &str,
    roster: &Roster,
) {
    let width = if opacity <= 0. {
        visible
    } else {
        visible.max(layout_width)
    };
    let Some(mut canvas) = Surface::new(dc, width, height) else {
        return;
    };
    let t = if dark { &NIGHT } else { &DAY };
    let px = |n| scaled(n, dpi);
    let scale = dpi.max(1) as f32 / 96.;
    let top = px(HEAD);
    let color = match engine {
        "WGC" => t.green,
        "GDI" => t.blue,
        "混合" => t.lavender,
        "重试" => t.coral,
        _ => mix(t.ink, t.muted, 0.4),
    };
    let (columns, centers) = header(width, dpi);
    // Muted labels show the configured engine without claiming a live frame.
    let engine = match engine {
        "待机" => "WGC",
        "GDI待机" => "GDI",
        other => other,
    };
    let count = roster.total.to_string();
    let texts = [engine, clock, fertilizer, &count];
    let colors = [
        color,
        t.ink,
        if fertilizer == "已好" {
            t.green
        } else if fertilizer == "--:--" {
            mix(t.ink, t.muted, 0.6)
        } else {
            t.ink
        },
        t.ink,
    ];
    let bodies = stack(canvas.dc, dpi, width, tracking, name, summary, detail);
    let sections = || {
        bodies
            .iter()
            .zip([t.green, t.blue])
            .filter_map(|(body, color)| body.as_ref().map(|b| (b, color)))
    };
    let _font = Font::select(canvas.dc, px(12), 600);
    let pixels = canvas.pixels();
    pixels.fill(t.card);
    for (y, row) in pixels.chunks_exact_mut(width as usize).enumerate() {
        let y = y as i32;
        if y < top {
            let v = (y as f32 + 0.5 - top as f32 / 2.) / scale;
            for (i, cx) in centers.iter().copied().enumerate() {
                if i > 0 && v.abs() < 6.5 {
                    row[columns[i] as usize..(columns[i] + px(1).max(1)).min(width) as usize]
                        .fill(t.line);
                }
                if i != 0 && v.abs() < 10. {
                    for x in (cx - px(10)).max(0)..(cx + px(10)).min(width) {
                        row[x as usize] =
                            icon(i, (x as f32 + 0.5 - cx as f32) / scale, v, scale, t);
                    }
                }
            }
        } else if let Some((b, accent)) = sections().find(|(b, _)| y >= b.divider && y < b.bottom) {
            if y < b.divider + px(1).max(1) && width > 2 * px(12) {
                row[px(12) as usize..(width - px(12)) as usize].fill(mix(t.card, t.line, 0.76));
            }
            let r = b.badge;
            if y >= r.top && y < r.bottom {
                let radius = px(6).min((r.right - r.left) / 2) as f32;
                let dist = |p: i32, l: i32, h: i32| {
                    (radius - ((p - l).min(h - 1 - p) as f32 + 0.5)).max(0.)
                };
                let v = dist(y, r.top, r.bottom);
                for x in r.left..r.right.min(width) {
                    let coverage = radius + 0.5 - v.hypot(dist(x, r.left, r.right));
                    row[x as usize] = mix(
                        t.card,
                        mix(t.card, accent, if dark { 0.17 } else { 0.11 }),
                        coverage,
                    );
                }
            }
        }
    }
    avatar(pixels, width, centers[0], top, px(20), face);
    for i in 0..texts.len() {
        label(
            canvas.dc,
            texts[i],
            colors[i],
            RECT {
                left: centers[i] + px(12),
                top: 0,
                right: columns[i + 1] - px(2),
                bottom: top,
            },
            DT_SINGLELINE | DT_VCENTER,
        );
    }
    let mut list_top = top;
    for (b, accent) in sections() {
        list_top = b.bottom;
        b.name.paint(canvas.dc, accent, true);
        b.summary.paint(canvas.dc, t.ink, false);
        if let Some(detail) = &b.detail {
            detail.paint(canvas.dc, mix(t.ink, t.muted, 0.42), false);
        }
    }
    if roster.expanded() && height > list_top {
        draw_roster(&mut canvas, t, dpi, list_top, roster);
    }
    if opacity < 1. && height > top {
        GdiFlush();
        for pixel in &mut canvas.pixels()[(top * width) as usize..] {
            *pixel = mix(t.card, *pixel, opacity);
        }
    }
    canvas.present(dc, visible);
}

pub(super) fn important_size(dpi: i32) -> (i32, i32) {
    (scaled(268, dpi), scaled(150, dpi))
}
fn button(dpi: i32) -> RECT {
    let px = |v| scaled(v, dpi);
    RECT {
        left: px(22),
        top: px(96),
        right: px(246),
        bottom: px(132),
    }
}
// Distance to a rounded rectangle's edge, in device pixels. Negative inside.
fn edge(r: &RECT, radius: f32, x: i32, y: i32) -> f32 {
    let dx = radius - (x - r.left).min(r.right - 1 - x) as f32 - 0.5;
    let dy = radius - (y - r.top).min(r.bottom - 1 - y) as f32 - 0.5;
    dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - radius
}
pub(super) fn important_hit(dpi: i32, x: i32, y: i32) -> bool {
    edge(&button(dpi), scaled(12, dpi) as f32, x, y) <= 0.
}
pub(super) unsafe fn important(dc: HDC, text: &str, dpi: i32, dark: bool, pressed: bool) {
    let (width, height) = important_size(dpi);
    let Some(mut canvas) = Surface::new(dc, width, height) else {
        return;
    };
    let t = if dark { &NIGHT } else { &DAY };
    let px = |v| scaled(v, dpi);
    let card = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    let action = button(dpi);
    let yellow = if pressed { 0xf2c641 } else { 0xf7d35e };
    let pixels = canvas.pixels();
    for (i, pixel) in pixels.iter_mut().enumerate() {
        let (x, y) = (i as i32 % width, i as i32 / width);
        let outline = edge(&card, px(18) as f32, x, y) + px(1) as f32 + 0.5;
        let fill = 0.5 - edge(&action, px(12) as f32, x, y);
        *pixel = mix(mix(t.card, t.line, outline), yellow, fill);
        let dx = (x - width / 2).abs();
        let dy = (y - px(30)).abs();
        if dx >= px(64) && dx < px(108) && dy < px(1) {
            *pixel = t.line;
        }
        if (dx - px(60)).abs() + dy <= px(3) {
            *pixel = t.muted;
        }
    }
    avatar(pixels, width, px(102), px(60), px(30), 0);
    let center = DT_CENTER | DT_SINGLELINE | DT_VCENTER;
    let line = |size, weight, text: &str, color, rect| {
        let _font = Font::select(canvas.dc, px(size), weight);
        label(canvas.dc, text, color, rect, center);
    };
    line(
        14,
        600,
        "重要提示",
        t.blue,
        RECT {
            left: px(122),
            top: px(14),
            right: px(182),
            bottom: px(46),
        },
    );
    line(
        22,
        700,
        text,
        t.ink,
        RECT {
            left: px(12),
            top: px(48),
            right: width - px(12),
            bottom: px(84),
        },
    );
    line(15, 600, "确认", DAY.ink, action);
    canvas.present(dc, width);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};
    #[test]
    fn important_card_fits_both_themes_and_button_matches_hit_region() {
        unsafe {
            for dpi in [96, 120, 144, 192] {
                let (width, height) = important_size(dpi);
                for dark in [false, true] {
                    let mut canvas = Surface::new(null_mut(), width, height).unwrap();
                    let text = "肥料发酵完成";
                    important(canvas.dc, text, dpi, dark, false);
                    GdiFlush();
                    let _font = Font::select(canvas.dc, scaled(22, dpi), 700);
                    assert!(extent(canvas.dc, text) < width - scaled(24, dpi));
                    let pixels = canvas.pixels();
                    let mut yellow = 0;
                    for (i, p) in pixels.iter().enumerate() {
                        if p & 0xffffff == 0xf7d35e {
                            assert!(important_hit(dpi, i as i32 % width, i as i32 / width));
                            yellow += 1;
                        }
                    }
                    assert!(yellow > width * height / 8);
                }
            }
        }
    }
    #[test]
    fn gather_receipt_keeps_the_reason_and_confirmation_count() {
        let receipt = super::super::Notice::Gather.panel(
            "本轮结束 · 已开启 1/3\n已点确认 2 次，需对方接受 · 1 人今日次数已满 · 字形相近已跳过",
        );
        assert_eq!(receipt.name, "自动同意采集");
        check_receipt(receipt);
    }
    #[test]
    fn continuous_capture_keeps_exit_hint_and_full_result_at_minimum_width() {
        check_receipt(
            super::super::Notice::Continuous
                .panel("本轮 8 项 · 悬停查看 · Alt+W 退出\n已录入生物 1 个　新增 银鱼 1星\n未录入 1 个　已有 黑鱼 2星（保留焕彩）"),
        );
    }
    #[test]
    fn only_additions_are_bold_even_when_wrapped() {
        let added = "新增 完美 4星　时鱼汤　·　入门 1星　炒鲜蔬";
        let result =
            format!("已录入菜肴熟练度 3 道　{added}　·　升星 熟练 3星　菜汤\n未录入 1 道　已有 汤");
        for text in [
            "已录入生物 1 个　升星 银鱼 2星",
            "未录入 1 个　已有 银鱼",
            "上架结果　新增 商品",
        ] {
            assert!(added_group(text).is_none());
        }
        for dpi in [96, 120, 144, 192] {
            unsafe {
                let sheet = Surface::new(null_mut(), 360, 640).unwrap();
                for (name, summary, detail) in [
                    ("持续录入", "本轮 3 项", result.as_str()),
                    ("手动识别", result.lines().next().unwrap(), ""),
                    ("自动录入", "已录入生物 1 个　新增 银鱼 1星", ""),
                ] {
                    let card = body(sheet.dc, dpi, 360, scaled(HEAD, dpi), name, summary, detail);
                    let block = card.detail.as_ref().unwrap_or(&card.summary);
                    let mut bold = String::new();
                    let mut full = String::new();
                    for run in &block.runs {
                        let part = String::from_utf16(&block.text[run.range.clone()]).unwrap();
                        if run.weight == 700 {
                            bold.push_str(&part);
                        }
                        full.push_str(&part);
                        let _font = Font::select(sheet.dc, block.size, run.weight);
                        assert!(run.x + extent(sheet.dc, &part) <= block.rect.right);
                        assert!((block.rect.top..block.rect.bottom).contains(&run.y));
                    }
                    assert_eq!(
                        bold,
                        if name == "自动录入" {
                            "新增 银鱼 1星"
                        } else {
                            added
                        }
                    );
                    assert_eq!(
                        full,
                        if detail.is_empty() { summary } else { detail }.replace('\n', "")
                    );
                }
            }
        }
    }
    #[test]
    fn manual_capture_separates_recorded_and_skipped_names() {
        let receipt = super::super::Notice::Recognition
            .panel("已录入生物 1 个　新增 银鱼 1星\n未录入 1 个　已有 黑鱼 2星（保留焕彩）");
        assert_eq!(receipt.summary, "已录入生物 1 个　新增 银鱼 1星");
        assert_eq!(receipt.detail, "未录入 1 个　已有 黑鱼 2星（保留焕彩）");
        check_receipt(receipt);
    }
    fn check_receipt(receipt: super::super::status::Status) {
        for dpi in [96, 120, 144, 192] {
            unsafe {
                let sheet = Surface::new(null_mut(), 720, 600).unwrap();
                let (width, height) = measure(
                    sheet.dc,
                    dpi,
                    360,
                    "",
                    receipt.name,
                    &receipt.summary,
                    &receipt.detail,
                    &Roster::default(),
                );
                let layout = body(
                    sheet.dc,
                    dpi,
                    width,
                    scaled(HEAD, dpi),
                    receipt.name,
                    &receipt.summary,
                    &receipt.detail,
                );
                assert!(width <= 360 && layout.bottom <= height);
                let detail = layout.detail.unwrap();
                assert!(detail.rect.top >= layout.summary.rect.bottom);
                assert!(detail.rect.bottom < height);
                for (block, expected) in [
                    (layout.summary, &receipt.summary),
                    (detail, &receipt.detail),
                ] {
                    assert_eq!(
                        String::from_utf16(&block.text).unwrap().replace('\n', ""),
                        expected.replace('\n', "")
                    );
                }
            }
        }
    }
    #[test]
    fn capture_history_preserves_today_count_and_fits_both_themes() {
        use super::super::Recorded;
        let entries = [
            ("银鱼", "生物 · 1星"),
            ("马口鱼", "生物 · 3星"),
            ("美丽月蝶鱼", "生物 · 焕彩"),
            ("时鱼汤", "菜肴 · 完美 4星"),
            ("粉红工具箱", "家具"),
            ("瘦小水稻", "植物"),
            ("白百合", "植物"),
            ("虹鳟", "生物 · 2星"),
        ];
        let list = Roster {
            total: 2,
            page: 0,
            rows: None,
            history: Some(
                entries
                    .iter()
                    .enumerate()
                    .map(|(i, (name, detail))| Recorded {
                        key: i.to_string(),
                        name: name.to_string(),
                        detail: detail.to_string(),
                        value: 1,
                    })
                    .collect(),
            ),
        };
        assert_eq!(list.total, 2);
        assert_eq!(list.recorded().unwrap().len(), PER_PAGE);
        let status = "本轮 8 项 · 悬停查看 · Alt+W 退出";
        let result = "已录入生物 2 个　新增 银鱼 1星　·　升星 马口鱼 3星\n未录入 1 个　已有 黑鱼 2星（保留焕彩）";
        for dpi in [96, 120, 144, 192] {
            unsafe {
                let width = scaled(360, dpi);
                let mut sheet = Surface::new(null_mut(), width * 2, scaled(480, dpi)).unwrap();
                let dc = sheet.dc;
                let (w, h) = measure(dc, dpi, width, "", "持续录入", status, result, &list);
                assert!(w <= width && h <= sheet.height);
                assert_eq!(
                    h,
                    body(dc, dpi, w, scaled(HEAD, dpi), "持续录入", status, result).bottom
                        + roster_height(&list, dpi)
                );
                sheet.pixels().fill(0xe2e8ef);
                for (cx, dark) in [(width / 2, false), (width * 3 / 2, true)] {
                    let x = cx - w / 2;
                    let radius = scaled(24, dpi);
                    let clip = CreateRoundRectRgn(x, 16, x + w + 1, h + 17, radius, radius);
                    SelectClipRgn(dc, clip);
                    DeleteObject(clip);
                    SetViewportOrgEx(dc, x, 16, null_mut());
                    draw(
                        dc,
                        w,
                        w,
                        1.,
                        h,
                        dpi,
                        dark,
                        4,
                        "WGC",
                        "11:08",
                        "1:12:34",
                        "",
                        "持续录入",
                        status,
                        result,
                        &list,
                    );
                    SetViewportOrgEx(dc, 0, 0, null_mut());
                    SelectClipRgn(dc, null_mut());
                }
                GdiFlush();
                if dpi == 144 && std::env::var_os("TOOLBOX_CAPTURE_PREVIEW").is_some() {
                    let count = ((h + 32) * sheet.width) as usize;
                    let rgb: Vec<_> = sheet.pixels()[..count]
                        .iter()
                        .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
                        .collect();
                    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../artifacts/tasks/capture-bold");
                    fs::create_dir_all(&dir).unwrap();
                    let file = fs::File::create(dir.join("浮窗预览.png")).unwrap();
                    let mut encoder = png::Encoder::new(file, sheet.width as u32, (h + 32) as u32);
                    encoder.set_color(png::ColorType::Rgb);
                    encoder.set_depth(png::BitDepth::Eight);
                    encoder
                        .write_header()
                        .unwrap()
                        .write_image_data(&rgb)
                        .unwrap();
                }
            }
        }
    }
    #[test]
    fn tracking_wraps_above_the_task_and_roster_in_both_themes() {
        let tracking = "焕彩 / 新图鉴 · 美丽月蝶鱼（左上）\n金色 · 三色锦鲤（右下）\n可升星 · 青鳉 1→3 星（中间）\n另有 2 个目标";
        let (name, summary, detail) = (
            "烹饪",
            "第 2 / 5 轮 · 等待出锅",
            "高品质开启 · 食材变化时停止",
        );
        let list = Roster::new(&[], Some(0));
        for dpi in [96, 120, 144, 192] {
            unsafe {
                let width = scaled(360, dpi);
                let mut sheet = Surface::new(null_mut(), width * 2, scaled(400, dpi)).unwrap();
                let dc = sheet.dc;
                let (w, h) = measure(dc, dpi, width, tracking, name, summary, detail, &list);
                let [Some(banner), Some(task)] = stack(dc, dpi, w, tracking, name, summary, detail)
                else {
                    panic!("缺少追踪或任务")
                };
                assert_eq!(banner.divider, scaled(HEAD, dpi));
                assert!(banner.summary.rect.bottom < task.divider);
                assert!(task.divider < task.badge.top);
                assert_eq!(task.bottom + roster_height(&list, dpi), h);
                assert!(w <= width && h + 32 <= sheet.height);
                assert_eq!(String::from_utf16(&banner.summary.text).unwrap(), tracking);
                let (_, only) = measure(dc, dpi, width, tracking, "", "", "", &Roster::default());
                assert_eq!(only, banner.bottom);
                sheet.pixels().fill(0xe2e8ef);
                for (cx, dark) in [(width / 2, false), (width * 3 / 2, true)] {
                    let x = cx - w / 2;
                    let radius = scaled(24, dpi);
                    let clip = CreateRoundRectRgn(x, 16, x + w + 1, h + 17, radius, radius);
                    SelectClipRgn(dc, clip);
                    DeleteObject(clip);
                    SetViewportOrgEx(dc, x, 16, null_mut());
                    draw(
                        dc, w, w, 1., h, dpi, dark, 4, "WGC", "11:08", "1:12:34", tracking, name,
                        summary, detail, &list,
                    );
                    SetViewportOrgEx(dc, 0, 0, null_mut());
                    SelectClipRgn(dc, null_mut());
                    GdiFlush();
                    let pixels = sheet.pixels();
                    let theme = if dark { &NIGHT } else { &DAY };
                    for (b, accent) in [(&banner, theme.green), (&task, theme.blue)] {
                        let row = (16 + b.badge.top + 2) * width * 2 + x;
                        let at = row + (b.badge.left + b.badge.right) / 2;
                        assert_eq!(
                            pixels[at as usize] & 0xffffff,
                            mix(theme.card, accent, if dark { 0.17 } else { 0.11 })
                        );
                    }
                }
                if dpi == 144 && std::env::var_os("TOOLBOX_TRACKING_PREVIEW").is_some() {
                    let count = ((h + 32) * sheet.width) as usize;
                    let rgb: Vec<_> = sheet.pixels()[..count]
                        .iter()
                        .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
                        .collect();
                    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../artifacts/tasks/tracking-broadcast");
                    fs::create_dir_all(&dir).unwrap();
                    let file = fs::File::create(dir.join("tracking.png")).unwrap();
                    let mut encoder = png::Encoder::new(file, sheet.width as u32, (h + 32) as u32);
                    encoder.set_color(png::ColorType::Rgb);
                    encoder.set_depth(png::BitDepth::Eight);
                    encoder
                        .write_header()
                        .unwrap()
                        .write_image_data(&rgb)
                        .unwrap();
                }
            }
        }
    }
    #[test]
    fn page_strip_handles_large_lists_and_uneven_last_pages() {
        for dpi in [96, 120, 144, 192] {
            let w = scaled(306, dpi);
            assert_eq!(page_at(6, dpi, w, 10, 8), None);
            assert_eq!(page_at(319, dpi, w, 0, 8), Some(0));
            assert_eq!(page_at(319, dpi, w, w - 1, 8), Some(53));
            assert_eq!(page_at(13, dpi, w, w / 2, 8), Some(1));
            assert_eq!(page_at(13, dpi, w, w / 2, scaled(19, dpi)), None);
        }
    }
    #[test]
    fn stationary_header_at_every_width_and_dpi() {
        for dpi in [96, 120, 144, 168, 192] {
            let base = scaled(BASE, dpi);
            let (cols, icons) = header(base, dpi);
            for w in base..=scaled(404, dpi) {
                let (c, a) = header(w, dpi);
                let delta = w / 2 - base / 2;
                assert_eq!(c.map(|x| x - delta), cols);
                assert_eq!(a.map(|x| x - delta), icons);
            }
            unsafe {
                let top = scaled(HEAD, dpi);
                let mut sheet = Surface::new(null_mut(), scaled(410, dpi), top * 3).unwrap();
                let mut reference = vec![];
                for (width, layout, opacity) in [
                    (base, base, 0.),
                    (base + 19, scaled(306, dpi), 0.5),
                    (scaled(306, dpi), scaled(306, dpi), 1.),
                ] {
                    draw(
                        sheet.dc,
                        width,
                        layout,
                        opacity,
                        sheet.height,
                        dpi,
                        false,
                        1,
                        "WGC",
                        "18:28",
                        "1:12:34",
                        "",
                        "烹饪",
                        "等待出锅",
                        "高品质开",
                        &Roster {
                            total: 128,
                            ..Default::default()
                        },
                    );
                    GdiFlush();
                    let left = (width / 2 - base / 2) as usize;
                    let stride = sheet.width as usize;
                    let row: Vec<_> = sheet
                        .pixels()
                        .chunks_exact(stride)
                        .take(top as usize)
                        .flat_map(|r| r[left..left + base as usize].iter().copied())
                        .collect();
                    if reference.is_empty() {
                        reference = row;
                    } else {
                        assert!(reference == row, "dpi={dpi} width={width}");
                    }
                }
            }
        }
    }
    #[test]
    #[ignore = "离屏导出展开与收起动画"]
    fn preview_motion() {
        use super::super::{pace, status, Frame, Motion};
        use std::io::Write;
        use std::time::{Duration, Instant};
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../artifacts/本地归档/island1828");
        fs::create_dir_all(&path).unwrap();
        let mut out = std::io::BufWriter::new(fs::File::create(path.join("frames.rgb")).unwrap());
        unsafe {
            let mut sheet = Surface::new(null_mut(), 640, 208).unwrap();
            let dpi = 144;
            let panel = status::Status {
                name: "烹饪",
                summary: "第 2 / 5 轮 · 等待出锅".into(),
                detail: "高品质开启 · 食材变化时停止".into(),
                source: Some(1),
            };
            let full = Frame::new(
                measure(
                    sheet.dc,
                    dpi,
                    600,
                    "",
                    panel.name,
                    &panel.summary,
                    &panel.detail,
                    &Roster::default(),
                ),
                true,
            );
            let small = Frame::new(compact(dpi, 600), false);
            for (from, to, ms) in [(small, full, pace::OPEN_MS), (full, small, pace::CLOSE_MS)] {
                let start = Instant::now();
                let m = Motion {
                    from,
                    to,
                    start,
                    current: from,
                    body: panel.clone(),
                    roster: Default::default(),
                    layout_width: full.width,
                };
                for elapsed in (0..=ms).step_by(10) {
                    let f = m.at(start + Duration::from_millis(elapsed as u64));
                    sheet.pixels().fill(0xdbe7eb);
                    let x = 320 - f.width / 2;
                    let dc = sheet.dc;
                    let clip = CreateRoundRectRgn(
                        x,
                        20,
                        x + f.width + 1,
                        20 + f.height + 1,
                        f.round(dpi),
                        f.round(dpi),
                    );
                    SelectClipRgn(dc, clip);
                    DeleteObject(clip);
                    SetViewportOrgEx(dc, x, 20, null_mut());
                    draw(
                        dc,
                        f.width,
                        full.width,
                        f.opacity(),
                        f.height,
                        dpi,
                        false,
                        if f.open == 0. { 0 } else { 2 },
                        "WGC",
                        "18:28",
                        "1:12:34",
                        "",
                        panel.name,
                        &panel.summary,
                        &panel.detail,
                        &Roster::default(),
                    );
                    SetViewportOrgEx(dc, 0, 0, null_mut());
                    SelectClipRgn(dc, null_mut());
                    GdiFlush();
                    let rgb: Vec<_> = sheet
                        .pixels()
                        .iter()
                        .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
                        .collect();
                    out.write_all(&rgb).unwrap();
                }
            }
        }
    }
    #[test]
    fn portraits_are_distinct_and_visible_at_each_scale() {
        for i in 0..PORTRAITS {
            for j in 0..i {
                assert_ne!(portrait(i), portrait(j));
            }
            for dpi in [96, 120, 144, 192] {
                let mut canvas = vec![0x123456; 64 * 64];
                avatar(&mut canvas, 64, 32, 64, scaled(20, dpi), i);
                assert!(canvas.iter().filter(|&&p| p != 0x123456).count() > 80);
                assert_eq!(canvas[0], 0x123456);
            }
        }
    }
    #[test]
    #[ignore = "仅在本地离屏导出今日生物浮窗"]
    fn roster_preview() {
        let entries =
            [("美丽月蝶鱼", 4), ("蓝闪蝶", 3), ("金鱼", 2), ("小丑鱼", 1)].map(|(name, stars)| {
                super::super::Creature {
                    name: name.into(),
                    stars,
                }
            });
        unsafe {
            let dpi = 144;
            let mut sheet = Surface::new(null_mut(), 1032, 900).unwrap();
            let dc = sheet.dc;
            sheet.pixels().fill(0xe2e8ef);
            let mut y = 24;
            for (list, name, summary, detail) in [
                (Roster::new(&entries, None), "", "", ""),
                (Roster::new(&entries, Some(0)), "", "", ""),
                (
                    Roster::new(&entries, Some(0)),
                    "烹饪",
                    "第 2 / 5 轮 · 等待出锅",
                    "高品质开启 · 食材变化时停止",
                ),
                (Roster::new(&[], Some(0)), "", "", ""),
            ] {
                let (w, h) = measure(dc, dpi, 480, "", name, summary, detail, &list);
                assert!(y + h < sheet.height);
                for (cx, dark) in [(258, false), (774, true)] {
                    let x = cx - w / 2;
                    let radius = if list.rows.is_none() {
                        h
                    } else {
                        scaled(24, dpi)
                    };
                    let clip = CreateRoundRectRgn(x, y, x + w + 1, y + h + 1, radius, radius);
                    SelectClipRgn(dc, clip);
                    DeleteObject(clip);
                    SetViewportOrgEx(dc, x, y, null_mut());
                    draw(
                        dc,
                        w,
                        w,
                        1.,
                        h,
                        dpi,
                        dark,
                        if name.is_empty() { 0 } else { 4 },
                        "WGC",
                        "11:08",
                        "1:12:34",
                        "",
                        name,
                        summary,
                        detail,
                        &list,
                    );
                    SetViewportOrgEx(dc, 0, 0, null_mut());
                    SelectClipRgn(dc, null_mut());
                }
                y += h + 20;
            }
            GdiFlush();
            let count = (y * sheet.width) as usize;
            let rgb: Vec<_> = sheet.pixels()[..count]
                .iter()
                .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
                .collect();
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../artifacts/本地归档/今日生物");
            fs::create_dir_all(&dir).unwrap();
            let file = fs::File::create(dir.join("浮窗预览.png")).unwrap();
            let mut encoder = png::Encoder::new(file, sheet.width as u32, y as u32);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&rgb).unwrap();
            writer.finish().unwrap();
        }
    }
    #[test]
    #[ignore = "离屏绘制顶部浮窗日夜主题，写入本地归档"]
    fn island_paint_preview() {
        unsafe {
            let samples = [
                ("待机", "08:05", "--:--", "", "", ""),
                (
                    "WGC",
                    "10:21",
                    "1:12:34",
                    "烹饪",
                    "2/5 轮 · 等待出锅",
                    "高品质开 · 换料停止",
                ),
                (
                    "GDI",
                    "12:30",
                    "12:34",
                    "购买",
                    "蛋 × 10 · 核对扣款",
                    "已核对 20/30 件",
                ),
                (
                    "WGC",
                    "16:42",
                    "00:08",
                    "收杆",
                    "提竿控线",
                    "根据线色自动拉扯",
                ),
                ("待机", "18:36", "已好", "", "", ""),
                (
                    "WGC",
                    "21:18",
                    "--:--",
                    "自动录入",
                    "手账已有记录，未修改",
                    "美丽月蝶鱼，保留3星",
                ),
            ];
            let dpi = 144;
            let mut sheet = Surface::new(null_mut(), 1140, 1180).unwrap();
            let dc = sheet.dc;
            sheet.pixels().fill(0xe3e8ef);
            for d in [96, 120, 144, 192] {
                avatar(sheet.pixels(), 1140, 20, 40, scaled(20, d), 0);
                let max = scaled(270, d);
                let (w, h) = measure(
                    dc,
                    d,
                    max,
                    "",
                    "游戏截图",
                    "保存成功",
                    &"W".repeat(150),
                    &Roster::default(),
                );
                assert!(w <= max && h > scaled(90, d));
                assert_eq!(
                    measure(dc, d, max, "", "", "隐藏", "隐藏", &Roster::default()),
                    (scaled(BASE, d), scaled(HEAD, d))
                );
            }
            sheet.pixels().fill(0xe3e8ef);
            let mut y = 24;
            for (face, (engine, clock, fertilizer, name, summary, detail)) in
                samples.into_iter().enumerate()
            {
                let (w, h) = measure(dc, dpi, 520, "", name, summary, detail, &Roster::default());
                assert!(w <= 520 && y + h + 24 <= sheet.height);
                for (center, dark) in [(285, false), (855, true)] {
                    let x = center - w / 2;
                    let round = if name.is_empty() { h } else { scaled(24, dpi) };
                    let clip = CreateRoundRectRgn(x, y, x + w + 1, y + h + 1, round, round);
                    SelectClipRgn(dc, clip);
                    DeleteObject(clip);
                    SetViewportOrgEx(dc, x, y, null_mut());
                    draw(
                        dc,
                        w,
                        w,
                        1.,
                        h,
                        dpi,
                        dark,
                        face,
                        engine,
                        clock,
                        fertilizer,
                        "",
                        name,
                        summary,
                        detail,
                        &Roster::default(),
                    );
                    SetViewportOrgEx(dc, 0, 0, null_mut());
                    SelectClipRgn(dc, null_mut());
                }
                y += h + 18;
            }
            assert_ne!(GdiFlush(), 0);
            let height = y + 6;
            let count = (height * sheet.width) as usize;
            let rgb: Vec<_> = sheet.pixels()[..count]
                .iter()
                .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
                .collect();
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../artifacts/本地归档");
            fs::create_dir_all(&dir).unwrap();
            let file = fs::File::create(dir.join("友邻头像浮窗预览.png")).unwrap();
            let mut encoder = png::Encoder::new(file, sheet.width as u32, height as u32);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&rgb).unwrap();
            writer.finish().unwrap();
        }
    }
}

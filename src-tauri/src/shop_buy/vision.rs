//! Detection uses the same 1280 × 720 BGRA client as cooking. Coordinates never come from JS.
use super::masks::*;

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(super) enum Screen {
    Store {
        coins: u32,
        slots: [Option<(i32, i32)>; 3],
    },
    Dialog {
        coins: u32,
        item: usize,
        quantity: u32,
        plus: bool,
    },
    Reward(usize),
}
struct Image<'a>(&'a [u8]);
type Rect = (usize, usize, usize, usize);
type Ink = fn(u8, u8, u8) -> bool;
fn white(r: u8, g: u8, b: u8) -> bool {
    r > 164 && g > 160 && b > 135
}
fn gold(r: u8, _: u8, b: u8) -> bool {
    r.saturating_sub(b) > 64 && r > 168
}
fn dark(_: u8, g: u8, _: u8) -> bool {
    g < 155
}
fn gray(_: u8, g: u8, _: u8) -> bool {
    g < 190
}
impl Image<'_> {
    fn is(&self, x: usize, y: usize, ink: Ink) -> bool {
        let i = (1280 * y + x) * 4;
        ink(self.0[i + 2], self.0[i + 1], self.0[i])
    }
    fn count(&self, (x, y, w, h): Rect, ink: Ink) -> usize {
        (y..y + h)
            .map(|j| (x..x + w).filter(|&i| self.is(i, j, ink)).count())
            .sum()
    }
    fn bounds(&self, (x, y, w, h): Rect, ink: Ink) -> Option<Rect> {
        let (mut l, mut t, mut r, mut b) = (x + w, y + h, 0, 0);
        for j in y..y + h {
            for i in x..x + w {
                if self.is(i, j, ink) {
                    l = l.min(i);
                    t = t.min(j);
                    r = r.max(i + 1);
                    b = b.max(j + 1)
                }
            }
        }
        if r <= l {
            None
        } else {
            Some((l, t, r - l, b - t))
        }
    }
    fn glyph(&self, (x, y, w, h): Rect, ink: Ink, width: usize) -> [u32; 16] {
        std::array::from_fn(|row| {
            let j = y + (2 * row + 1) * h / 32;
            (0..width).fold(0, |v, col| {
                (v << 1) | self.is(x + (2 * col + 1) * w / (2 * width), j, ink) as u32
            })
        })
    }
    fn label(&self, rect: Rect, ink: Ink, pattern: &[u32; 16]) -> bool {
        let Some(boxed) = self.bounds(rect, ink) else {
            return false;
        };
        if boxed.2 * 3 < rect.2 * 2 || boxed.3 * 2 < rect.3 {
            return false;
        }
        self.glyph(boxed, ink, 32)
            .iter()
            .zip(pattern)
            .map(|(a, b)| (a ^ b).count_ones())
            .sum::<u32>()
            <= 157
    }
    fn digit(&self, rect: Rect, ink: Ink) -> Option<u32> {
        let glyph = self.glyph(rect, ink, 12);
        let mut scores = std::array::from_fn::<_, 10, _>(|d| {
            let enlarged = glyph
                .iter()
                .zip(DIGITS[d])
                .map(|(a, b)| (a ^ u32::from(b)).count_ones())
                .sum::<u32>();
            // Compare at the observed resolution too. Enlarging an 11px glyph alone
            // overweights doubled rows, particularly on the small quantity label.
            let (x, y, w, h) = rect;
            let mut errors = 0;
            for j in 0..h {
                for i in 0..w {
                    let mut filled = 0;
                    for dy in 0..4 {
                        for dx in 0..4 {
                            let row = DIGITS[d][(8 * j + 2 * dy + 1) * 2 / h];
                            let bit = 1 << (11 - (8 * i + 2 * dx + 1) * 3 / (2 * w));
                            filled += usize::from(row & bit != 0);
                        }
                    }
                    let expected = if self.is(x + i, y + j, ink) { 16 } else { 0 };
                    errors += filled.abs_diff(expected).pow(2);
                }
            }
            let score = (enlarged + (errors * 192 / (w * h * 256)) as u32) / 2;
            (score, d as u32)
        });
        scores.sort_unstable();
        (scores[0].0 <= 47 && scores[0].0 + 5 <= scores[1].0).then_some(scores[0].1)
    }
    // Parse the entire field. Reject fragments, joined digits, gaps and unrecognised glyphs.
    fn number(&self, (x, y, w, h): Rect, ink: Ink, height: usize) -> Option<u32> {
        let mut value = None;
        let mut left = None;
        let mut previous = None;
        for i in x..=x + w {
            if i < x + w && (y..y + h).any(|j| self.is(i, j, ink)) {
                left.get_or_insert(i);
                continue;
            }
            let Some(l) = left.take() else { continue };
            let rect = self.bounds((l, y, i - l, h), ink)?;
            if rect.3.abs_diff(height) > 2
                || rect.2 * 10 < height * 3
                || rect.2 * 10 > height * 9
                || previous.is_some_and(|p| l + i > p + height * 2 + 2)
            {
                return None;
            }
            let digit = self.digit(rect, ink)?;
            if value == Some(0) {
                return None;
            }
            value = Some(value.unwrap_or(0u32).checked_mul(10)?.checked_add(digit)?);
            previous = Some(l + i);
        }
        value
    }
    fn balance(&self) -> Option<u32> {
        // The badge can expand to the left. Find its coin before reading any digits.
        let right = (935..1150).rev().find(|&x| {
            self.count((x, 34, 1, 13), gold) >= 6 && self.count((x - 16, 34, 16, 13), gold) > 150
        })?;
        if self.count((right - 18, 30, 13, 20), gold) < 200
            || self.count((right + 2, 32, 3, 17), dark) < 45
        {
            return None;
        }
        let x = right + 3;
        let field = (x, 30, 1174 - x, 21);
        let bounds = self.bounds(field, white)?;
        if bounds.0 > x + 8 || bounds.1.abs_diff(33) > 2 {
            return None;
        }
        self.number(field, white, 15)
    }
    // Hue and position of the filling, shell and blue bottle label distinguish the three icons.
    fn icon(&self, x: usize, y: usize) -> Option<usize> {
        let center = (x - 16, y - 14, 32, 28);
        let meat = self.count(center, |r, g, b| {
            r > 220 && (115..191).contains(&g) && b < 152
        });
        let egg = self.count(center, |r, g, b| {
            r > 213 && (174..225).contains(&g) && b < 195 && r.saturating_sub(g) >= 25
        });
        let milk = self.count((x - 15, y + 2, 30, 23), |r, g, b| {
            b > 170 && b.saturating_sub(r) > 38 && g > 125
        });
        match (meat > 410, egg > 580, milk > 205) {
            (true, false, false) => Some(0),
            (false, true, false) => Some(1),
            (false, false, true) => Some(2),
            _ => None,
        }
    }
    fn store_name(&self, rect: Rect, item: usize) -> bool {
        if self.label(rect, dark, [&MEAT, &EGG, &MILK][item]) {
            return true;
        }
        if item != 1 {
            return false;
        }
        let Some(bounds @ (_, _, 12, 12)) = self.bounds(rect, dark) else {
            return false;
        };
        self.glyph(bounds, dark, 32)
            .iter()
            .zip(STORE_EGG_SMALL)
            .map(|(a, b)| (a ^ b).count_ones())
            .sum::<u32>()
            <= 64
    }
    fn store(&self, checks: &mut [&'static str; 3]) -> Option<Screen> {
        if self.count((762, 116, 145, 7), white) < 960
            || !self.label((60, 26, 91, 27), white, &SHOP)
            || !self.label((796, 84, 80, 24), white, &TAB)
        {
            return None;
        }
        let coins = self.balance()?;
        let mut slots = [None; 3];
        for y in [201, 386, 571] {
            for x in [668, 828, 988, 1148] {
                let Some(item) = self.icon(x, y) else {
                    continue;
                };
                if !self.store_name((x - 8, y + 59, 16, 19), item) {
                    checks[item] = "name_uncertain";
                    continue;
                }
                if self.count((x - 21, y + 90, 13, 11), gold) < 110 {
                    checks[item] = "coin_uncertain";
                    continue;
                }
                if self.number((x - 4, y + 86, 31, 19), white, 13) != Some(10) {
                    checks[item] = "price_uncertain";
                    continue;
                }
                if slots[item].replace((x as i32, y as i32)).is_some() {
                    return None;
                }
            }
        }
        Some(Screen::Store { coins, slots })
    }
    fn dialog(&self) -> Option<Screen> {
        if !self.label((600, 172, 80, 27), white, &TITLE)
            || !self.label((744, 505, 49, 28), white, &BUY)
        {
            return None;
        }
        let item = self.icon(456, 350)?;
        let name = self.bounds((578, 229, 200, 29), dark)?;
        if !(15..=22).contains(&name.2)
            || name.0.abs_diff(585) > 3
            || !self.label((582, 230, 24, 26), dark, [&MEAT, &EGG, &MILK][item])
        {
            return None;
        }
        let coins = self.balance()?;
        let quantity = self.number((779, 359, 28, 18), gray, 12)?;
        // Search for the total's coin because a three-digit amount shifts it to the left.
        let right = (829..861).rev().find(|&x| {
            self.count((x, 448, 1, 11), gold) > 6 && self.count((x - 16, 448, 16, 11), gold) > 120
        })?;
        if !(1..=10).contains(&quantity)
            || self.number((right + 3, 443, 892 - right - 3, 21), gold, 15) != Some(quantity * 10)
        {
            return None;
        }
        let plus = self.label((848, 386, 25, 25), white, &PLUS)
            && self.count((847, 385, 27, 27), dark) > 410;
        Some(Screen::Dialog {
            coins,
            item,
            quantity,
            plus,
        })
    }
    fn reward(&self) -> Option<Screen> {
        if !self.label((584, 155, 112, 35), |_, g, _| g > 177, &REWARD)
            || !self.label((589, 646, 103, 26), white, &NEXT)
        {
            return None;
        }
        Some(Screen::Reward(self.icon(638, 342)?))
    }
}
#[cfg(test)]
pub(super) fn detect(frame: &[u8]) -> Option<Screen> {
    inspect(frame, &mut ["icon_uncertain"; 3])
}
pub(super) fn inspect(frame: &[u8], checks: &mut [&'static str; 3]) -> Option<Screen> {
    if frame.len() != 1280 * 720 * 4 {
        return None;
    }
    let im = Image(frame);
    match (im.store(checks), im.dialog(), im.reward()) {
        (Some(s), None, None) | (None, Some(s), None) | (None, None, Some(s)) => Some(s),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_egg_label_requires_the_full_store_glyph() {
        let mut frame = vec![255; 1280 * 720 * 4];
        let rect = (1140, 260, 16, 19);
        // Native 16 × 19 binary name field before glyph resampling.
        let rows = [
            0x3ff8, 0x018c, 0x1980, 0x1980, 0x1f80, 0x31b8, 0x1ff0, 0x1998, 0x1998, 0x1ff8, 0x0198,
            0x3ff8,
        ];
        for (j, bits) in rows.into_iter().enumerate() {
            for i in 0..16 {
                if bits & (1 << (15 - i)) != 0 {
                    let k = ((264 + j) * 1280 + 1140 + i) * 4;
                    frame[k..k + 3].fill(0);
                }
            }
        }
        let image = Image(&frame);
        assert!(!image.label(rect, dark, &EGG));
        assert!(image.store_name(rect, 1));
        assert!(!image.store_name(rect, 0));
        assert!(!image.store_name(rect, 2));
        for j in 267..273 {
            frame[(j * 1280 + 1140) * 4..(j * 1280 + 1156) * 4].fill(255);
        }
        assert!(!Image(&frame).store_name(rect, 1));
    }

    #[test]
    fn read_whole_numbers_and_reject_occluded_digits() {
        let mut frame = vec![0; 1280 * 720 * 4];
        assert_eq!(detect(&frame), None);
        assert_eq!(detect(&frame[..1280]), None);
        for (index, digit) in [1, 2, 3, 4, 5, 6, 7, 8, 9, 0].into_iter().enumerate() {
            for (row, bits) in DIGITS[digit].iter().enumerate() {
                for x in 0..12 {
                    let offset = (row * 1280 + index * 14 + x) * 4;
                    if bits & (1 << (11 - x)) != 0 {
                        frame[offset..offset + 3].fill(255)
                    }
                }
            }
        }
        assert_eq!(
            Image(&frame).number((0, 0, 140, 16), white, 16),
            Some(1234567890)
        );
        for row in 0..16 {
            frame[(row * 1280 + 28) * 4..(row * 1280 + 40) * 4].fill(0);
        }
        assert_eq!(Image(&frame).number((0, 0, 140, 16), white, 16), None);
    }
}

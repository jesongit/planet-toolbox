use super::vision::Screen;
use crate::timing::buy;
use std::time::Duration;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Stage {
    Start,
    Dialog(u32),
    Reward,
    Return,
}
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Action {
    Wait,
    Click(i32, i32),
    Complete,
}

// Allocate equal shares before batching. Distribute remaining affordable units in UI order.
fn budget(selected: [bool; 3], count: u32, coins: u32) -> [u32; 3] {
    let n = selected.iter().filter(|v| **v).count() as u32;
    if n == 0 {
        return [0; 3];
    }
    let units = if count == 0 {
        coins / 10
    } else {
        (coins / 10).min(count.saturating_mul(n))
    };
    let mut rank = 0;
    selected.map(|yes| {
        if yes {
            rank += 1;
            units / n + u32::from(rank <= units % n)
        } else {
            0
        }
    })
}
#[derive(Clone)]
pub(super) struct Session {
    selected: [bool; 3],
    count: u32,
    remaining: [u32; 3],
    coins: u32,
    item: usize,
    batch: u32,
    stage: Stage,
    previous: Option<Screen>,
    pub(super) done: [u32; 3],
}
impl Session {
    pub(super) fn new(selected: [bool; 3], count: u32) -> Self {
        Self {
            selected,
            count,
            remaining: [0; 3],
            coins: 0,
            item: 0,
            batch: 0,
            stage: Stage::Start,
            previous: None,
            done: [0; 3],
        }
    }
    pub(super) fn progress(&self) -> (String, String) {
        let names = ["肉", "蛋", "奶"];
        let item = names[self.item];
        let batch = self.batch;
        let step = match self.stage {
            Stage::Start => {
                let items = names
                    .iter()
                    .zip(self.selected)
                    .filter_map(|(&name, selected)| selected.then_some(name))
                    .collect::<String>();
                let limit = if self.count == 0 {
                    "按余额分配".into()
                } else {
                    format!("每种最多{}件", self.count)
                };
                return ("核对商品和余额".into(), format!("{items} · {limit}"));
            }
            Stage::Dialog(expected) => format!("{item} · 核对数量 {expected}/{batch}"),
            Stage::Reward => format!("{item} × {batch} · 等待到账"),
            Stage::Return => format!("{item} × {batch} · 核对扣款"),
        };
        // remaining still includes this batch until the exact debit is verified.
        let done = self.done.iter().sum::<u32>();
        let total = done + self.remaining.iter().sum::<u32>();
        (step, format!("已核对 {done}/{total} 件"))
    }
    pub(super) fn message(&self) -> &'static str {
        match self.stage {
            Stage::Start => "请打开格连商店的杂货小物页，确保商品及余额可见",
            Stage::Dialog(_) => "等待核对商品、数量、合计与余额",
            Stage::Reward => "已点击购买，等待获得物品，请勿重复购买",
            Stage::Return => "等待返回商店核对扣款",
        }
    }
    pub(super) fn sample_interval(&self) -> Duration {
        match self.stage {
            // Only a plus click advances the expected quantity beyond one.
            Stage::Dialog(2..) => buy::PLUS_INTERVAL,
            _ => buy::SAMPLE_INTERVAL,
        }
    }
    pub(super) fn reset(&mut self) {
        self.previous = None;
    }
    pub(super) fn step(&mut self, screen: Option<Screen>) -> Result<Action, &'static str> {
        use Action::*;
        let last = self.previous;
        self.previous = screen;
        if last != screen {
            return Ok(Wait);
        }
        match (self.stage, screen) {
            (Stage::Start | Stage::Return, Some(Screen::Store { coins, slots })) => {
                if self.stage == Stage::Start {
                    self.remaining = budget(self.selected, self.count, coins);
                    if self.remaining == [0; 3] {
                        return Err("余额不足，无法购买");
                    }
                } else {
                    // Ignore a still-visible old balance, but never buy again until the exact debit appears.
                    if coins == self.coins {
                        return Ok(Wait);
                    }
                    if coins != self.coins - self.batch * 10 {
                        return Err("余额变化与本次购买不符，请核对");
                    }
                    self.done[self.item] += self.batch;
                    self.remaining[self.item] -= self.batch;
                    self.item = (self.item + 1) % 3;
                }
                self.coins = coins;
                if self.remaining == [0; 3] {
                    return Ok(Complete);
                }
                if (0..3).any(|i| self.remaining[i] > 0 && slots[i].is_none()) {
                    return Err("未能确认所选商品或单价，请检查杂货小物页");
                }
                while self.remaining[self.item] == 0 {
                    self.item = (self.item + 1) % 3;
                }
                self.batch = self.remaining[self.item].min(10);
                let (x, y) = slots[self.item].ok_or("无法定位商品")?;
                self.stage = Stage::Dialog(1);
                Ok(Click(x, y))
            }
            (
                Stage::Dialog(expected),
                Some(Screen::Dialog {
                    coins,
                    item,
                    quantity,
                    plus,
                }),
            ) => {
                if item != self.item || coins != self.coins || self.batch * 10 > coins {
                    return Err("商品或余额发生变化，请核对");
                }
                if quantity + 1 == expected {
                    return Ok(Wait);
                }
                if quantity != expected {
                    return Err("购买数量与预期不符，请核对");
                }
                if quantity < self.batch {
                    if !plus {
                        return Ok(Wait);
                    }
                    self.stage = Stage::Dialog(expected + 1);
                    Ok(Click(860, 399))
                } else {
                    self.stage = Stage::Reward;
                    Ok(Click(767, 519))
                }
            }
            (Stage::Reward, Some(Screen::Reward(item))) => {
                if item != self.item {
                    return Err("获得物品与所选商品不符");
                }
                self.stage = Stage::Return;
                Ok(Click(640, 659))
            }
            _ => Ok(Wait),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Action::*;
    const BOTH: [bool; 3] = [true, true, false];
    fn store(coins: u32) -> Screen {
        Screen::Store {
            coins,
            slots: [Some((1, 2)), Some((3, 4)), None],
        }
    }
    fn dialog(coins: u32, item: usize, quantity: u32) -> Screen {
        Screen::Dialog {
            coins,
            item,
            quantity,
            plus: quantity < 10,
        }
    }
    fn two(s: &mut Session, v: Screen) -> Result<Action, &'static str> {
        assert_eq!(s.step(Some(v)), Ok(Wait));
        s.step(Some(v))
    }
    #[test]
    fn missed_frame_clears_purchase_evidence_without_replaying_payment() {
        let mut s = Session::new([true, false, false], 1);
        assert_eq!(two(&mut s, store(100)), Ok(Click(1, 2)));
        let popup = dialog(100, 0, 1);
        assert_eq!(s.step(Some(popup)), Ok(Wait));
        s.reset();
        assert_eq!(two(&mut s, popup), Ok(Click(767, 519)));
        s.reset();
        assert_eq!(two(&mut s, popup), Ok(Wait));
        assert_eq!(two(&mut s, Screen::Reward(0)), Ok(Click(640, 659)));
        assert_eq!(s.step(Some(store(90))), Ok(Wait));
        s.reset();
        assert_eq!(two(&mut s, store(100)), Ok(Wait));
        assert_eq!(two(&mut s, store(90)), Ok(Complete));
        assert_eq!(s.done, [1, 0, 0]);
    }
    #[test]
    fn equal_shares_and_caps() {
        assert_eq!(budget([true; 3], 0, 9445), [315, 315, 314]);
        assert_eq!(budget(BOTH, 3, 999), [3, 3, 0]);
        assert_eq!(budget(BOTH, 3, 49), [2, 2, 0]);
        assert_eq!(budget([false, true, true], 8, 10), [0, 1, 0]);
        assert_eq!(budget([false; 3], 0, 999), [0; 3]);
        assert_eq!(budget([true; 3], 0, 9), [0; 3]);
    }
    #[test]
    fn round_robin_waits_for_each_change_and_exact_debit() {
        let mut s = Session::new(BOTH, 0);
        let mut balance = 435;
        for (item, n) in [(0, 10), (1, 10), (0, 10), (1, 10), (0, 2), (1, 1)] {
            assert_eq!(
                two(&mut s, store(balance)),
                Ok(if item == 0 { Click(1, 2) } else { Click(3, 4) })
            );
            for q in 1..=n {
                let popup = dialog(balance, item, q);
                assert_eq!(
                    two(&mut s, popup),
                    Ok(if q == n {
                        Click(767, 519)
                    } else {
                        Click(860, 399)
                    })
                );
                assert_eq!(s.step(Some(popup)), Ok(Wait));
            }
            assert_eq!(two(&mut s, Screen::Reward(item)), Ok(Click(640, 659)));
            assert_eq!(two(&mut s, store(balance)), Ok(Wait));
            balance -= n * 10;
        }
        assert_eq!(two(&mut s, store(balance)), Ok(Complete));
        assert_eq!(s.done, [22, 21, 0]);
    }
    #[test]
    fn fast_sampling_waits_for_two_consecutive_incremented_frames() {
        let mut s = Session::new([true, false, false], 10);
        assert!(buy::PLUS_INTERVAL < buy::SAMPLE_INTERVAL);
        assert_eq!(s.sample_interval(), buy::SAMPLE_INTERVAL);
        assert_eq!(two(&mut s, store(100)), Ok(Click(1, 2)));
        s.reset();
        assert_eq!(s.sample_interval(), buy::SAMPLE_INTERVAL);
        assert_eq!(two(&mut s, dialog(100, 0, 1)), Ok(Click(860, 399)));
        for quantity in 2..=10 {
            s.reset();
            let old = Some(dialog(100, 0, quantity - 1));
            let new = dialog(100, 0, quantity);
            for frame in [old, old, old, Some(new), old, Some(new), None, Some(new)] {
                assert_eq!(s.sample_interval(), buy::PLUS_INTERVAL);
                assert_eq!(s.step(frame), Ok(Wait));
            }
            // A large capture gap invalidates the first matching frame.
            s.reset();
            let expected = if quantity == 10 {
                Click(767, 519)
            } else {
                Click(860, 399)
            };
            assert_eq!(two(&mut s, new), Ok(expected));
        }
        assert_eq!(s.sample_interval(), buy::SAMPLE_INTERVAL);
        assert_eq!(two(&mut s, Screen::Reward(0)), Ok(Click(640, 659)));
        assert_eq!(s.sample_interval(), buy::SAMPLE_INTERVAL);
        assert_eq!(two(&mut s, store(100)), Ok(Wait));
        assert_eq!(s.done, [0; 3]);
        assert_eq!(two(&mut s, store(0)), Ok(Complete));
        assert_eq!(s.done, [10, 0, 0]);
    }
    #[test]
    fn fast_sampling_rejects_quantity_jumps_and_changed_item_or_balance() {
        let mut s = Session::new([true, false, false], 3);
        assert_eq!(two(&mut s, store(100)), Ok(Click(1, 2)));
        assert_eq!(two(&mut s, dialog(100, 0, 1)), Ok(Click(860, 399)));
        s.reset();
        for v in [dialog(100, 0, 3), dialog(100, 1, 2), dialog(90, 0, 2)] {
            assert!(two(&mut s.clone(), v).is_err());
        }
        let disabled = Screen::Dialog {
            coins: 100,
            item: 0,
            quantity: 2,
            plus: false,
        };
        assert_eq!(two(&mut s, disabled), Ok(Wait));
        assert_eq!(two(&mut s, dialog(100, 0, 2)), Ok(Click(860, 399)));
    }
    #[test]
    fn mismatches_never_authorize_a_purchase() {
        let mut s = Session::new(BOTH, 1);
        assert_eq!(s.step(Some(store(99))), Ok(Wait));
        s.reset();
        assert_eq!(two(&mut s, store(99)), Ok(Click(1, 2)));
        for v in [dialog(99, 1, 1), dialog(89, 0, 1), dialog(99, 0, 2)] {
            assert!(two(&mut s.clone(), v).is_err())
        }
        assert_eq!(two(&mut s, dialog(99, 0, 1)), Ok(Click(767, 519)));
        assert!(two(&mut s.clone(), Screen::Reward(1)).is_err());
        assert_eq!(two(&mut s, Screen::Reward(0)), Ok(Click(640, 659)));
        assert!(two(&mut s, store(79)).is_err());
        assert_eq!(s.done, [0; 3]);
    }
}

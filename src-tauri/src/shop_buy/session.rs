use super::vision::Screen;
use crate::{diagnostics::ShopStep, timing::buy};
use std::time::{Duration, Instant};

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
    ClearHover(i32, i32),
    Click(i32, i32),
    Complete,
}

#[derive(Clone, Copy)]
struct ItemRetry {
    point: (i32, i32),
    due: Instant,
    hover_checked: bool,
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
    dialog_since: Option<Instant>,
    item_retry: Option<ItemRetry>,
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
            dialog_since: None,
            item_retry: None,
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
            Stage::Dialog(1) => format!("{item} · 等待购买弹窗"),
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
            Stage::Dialog(1) => "已点击商品，等待购买弹窗稳定",
            Stage::Dialog(_) => "等待核对商品、数量、合计与余额",
            Stage::Reward => "已点击购买，等待获得物品，请勿重复购买",
            Stage::Return => "等待返回商店核对扣款",
        }
    }
    pub(super) fn timeout(&self) -> &'static str {
        match self.stage {
            Stage::Start => "未能确认杂货小物页的商品和余额，请核对",
            Stage::Dialog(1) if self.retry_slot_missing() => "未能重新确认原商品和单价，已停止补点",
            Stage::Dialog(1) => "未能确认购买弹窗，已停止，请核对商品",
            Stage::Dialog(_) => "未能确认购买数量增加，已停止，请核对数量",
            Stage::Reward => "已点击购买，未能确认到账，请勿重复购买",
            Stage::Return => "未能确认扣款，请核对余额，勿重复购买",
        }
    }
    pub(super) fn step_info(&self) -> ShopStep {
        ShopStep {
            stage: match self.stage {
                Stage::Start => "store",
                Stage::Dialog(1) => "dialog",
                Stage::Dialog(_) => "quantity",
                Stage::Reward => "reward",
                Stage::Return => "debit",
            },
            item: (self.stage != Stage::Start).then_some(self.item),
            batch: self.batch,
            expected: if let Stage::Dialog(n) = self.stage {
                n
            } else {
                0
            },
            done: self.done.iter().sum(),
        }
    }
    pub(super) fn click_target(&self) -> &'static str {
        match self.stage {
            Stage::Start => unreachable!(),
            Stage::Dialog(1) if self.item_retry.is_some() => "item_retry",
            Stage::Dialog(1) => "item",
            Stage::Dialog(_) => "plus",
            Stage::Reward => "pay",
            Stage::Return => "dismiss",
        }
    }
    pub(super) fn opening_dialog(&self) -> bool {
        self.stage == Stage::Dialog(1)
    }
    pub(super) fn retry_slot_missing(&self) -> bool {
        self.item_retry.is_some()
            && matches!(self.previous, Some(Screen::Store { coins, slots })
            if coins == self.coins && slots[self.item].is_none())
    }
    pub(super) fn missing_items(&self) -> impl Iterator<Item = usize> + '_ {
        (0..3).filter(|&i| {
            self.remaining[i] > 0
                && matches!(self.previous, Some(Screen::Store { slots, .. }) if slots[i].is_none())
        })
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
        self.dialog_since = None;
    }
    pub(super) fn click_sent(&mut self, point: (i32, i32), sent: Instant, deadline: &mut Instant) {
        self.reset();
        if self.item_retry.is_none() {
            *deadline = sent + buy::STEP_TIMEOUT;
        }
        self.item_retry = self.opening_dialog().then_some(ItemRetry {
            point,
            due: sent + buy::ITEM_RETRY,
            hover_checked: false,
        });
    }
    pub(super) fn step_at(
        &mut self,
        screen: Option<Screen>,
        captured: Instant,
    ) -> Result<Action, &'static str> {
        use Action::*;
        // A single popup frame ends retries for this batch, even if later frames
        // are missing. Payment still requires stable, matching dialog frames.
        if matches!(screen, Some(Screen::Dialog { .. } | Screen::Reward(_))) {
            self.item_retry = None;
        }
        let last = self.previous;
        self.previous = screen;
        if last != screen {
            self.dialog_since = (self.opening_dialog()
                && matches!(screen, Some(Screen::Dialog { .. })))
            .then_some(captured);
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
                if self.missing_items().next().is_some() {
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
            (Stage::Dialog(1), Some(Screen::Store { coins, slots })) => {
                let Some(retry) = &mut self.item_retry else {
                    return Ok(Wait);
                };
                if coins != self.coins {
                    return Err("补点前商店余额发生变化，请核对");
                }
                let (x, y) = retry.point;
                if slots
                    .iter()
                    .enumerate()
                    .any(|(i, slot)| i != self.item && *slot == Some(retry.point))
                    || slots[self.item].is_some_and(|p| p != retry.point)
                {
                    return Err("补点前商品位置发生变化，请核对");
                }
                if captured < retry.due {
                    return Ok(Wait);
                }
                // Hover or a transition can temporarily hide the icon/price.
                // Never click a cached position without a fresh positive match.
                if slots[self.item].is_none() {
                    if !retry.hover_checked {
                        retry.hover_checked = true;
                        return Ok(ClearHover(x, y));
                    }
                    return Ok(Wait);
                }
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
                if item != self.item {
                    return Err("购买弹窗商品不符，请核对");
                }
                if coins != self.coins || self.batch * 10 > coins {
                    return Err("购买弹窗余额不符，请核对");
                }
                if quantity + 1 == expected {
                    return Ok(Wait);
                }
                if quantity != expected {
                    return Err("购买数量与预期不符，请核对");
                }
                if expected == 1
                    && self
                        .dialog_since
                        .is_none_or(|t| captured.saturating_duration_since(t) < buy::DIALOG_STABLE)
                {
                    return Ok(Wait);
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
    impl Session {
        fn step(&mut self, screen: Option<Screen>) -> Result<Action, &'static str> {
            let now = self.dialog_since.unwrap_or_else(Instant::now) + buy::DIALOG_STABLE;
            self.step_at(screen, now)
        }
    }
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
    fn retry_requires_two_fresh_frames_with_original_slot_and_balance() {
        let mut s = Session::new(BOTH, 1);
        assert_eq!(two(&mut s, store(100)), Ok(Click(1, 2)));
        let start = Instant::now();
        let mut deadline = start;
        s.click_sent((1, 2), start, &mut deadline);
        let at = |ms| start + Duration::from_millis(ms);
        for changed in [
            store(90),
            Screen::Store {
                coins: 100,
                slots: [None, Some((1, 2)), None],
            },
            Screen::Store {
                coins: 100,
                slots: [Some((3, 4)), Some((1, 2)), None],
            },
        ] {
            let mut changed_session = s.clone();
            assert_eq!(changed_session.step_at(Some(changed), at(350)), Ok(Wait));
            assert!(changed_session.step_at(Some(changed), at(450)).is_err());
        }
        let same = Some(store(100));
        assert_eq!(s.step_at(same, at(300)), Ok(Wait));
        assert_eq!(s.step_at(None, at(400)), Ok(Wait));
        assert_eq!(s.step_at(same, at(500)), Ok(Wait));
        s.reset();
        assert_eq!(s.step_at(same, at(600)), Ok(Wait));
        assert_eq!(s.step_at(same, at(700)), Ok(Click(1, 2)));
        s.click_sent((1, 2), at(700), &mut deadline);
        assert_eq!(s.step_at(Some(dialog(100, 0, 1)), at(800)), Ok(Wait));
        s.reset();
        assert_eq!(s.step_at(same, at(1100)), Ok(Wait));
        assert_eq!(s.step_at(same, at(1200)), Ok(Wait));
    }
    #[test]
    fn transient_dialog_disarms_item_retries_and_cannot_authorize_payment() {
        for count in [1, 3] {
            let mut s = Session::new([true, false, false], count);
            assert_eq!(two(&mut s, store(100)), Ok(Click(1, 2)));
            let start = Instant::now();
            let mut deadline = start;
            s.click_sent((1, 2), start, &mut deadline);
            let popup = Some(dialog(100, 0, 1));
            let at = |ms| start + Duration::from_millis(ms);
            for ms in (65..300).step_by(65) {
                assert_eq!(s.step_at(Some(store(100)), at(ms)), Ok(Wait));
            }
            for (ms, frame) in [
                (2000, popup),
                (2065, popup),
                (2130, None),
                (2140, Some(store(100))),
                (2200, Some(store(100))),
                (2330, popup),
            ] {
                assert_eq!(s.step_at(frame, at(ms)), Ok(Wait));
            }
            s.reset();
            assert_eq!(s.step_at(popup, at(2400)), Ok(Wait));
            assert_eq!(s.step_at(popup, at(2549)), Ok(Wait));
            let action = if count == 1 {
                Click(767, 519)
            } else {
                Click(860, 399)
            };
            assert_eq!(s.step_at(popup, at(2550)), Ok(action));
            s.reset();
            for ms in (2600..4000).step_by(65) {
                assert_eq!(s.step_at(popup, at(ms)), Ok(Wait));
            }
            assert_eq!(s.done, [0; 3]);
        }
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

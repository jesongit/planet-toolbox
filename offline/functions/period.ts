/**
 * 周期计算（服务端按 Asia/Shanghai，运行时本身是 UTC）。
 *
 * - 今日菜价：`YYYY-MM-DD-0` = 当天 06:00–12:00，`YYYY-MM-DD-1` = 当天 12:00–20:00，
 *   `YYYY-MM-DD-2` = 当天 20:00–次日 06:00。
 * - 格连商店：`YYYY-MM-DD`，每天 06:00 换日（取「当前时间减 6 小时」的上海日期）。
 *
 * 全部通过 Intl.DateTimeFormat 取上海墙上时间，不硬编码 +08:00，
 * 这样即使将来时区规则变化（理论上）也能正确工作。
 */
import type { PeriodInfo } from "./types.ts";

const TZ = "Asia/Shanghai";

export interface WallClock {
  year: number;
  month: number;
  day: number;
  hour: number;
  minute: number;
  /** 0–999 */
  millisecond: number;
}

const formatter = new Intl.DateTimeFormat("en-US", {
  timeZone: TZ,
  hourCycle: "h23",
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
});

/** 把毫秒时间戳转成上海墙上时间 */
export function shanghaiWall(ms: number): WallClock {
  const parts = formatter.formatToParts(new Date(ms));
  const get = (type: string) => Number(parts.find((p) => p.type === type)?.value ?? 0);
  // hourCycle: "h23" 保证不会出现 "24" 表示午夜的情况
  return {
    year: get("year"),
    month: get("month"),
    day: get("day"),
    hour: get("hour"),
    minute: get("minute"),
    millisecond: ms % 1000 < 0 ? (ms % 1000) + 1000 : ms % 1000,
  };
}

function pad(n: number): string {
  return String(n).padStart(2, "0");
}

function dateKey(w: WallClock): string {
  return `${w.year}-${pad(w.month)}-${pad(w.day)}`;
}

/** 把「视为 UTC」的墙上时间转成毫秒，仅用于中间计算 */
function wallMs(w: Pick<WallClock, "year" | "month" | "day" | "hour" | "minute" | "millisecond">): number {
  return Date.UTC(w.year, w.month - 1, w.day, w.hour, w.minute, 0, w.millisecond);
}

/**
 * 上海墙上时间 → UTC 毫秒。
 * 做法：先当作 UTC 求出猜测值，再用 Intl 读回其上海墙上时间，按差值修正；迭代到收敛。
 * 对固定偏移时区一次即可收敛，对有夏令时的时区也能得到正确结果。
 */
export function shanghaiToUtc(w: Pick<WallClock, "year" | "month" | "day" | "hour" | "minute" | "millisecond">): number {
  const target = wallMs(w);
  let utc = target;
  for (let i = 0; i < 4; i++) {
    const diff = wallMs(shanghaiWall(utc)) - target;
    if (diff === 0) break;
    utc -= diff;
  }
  return utc;
}

/** 今日菜价：06:00 / 12:00 / 20:00 分界 */
export function cropPeriod(now: number = Date.now()): PeriodInfo {
  const w = shanghaiWall(now);
  if (w.hour < 6 || w.hour >= 20) {
    const { period, resetAt } = shopPeriod(now);
    return { period: `${period}-2`, resetAt };
  }

  const afternoon = w.hour >= 12;
  return {
    period: `${dateKey(w)}-${afternoon ? 1 : 0}`,
    resetAt: new Date(shanghaiToUtc({ ...w, hour: afternoon ? 20 : 12, minute: 0, millisecond: 0 })).toISOString(),
  };
}

/** 格连商店：每天 06:00 换日（当前时间减 6 小时的上海日期） */
export function shopPeriod(now: number = Date.now()): PeriodInfo {
  const w = shanghaiWall(now - 6 * 60 * 60 * 1000);
  const date = dateKey(w);
  const next = new Date(Date.UTC(w.year, w.month - 1, w.day + 1));
  return {
    period: date,
    resetAt: new Date(
      shanghaiToUtc({ year: next.getUTCFullYear(), month: next.getUTCMonth() + 1, day: next.getUTCDate(), hour: 6, minute: 0, millisecond: 0 }),
    ).toISOString(),
  };
}

/** 两个周期的统一视图，供 /api/market/state 使用 */
export function marketPeriods(now: number = Date.now()): { now: string; crop: PeriodInfo; shop: PeriodInfo } {
  return { now: new Date(now).toISOString(), crop: cropPeriod(now), shop: shopPeriod(now) };
}

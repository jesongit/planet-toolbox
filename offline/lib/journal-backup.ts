export const JOURNAL_VERSION = 6;
const COOKING_STARS_JOURNAL_VERSION = 5;
export const LEGACY_JOURNAL_VERSION = 3;
export const CREATURE_STARS_JOURNAL_VERSION = 4;
export const CREATURE_STAR_LEVELS = [1, 2, 3] as const;
// 普通星按钮仍只有三颗，4 表示焕彩。
export type CreatureStar = (typeof CREATURE_STAR_LEVELS)[number] | 4;
export const COOKING_STAR_LEVELS = [1, 2, 3, 4] as const;
export type CookingStar = (typeof COOKING_STAR_LEVELS)[number];

export function effectiveCreatureStar(marked: boolean, stored: CreatureStar | 0 | undefined): CreatureStar | 0 {
  return marked ? stored || 1 : 0;
}

export function effectiveCookingStar(marked: boolean, stored: CookingStar | 0 | undefined): CookingStar | 0 {
  return marked ? stored || 1 : 0;
}
export const IMPORT_ORIGIN = "https://xbgd.pid.im";
export const SHORT_ORIGIN = "https://s.pid.im";
export const SHORT_GROUP = "xbgd";
export const BACKUP_ENDPOINT = "/api/journal-backup";
// 旧客户端在默认分组读写随机码，与 UID 空间严格隔离。
export const SHARE_ENDPOINT = "/api/journal-share";
export const CODE_PATTERN = /^[A-Za-z0-9_-]{1,64}$/;
export const MAX_DIRECT_LINK = 4000;
export const MAX_BACKUP_BYTES = 16 * 1024 * 1024;
export const MAX_COMPRESSED_BYTES = MAX_BACKUP_BYTES + 128 * 1024;
export const MAX_TOKEN_LENGTH = Math.ceil(MAX_COMPRESSED_BYTES * 4 / 3) + 1;
export const TOKEN_PATTERN = /^z[\w-]+$/;
export const REF_PATTERN = /^@[a-f0-9]{32}$/;

export function shortLink(uid: string) {
  return `${SHORT_ORIGIN}/${SHORT_GROUP}/${encodeURIComponent(uid)}`;
}

export const labels: Record<string, string> = {
  creatures: "动物", cooking: "菜谱", furniture: "家具", appearance: "外观",
  "crop-variants": "作物变体", flowers: "花株", "achievement-tiers": "成就档位",
  affinity: "亲密度任务", codex: "拾光收藏", gathering: "野外采集",
  "design-cards": "创想卡", actions: "动作", titles: "称号",
  "gift-boxes": "礼包", "planet-decorations": "星球装饰", avatars: "头像",
  "building-blueprints": "建筑图纸", "ground-designs": "路面与印花", items: "其他商品与奖励",
};

export type Journal = {
  collected: Record<string, string[]>;
  craftBag: Record<string, number>;
  creatureStars: Record<string, CreatureStar | 0>;
  cookingStars: Record<string, CookingStar | 0>;
};
export type JournalProfile = { nick: string; starCode: string; uid: string };
export type JournalBackup = Omit<Journal, "craftBag"> & {
  version: number; dataVersion?: string; scope?: string[]; mergeOnly?: string[];
  profile?: JournalProfile; craftBag?: Journal["craftBag"];
};

export function validJournalProfile(value: unknown): value is JournalProfile {
  if (!record(value) || Object.keys(value).length !== 3) return false;
  const { nick, starCode, uid } = value;
  return typeof nick === "string" && [...nick].length <= 16 && !/[\u0000-\u001f\u007f]/.test(nick)
    && typeof starCode === "string" && (!starCode || /^[A-Za-z0-9_-]{1,32}$/.test(starCode))
    && typeof uid === "string" && /^\d{1,20}$/.test(uid);
}

function mergeStars(ids: string[], incomingIds: string[], current: Journal["creatureStars"], incoming: Journal["creatureStars"]) {
  const incomingMarked = new Set(incomingIds);
  const merged: Journal["creatureStars"] = {};
  for (const id of ids) {
    const before = current[id];
    const next = incomingMarked.has(id) ? incoming[id] : undefined;
    if (before !== undefined || next !== undefined) merged[id] = (before ?? 0) > (next ?? 0) ? before : next ?? before;
  }
  return merged;
}

// 老存档的已下线分组不再参与进度、导入或分享。只处理内存副本，不改写原存储。
export function activeCollections(value: unknown): unknown {
  if (!record(value) || !Object.prototype.hasOwnProperty.call(value, "codes")) return value;
  const { codes, ...active } = value;
  return active;
}

// 只对来源声明的分组执行替换。旧备份没有范围时，缺少分组不等于明确清空。
export function applyJournalBackup(current: Omit<Journal, "craftBag">, backup: JournalBackup, mode: "merge" | "replace"): JournalBackup {
  const scope = backup.scope ?? Object.keys(backup.collected);
  const merging = (kind: string) => mode === "merge" || backup.mergeOnly?.includes(kind);
  const collected = { ...current.collected };
  for (const kind of scope) {
    if (!knownKind(kind)) continue;
    const incoming = backup.collected[kind] ?? [];
    if (merging(kind)) collected[kind] = [...new Set([...(collected[kind] ?? []), ...incoming])];
    else if (backup.collected[kind]) collected[kind] = [...incoming];
    else delete collected[kind];
  }
  function stars(kind: "creatures" | "cooking", field: "creatureStars" | "cookingStars") {
    if (!scope.includes(kind)) return { ...current[field] };
    if (!merging(kind)) return { ...backup[field] };
    return mergeStars(collected[kind] ?? [], backup.collected[kind] ?? [], current[field], backup[field]);
  }
  const creatureStars = stars("creatures", "creatureStars");
  const protectedIds = (current.collected.creatures ?? []).filter(id => current.creatureStars[id] === 4);
  if (protectedIds.length) {
    collected.creatures = [...new Set([...(collected.creatures ?? []), ...protectedIds])];
    for (const id of protectedIds) creatureStars[id] = 4;
  }
  return { version: JOURNAL_VERSION, dataVersion: backup.dataVersion, scope: Object.keys(labels), collected,
    creatureStars, cookingStars: stars("cooking", "cookingStars") };
}

export function mergeJournalBackup(current: Omit<Journal, "craftBag">, backup: JournalBackup) {
  return applyJournalBackup(current, backup, "merge");
}

const record = (value: unknown): value is Record<string, unknown> =>
  Boolean(value) && typeof value === "object" && !Array.isArray(value);
const knownKind = (kind: string) => Object.prototype.hasOwnProperty.call(labels, kind);

export function validJournalField<K extends keyof Journal>(field: K, value: unknown): value is Journal[K] {
  if (!record(value)) return false;
  if (field === "craftBag") return Object.entries(value).every(([id, qty]) =>
    /^\d+$/.test(id) && typeof qty === "number" && Number.isSafeInteger(qty) && qty > 0);
  if (field === "creatureStars" || field === "cookingStars") {
    const levels = field === "creatureStars" ? [...CREATURE_STAR_LEVELS, 4] : COOKING_STAR_LEVELS;
    return Object.entries(value).every(([id, level]) =>
      /^[1-9]\d*$/.test(id) && (level === 0 || levels.some(star => star === level)));
  }
  return Object.entries(value).every(([k, ids]) => knownKind(k) && Array.isArray(ids)
    && ids.every(id => typeof id === "string") && new Set(ids).size === ids.length);
}

export class BackupError extends Error {}

export function parseBackup(raw: string): JournalBackup {
  let data: unknown;
  try { data = JSON.parse(raw); }
  catch { throw new BackupError("备份格式有误或内容不完整"); }
  return validateBackup(data);
}

function validateBackup(data: unknown): JournalBackup {
  if (!record(data) || typeof data.version !== "number") throw new BackupError("备份缺少格式版本");
  // 在这里统一迁移旧备份。图鉴数据版本仅标记来源，条目始终按原始 ID 恢复。
  const { version, dataVersion } = data;
  const groups = activeCollections(data.collected);
  // v6 新增的小类可被旧客户端安全跳过，仍严格校验已知分组、版本和可覆盖范围。
  const collected = version === JOURNAL_VERSION && record(groups)
    ? Object.fromEntries(Object.entries(groups).filter(([key]) => knownKind(key))) : groups;
  if (version !== JOURNAL_VERSION && version !== COOKING_STARS_JOURNAL_VERSION && version !== CREATURE_STARS_JOURNAL_VERSION && version !== LEGACY_JOURNAL_VERSION) {
    throw new BackupError(`当前站点暂不支持 v${version} 手账备份`);
  }
  const creatureStars = version === LEGACY_JOURNAL_VERSION ? {} : data.creatureStars;
  const cookingStars = version >= COOKING_STARS_JOURNAL_VERSION ? data.cookingStars : {};
  if (!validJournalField("collected", collected) || !validJournalField("creatureStars", creatureStars)
    || !validJournalField("cookingStars", cookingStars)
    || (dataVersion !== undefined && typeof dataVersion !== "string")) {
    throw new BackupError("备份格式有误或内容不完整");
  }
  const migrated: JournalBackup = { version: JOURNAL_VERSION, dataVersion, collected, creatureStars, cookingStars };
  if (version < JOURNAL_VERSION) {
    if (Object.values(creatureStars).includes(4)) throw new BackupError("旧版备份不支持生物焕彩");
    migrated.scope = Object.keys(collected);
    return migrated;
  }
  const { scope = Object.keys(collected), profile, craftBag } = data;
  if (!Array.isArray(scope) || !scope.every(kind => typeof kind === "string" && /^[a-z][a-z0-9-]*$/.test(kind))
    || new Set(scope).size !== scope.length || Object.keys(collected).some(kind => !scope.includes(kind))
    || (Object.keys(creatureStars).length && !scope.includes("creatures"))
    || (Object.keys(cookingStars).length && !scope.includes("cooking"))) throw new BackupError("备份图鉴范围有误");
  migrated.scope = scope.filter(knownKind);
  if (data.mergeOnly !== undefined) {
    if (!Array.isArray(data.mergeOnly) || new Set(data.mergeOnly).size !== data.mergeOnly.length
      || !data.mergeOnly.every(key => scope.includes(key))) throw new BackupError("仅合并分组有误");
    migrated.mergeOnly = data.mergeOnly.filter(knownKind);
  }
  if (profile !== undefined) {
    if (!validJournalProfile(profile)) throw new BackupError("请核对 UID（1–20 位数字），昵称和星空码可以留空");
    migrated.profile = profile;
  }
  if (craftBag !== undefined) {
    if (!validJournalField("craftBag", craftBag)) throw new BackupError("制作清单格式有误");
    migrated.craftBag = craftBag;
  }
  return migrated;
}

const IMPORT_PREFIX = `${IMPORT_ORIGIN}?import=`;
const DIRECT_TOKEN_LENGTH = MAX_DIRECT_LINK - IMPORT_PREFIX.length;

export function importLink(value: string, fragment = false) {
  // 片段留在浏览器，超长备份也能直接分享，且 HTTP 请求地址仍然很短。
  if (fragment || value.length > DIRECT_TOKEN_LENGTH) return `${IMPORT_PREFIX}z#${value.slice(1)}`;
  return IMPORT_PREFIX + value;
}

export function importValue(url: Pick<URL, "origin" | "pathname" | "username" | "password" | "hash">
  & { searchParams: Pick<URLSearchParams, "get"> }) {
  if (url.origin !== IMPORT_ORIGIN || url.pathname !== "/" || url.username || url.password) return null;
  const value = url.searchParams.get("import");
  return value === "z" && url.hash ? value + url.hash.slice(1) : value;
}

const DIGITS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

function packIds(ids: string[]) {
  const numeric: number[] = [];
  const other: string[] = [];
  for (const id of ids) {
    const number = Number(id);
    if (Number.isSafeInteger(number) && number >= 0 && String(number) === id) numeric.push(number);
    else other.push(id);
  }
  numeric.sort((a, b) => a - b);
  let packed = "";
  let previous = 0;
  for (const id of numeric) {
    let delta = id - previous;
    previous = id;
    // 每个字符存五位差值，高一位表示后面还有字符。
    while (delta >= 32) {
      packed += DIGITS[32 + delta % 32];
      delta = Math.floor(delta / 32);
    }
    packed += DIGITS[delta];
  }
  return other.length ? [packed, ...other] : packed;
}

function unpackIds(packed: string, invalid: () => BackupError) {
  const ids: string[] = [];
  let id = 0;
  let delta = 0;
  let place = 1;
  for (const char of packed) {
    const digit = DIGITS.indexOf(char);
    if (digit < 0) throw invalid();
    delta += (digit % 32) * place;
    if (digit >= 32) {
      place *= 32;
      if (!Number.isSafeInteger(place)) throw invalid();
      continue;
    }
    id += delta;
    if (!Number.isSafeInteger(id)) throw invalid();
    ids.push(String(id));
    delta = 0;
    place = 1;
  }
  if (place !== 1) throw invalid();
  return ids;
}

export function compactBackup(backup: JournalBackup) {
  const groups = Object.entries(backup.collected).map(([kind, ids]) => [kind, packIds(ids)]);
  const base = [backup.version, backup.dataVersion ?? null, groups, backup.creatureStars, backup.cookingStars];
  if (backup.version === COOKING_STARS_JOURNAL_VERSION) return base;
  const { scope, profile, craftBag, mergeOnly } = validateBackup(backup);
  return [...base, scope, profile ?? null, craftBag ?? null, mergeOnly ?? null];
}

export function expandBackup(data: unknown): JournalBackup {
  const invalid = () => new BackupError("压缩备份格式有误或内容不完整");
  if (!Array.isArray(data) || data.length !== (data[0] === JOURNAL_VERSION ? 9 : data[0] === CREATURE_STARS_JOURNAL_VERSION ? 6 : 5)) throw invalid();
  const [version, dataVersion, groups] = data;
  if (!Array.isArray(groups)) throw invalid();
  // v3/v4 的心愿单和材料清单不再导入，v4 的生物星级在第 6 项。
  const [creatureStars, cookingStars] = version >= COOKING_STARS_JOURNAL_VERSION ? data.slice(3) : [data[5]];
  const collected = Object.fromEntries(groups.map(group => {
    if (!Array.isArray(group) || group.length !== 2 || typeof group[0] !== "string") throw invalid();
    const [packed, ...other] = Array.isArray(group[1]) ? group[1] : [group[1]];
    if (typeof packed !== "string") throw invalid();
    return [group[0], unpackIds(packed, invalid).concat(other)];
  }));
  if (Object.keys(collected).length !== groups.length) throw invalid();
  return validateBackup({ version, dataVersion: dataVersion === null ? undefined : dataVersion, collected, creatureStars, cookingStars,
    ...(version === JOURNAL_VERSION ? { scope: data[5], profile: data[6] ?? undefined, craftBag: data[7] ?? undefined, mergeOnly: data[8] ?? undefined } : {}) });
}

export async function readBackupBytes(stream: ReadableStream<Uint8Array>, limit: number) {
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > limit) {
        await reader.cancel();
        throw new BackupError("备份太大，超出导入链接的容量");
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return bytes;
}

function base64url(bytes: Uint8Array) {
  let binary = "";
  for (let offset = 0; offset < bytes.length; offset += 8192) {
    binary += String.fromCharCode(...bytes.subarray(offset, offset + 8192));
  }
  return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
}

export async function encodeBackup(backup: JournalBackup) {
  const bytes = new TextEncoder().encode(JSON.stringify(compactBackup(backup)));
  if (bytes.length > MAX_BACKUP_BYTES) throw new BackupError("备份太大，超出导入链接的容量");
  if (typeof CompressionStream !== "function") {
    throw new BackupError("此浏览器无法压缩备份，请使用新版浏览器");
  }
  const stream = new Blob([bytes]).stream().pipeThrough(new CompressionStream("deflate"));
  return "z" + base64url(await readBackupBytes(stream, MAX_COMPRESSED_BYTES));
}

export async function decodeBackup(token: string) {
  if (token.length > MAX_TOKEN_LENGTH || !TOKEN_PATTERN.test(token)) throw new BackupError("导入链接无效或已被截断");
  if (typeof DecompressionStream !== "function") {
    throw new BackupError("此浏览器无法解压导入链接，请使用新版浏览器");
  }
  let data: unknown;
  try {
    const binary = atob(token.slice(1).replaceAll("-", "+").replaceAll("_", "/"));
    const bytes = Uint8Array.from(binary, char => char.charCodeAt(0));
    const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("deflate"));
    data = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(await readBackupBytes(stream, MAX_BACKUP_BYTES)));
  } catch (error) {
    if (error instanceof BackupError) throw error;
    throw new BackupError("导入链接无效或已被截断");
  }
  return expandBackup(data);
}

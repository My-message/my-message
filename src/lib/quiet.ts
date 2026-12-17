// Do not disturb and muted contacts, as the UI shows them. The core keeps
// them and decides about notifications; these only describe them.

/** `null` (off), a time in ms, or `"forever"`. */
export type QuietValue = number | "forever" | null;

export interface DndState {
  until: number | null;
  forever: boolean;
}

/** Whether a value still keeps things quiet at `now`. */
export function isQuiet(v: QuietValue | undefined, now: number) {
  return v === "forever" || (typeof v === "number" && v > now);
}

export function dndValue(s: DndState | null): QuietValue {
  return s?.forever ? "forever" : (s?.until ?? null);
}

/** 08:00 tomorrow, by this computer's clock. */
export function tomorrowAt8(now = Date.now()) {
  const d = new Date(now);
  d.setDate(d.getDate() + 1);
  d.setHours(8, 0, 0, 0);
  return d.getTime();
}

const hm = (d: Date) => `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;

/** "ถึง 15:30", "ถึงพรุ่งนี้ 08:00", "ถึง 20/12 08:00", or `forever`. */
export function untilText(v: QuietValue, forever: string, now = Date.now()) {
  if (v === "forever") return forever;
  if (typeof v !== "number") return "";
  const d = new Date(v);
  const day = new Date(now);
  if (d.toDateString() === day.toDateString()) return `ถึง ${hm(d)}`;
  day.setDate(day.getDate() + 1);
  if (d.toDateString() === day.toDateString()) return `ถึงพรุ่งนี้ ${hm(d)}`;
  return `ถึง ${d.getDate()}/${d.getMonth() + 1} ${hm(d)}`;
}

export const HOUR = 60 * 60 * 1000;

import type { Contact, Keyprint, Transfer, TrustState } from "./api";

/** Keyprint tones the user can pick for their own pattern (onboarding). */
export const TONES = [
  { a: "#3DD6B5", b: "#1F6E5E", label: "เขียวอมฟ้า" },
  { a: "#7FB8FF", b: "#2E557F", label: "ฟ้า" },
  { a: "#B9A3FF", b: "#54468A", label: "ม่วง" },
  { a: "#FFB27A", b: "#8A5530", label: "ส้ม" },
  { a: "#F7D774", b: "#7F6A2A", label: "เหลือง" },
];

/** Colours of a key's pattern: the key's own hue, or my chosen tone. */
export function kpColors(kp: Keyprint, tone?: number) {
  if (tone !== undefined) return { on: TONES[tone].a, off: "#141922" };
  return { on: `hsl(${kp.hue} 70% 66%)`, off: "#141922" };
}

/** Background for initials: light, from the key's hue (dark text on it). */
export function personColor(kp: Keyprint) {
  return `hsl(${kp.hue} 70% 76%)`;
}

/** Up to two leading letters, skipping Thai vowels/tone marks that cannot start a syllable. */
export function initials(name: string) {
  const words = name.trim().split(/\s+/).filter(Boolean);
  const lead = (w: string) =>
    [...w].filter((ch) => !/[ะ-ฺเ-๎]/.test(ch)).slice(0, 2).join("");
  if (words.length >= 2) return (lead(words[0])[0] ?? "") + (lead(words[1])[0] ?? "");
  return lead(words[0] ?? "?") || "?";
}

export const STATE: Record<TrustState, { short: string; long: string; color: string }> = {
  verified: { short: "ยืนยันแล้ว", long: "E2E · ยืนยันตัวตนแล้ว", color: "#3DD6B5" },
  unverified: { short: "ยังไม่ยืนยัน", long: "E2E · ยังไม่ยืนยันตัวตน", color: "#9AA4B2" },
  new: { short: "ยังไม่ยืนยัน", long: "ยังไม่เคยคุย · ยังไม่ยืนยัน", color: "#9AA4B2" },
  key_changed: { short: "กุญแจเปลี่ยน", long: "กุญแจเปลี่ยน · หยุดส่งชั่วคราว", color: "#FF6B5B" },
};

export const PRESENCE = { online: "ออนไลน์", away: "ไม่อยู่", offline: "ออฟไลน์" } as const;

export function size(n: number) {
  if (n < 1000) return `${n} B`;
  const u = ["KB", "MB", "GB", "TB"];
  let i = -1;
  do {
    n /= 1000;
    i++;
  } while (n >= 1000 && i < u.length - 1);
  return `${n.toFixed(n < 10 ? 1 : 0)} ${u[i]}`;
}

export function time(ms: number) {
  const d = new Date(ms);
  const today = new Date();
  const hm = d.toLocaleTimeString("th-TH", { hour: "2-digit", minute: "2-digit" });
  if (d.toDateString() === today.toDateString()) return hm;
  const y = new Date(today);
  y.setDate(today.getDate() - 1);
  if (d.toDateString() === y.toDateString()) return `เมื่อวาน ${hm}`;
  return `${d.toLocaleDateString("th-TH", { day: "numeric", month: "short" })} ${hm}`;
}

/** Fuzzy-ish match for the palette: every typed character in order. */
export function matches(c: Contact, q: string) {
  const hay = `${c.name} ${c.department}`.toLowerCase();
  const needle = q.trim().toLowerCase();
  if (!needle) return true;
  if (hay.includes(needle)) return true;
  let i = 0;
  for (const ch of hay) if (ch === needle[i]) i++;
  return i === needle.length;
}

/** Spread contacts evenly around the radar; away people sit further out. */
export function radarSpot(c: Contact, index: number, count: number) {
  const jitter = ((c.keyprint.hue % 20) - 10) * (Math.PI / 180);
  const angle = (index / Math.max(1, count)) * 2 * Math.PI - Math.PI / 2 + jitter;
  const r = c.presence === "away" ? 0.4 : index % 2 ? 0.33 : 0.25;
  return { x: 50 + Math.cos(angle) * r * 100, y: 50 + Math.sin(angle) * r * 100 };
}

const REASON: Record<string, string> = {
  declined: "ถูกปฏิเสธ",
  busy: "อีกฝ่ายมีคำขอค้างเยอะ",
  bad_name: "ชื่อไฟล์ไม่ถูกต้อง",
  hash: "ไฟล์ไม่ตรงกับต้นทาง",
  disk: "อ่านหรือเขียนไฟล์ไม่ได้",
  protocol: "ข้อมูลผิดรูปแบบ",
  timeout: "การเชื่อมต่อไม่กลับมาใน 10 นาที",
};

/** One line of status for a transfer, shared by the transfer center and the chat. */
export function transferLine(t: Transfer) {
  const pct = t.total ? Math.floor((t.done / t.total) * 100) : 100;
  const dir = t.outgoing ? "ส่ง" : "รับ";
  switch (t.status) {
    case "queued":
      return { text: "รอส่ง · จะส่งเมื่ออีกฝ่ายออนไลน์", color: "#F5B84A", pct: 0 };
    case "source_gone":
      return { text: "ส่งไม่ได้ · ไฟล์ต้นทางหายหรือถูกแก้ไข", color: "#FF8A7D", pct: 0 };
    case "expired":
      return { text: "ส่งไม่สำเร็จ · รอเกิน 7 วัน", color: "#FF8A7D", pct: 0 };
    case "offered":
      return { text: t.outgoing ? "รออีกฝ่ายกดรับ" : "รอคุณกดรับ", color: "#F5B84A", pct };
    case "active":
      return { text: `กำลัง${dir} ${pct}%`, color: t.outgoing ? "#3DD6B5" : "#7FB8FF", pct };
    case "paused":
      return { text: "หยุดชั่วคราว", color: "#9AA4B2", pct };
    case "done":
      return { text: "เสร็จแล้ว · hash ตรง", color: "#8FE3A1", pct: 100 };
    case "rejected":
      return { text: REASON[t.reason ?? ""] ?? "ถูกปฏิเสธ", color: "#FF8A7D", pct };
    case "failed":
      return { text: `ล้มเหลว${t.reason ? ` · ${REASON[t.reason] ?? ""}` : ""}`, color: "#FF8A7D", pct };
    case "interrupted":
      return { text: "หยุดไปตอนปิดแอป · ส่งใหม่ได้", color: "#9AA4B2", pct };
    default:
      return { text: "ยกเลิกแล้ว", color: "#9AA4B2", pct };
  }
}

/**
 * Lower-case ASCII letters only, as the database search does: Thai has no
 * case, and lowering other scripts here would find text the search cannot.
 * Keeps every index, so positions found in the result hold in `s`.
 */
export function foldAscii(s: string) {
  return s.replace(/[A-Z]/g, (c) => c.toLowerCase());
}

/** The query as the search uses it, or null when it is too short or long. */
export function searchQuery(q: string) {
  const t = q.trim();
  const n = [...t].length;
  return n >= 2 && n <= 200 ? t : null;
}

/** `text` cut into plain and matching parts, for drawing with <mark>. */
export function markParts(text: string, needle: string) {
  const parts: { text: string; hit: boolean }[] = [];
  if (!needle) return [{ text, hit: false }];
  const hay = foldAscii(text);
  const n = foldAscii(needle);
  let at = 0;
  for (let i = hay.indexOf(n); i >= 0; i = hay.indexOf(n, i + n.length)) {
    if (i > at) parts.push({ text: text.slice(at, i), hit: false });
    parts.push({ text: text.slice(i, i + n.length), hit: true });
    at = i + n.length;
  }
  if (at < text.length) parts.push({ text: text.slice(at), hit: false });
  return parts;
}

/** One person's result from sending to several people. */
export type Outcome = { contact: number; ok: boolean; error?: string; waiting?: boolean; message?: import("./api").Message };

/**
 * What happened after sending to `total` people, in one line, and who it
 * could not reach (with why). Results may hold more than one per person
 * (text and files); a person fails if any part failed.
 */
export function summarize(results: Outcome[], total: number) {
  const failed = new Map<number, string>();
  const waiting = new Set<number>();
  for (const r of results) {
    if (!r.ok) failed.set(r.contact, r.error ?? "ส่งไม่สำเร็จ");
    else if (r.waiting) waiting.add(r.contact);
  }
  const w = [...waiting].filter((id) => !failed.has(id)).length;
  const text =
    `ส่งถึง ${total - failed.size} คน` + (w ? ` · ${w} คนรอส่งเมื่อกลับมาออนไลน์` : "") + (failed.size ? ` · ส่งไม่ได้ ${failed.size} คน` : "");
  return { text, failed };
}

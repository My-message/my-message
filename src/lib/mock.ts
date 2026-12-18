// In-browser stand-in for the Rust shell, used only outside Tauri (design
// review, keyboard and contrast checks). Never shipped behaviour.

import { foldAscii, searchQuery } from "./util";

type Listener = (p: any) => void;
const listeners = new Map<string, Set<Listener>>();

function emit(event: string, payload: unknown) {
  listeners.get(event)?.forEach((f) => f(payload));
}

function kp(seed: string) {
  let x = 0;
  for (const ch of seed) x = (x * 31 + ch.charCodeAt(0)) >>> 0;
  const cells: boolean[] = [];
  for (let r = 0; r < 7; r++)
    for (let c = 0; c < 7; c++) {
      const k = c < 4 ? c : 6 - c;
      cells.push(((x >>> ((r * 4 + k) % 31)) & 1) === 1);
    }
  return { cells, hue: x % 360 };
}

const now = Date.now();
const min = 60_000;
let onboarded = new URLSearchParams(location.search).get("mock") !== "fresh";
const me = {
  name: onboarded ? "สมชาย" : "",
  department: "บัญชี",
  fingerprint: "4F2A 91C3 7D10 E8B4 0C6F A2D7 5B19 3E80",
  keyprint: kp("me"),
  tone: 0,
  avatar: null as string | null,
  port: 47800,
};

const people = [
  ["สมหญิง ใจดี", "บัญชี", "verified", "online", "4F2A 91C3 7D10 E8B4 0C6F A2D7 5B19 3E81"],
  ["วิทยา", "IT", "unverified", "online", "B7E1 04AF C2D9 5E10 8A3F 66B2 D041 9C7E"],
  ["ปิยะ", "การตลาด", "key_changed", "online", "9C0D E31B 5A77 20F4 1111 2222 3333 4444"],
  ["นภา", "HR", "verified", "away", "21F0 6B4E D8C2 0000 1111 2222 3333 4444"],
  ["ธนา", "ฝ่ายขาย", "new", "online", "6E93 A0C4 1B58 0000 1111 2222 3333 4444"],
  ["กมล", "คลังสินค้า", "unverified", "offline", "7A11 0B2C 3D4E 5F60 7182 93A4 B5C6 D7E8"],
] as const;

const contacts: any[] = people.map(([name, department, state, presence, fp], i) => ({
  id: i + 1,
  name,
  department,
  state,
  presence,
  fingerprint: fp,
  keyprint: kp(fp),
  avatar: null as string | null,
  collision: null as number | null,
  pending_fingerprint: state === "key_changed" ? "3A6C 0B91 F2E8 7D05 0000 1111 2222 3333" : null,
  old_fingerprint: state === "key_changed" ? fp : null,
  host: presence === "offline" ? null : `192.168.1.${20 + i}`,
  unread: i === 0 ? 2 : 0,
  // ปิยะ was muted earlier, until turned back on.
  muted_until: i === 2 ? "forever" : null,
  pending: 0,
  last_at: now - i * 7 * min,
  composer: state === "key_changed" ? "key_changed" : presence === "offline" ? "offline" : "enabled",
}));

let seq = 1;
const EDIT_WINDOW = 15 * 60_000;
const msg = (contact: number, outgoing: boolean, body: string, ago: number, status = "read") => ({
  id: String(seq++).padStart(26, "0"),
  contact,
  outgoing,
  body,
  created_at: now - ago * min,
  status,
  // Ours: edit and unsend show for 15 minutes.
  editable_until: outgoing ? now - ago * min + EDIT_WINDOW : null,
});
const chats: Record<number, any[]> = {
  1: [
    msg(1, false, "ส่งไฟล์รายงานเดือนนี้ให้หน่อยค่ะ", 12),
    msg(1, true, "ได้เลยครับ กำลังส่ง", 11),
    msg(1, false, "ขอบคุณค่ะ", 3, "delivered"),
    msg(1, false, "ได้รับแล้วนะคะ", 2, "delivered"),
  ],
  2: [msg(2, false, "สวัสดีครับ ลองแอปใหม่อยู่", 40), msg(2, true, "เห็นแล้วครับ ขึ้นในเรดาร์เลย", 39)],
  3: [msg(3, false, "ไฟล์แบนเนอร์อยู่ในโฟลเดอร์กลางนะ", 1500)],
  4: [msg(4, false, "ประชุมบ่ายสองย้ายไปห้อง 3 นะคะ", 300)],
  5: [msg(5, false, "เครื่องผมยังใช้แอปรุ่นเก่าอยู่ครับ", 90), msg(5, true, "ส่งเอกสารให้แล้วครับ", 2)],
  6: [
    msg(6, true, "ของที่ฝากไว้เมื่อวานส่งรึยังครับ", 60 * 24 * 8, "failed"),
    msg(6, true, "พรุ่งนี้เช้าเข้าออฟฟิศไหมครับ", 20, "queued"),
  ],
};
contacts[5].pending = 1;
// สมหญิง liked our answer. ธนา's app is from before reactions.
(chats[1][1] as any).reactions = { mine: null, theirs: "👍" };
const OLD_APP = new Set([5]);
const REACTIONS = ["👍", "❤️", "😂", "😮", "😢", "🙏"];

// Older history with สมหญิง, so search has something to jump back to. Three
// of these mention ลิงก์; the oldest has an order number.
const older = [
  "รับทราบครับ",
  "พรุ่งนี้เข้าออฟฟิศกี่โมงคะ",
  "ประมาณเก้าโมงครับ",
  "ฝากเช็กตัวเลขในตารางหน่อยค่ะ",
  "ได้ครับ เดี๋ยวดูให้",
];
chats[1].unshift(
  ...Array.from({ length: 40 }, (_, i) => {
    const body =
      i === 0
        ? "ใบสั่งซื้อ PO-2027-0412 อนุมัติแล้วนะคะ"
        : i === 10
        ? "ลิงก์แบบฟอร์มลา https://forms.test/leave"
        : i === 20
          ? "ลิงก์ห้องประชุมพรุ่งนี้ https://meet.test/abc"
          : i === 30
            ? "ส่งลิงก์ใหม่ให้แล้วนะคะ"
            : older[i % older.length];
    return msg(1, i % 2 === 1, body, 60 * 24 * 30 - i * 600);
  }),
);

// Replies with วิทยา: one quoting our message, one whose original is gone
// from this device, and one whose sender put other words in the quote.
{
  const ours = chats[2][1];
  const reply = (body: string, ago: number, r: { id: string; mine: boolean; text: string }) => ({
    ...msg(2, false, body, ago),
    reply: r,
  });
  chats[2].push(
    reply("ตั้งชื่อเครื่องตรงไหนครับ", 38, { id: ours.id, mine: true, text: ours.body }),
    reply("อันนี้ยังใช้ได้อยู่ไหมครับ", 37, {
      id: "9".repeat(26),
      mine: true,
      text: "เอกสารประกอบการประชุมไตรมาสก่อน",
    }),
    reply("เข้าใจแล้วครับ", 36, { id: ours.id, mine: true, text: "คำที่ไม่เคยพิมพ์" }),
  );
}

// Away: ours, and นภา's (already away, so she answers once by herself).
const AWAY_DEFAULT = "ตอนนี้ไม่อยู่ที่เครื่อง จะตอบกลับเมื่อกลับมาครับ/ค่ะ";
const awayState = { away: false, reply_on: true, message: AWAY_DEFAULT, default_message: AWAY_DEFAULT, max: 500 };
let napaAnswered = false;
// One auto-reply we sent while away earlier, to show the label on our side.
chats[2].push({ ...msg(2, true, AWAY_DEFAULT, 30), auto: true, editable_until: null });
// วิทยา edited one message and took back another.
chats[2].push(
  // Pinned earlier on this device.
  { ...msg(2, false, "ไฟล์อยู่ในไดรฟ์กลาง โฟลเดอร์ IT", 29), edited: true, pinned_at: now - 20 * min },
  { ...msg(2, false, "", 28), unsent: true },
);

const pendingOf = (contact: number) =>
  (chats[contact] ?? []).filter((m) => m.status === "queued").length +
  transfers.filter((t) => t.outbox && t.contact === contact && t.status === "queued").length;
const recount = (contact: number) => {
  const c = contacts.find((c) => c.id === contact);
  if (c) c.pending = pendingOf(contact);
  emit("core", { kind: "contacts" });
};

const transfers: any[] = [
  { id: "a".repeat(32), contact: 5, outgoing: false, name: "budget-2027.xlsx", files: 1, total: 4_200_000, done: 0, status: "offered", reason: null },
  { id: "b".repeat(32), contact: 1, outgoing: true, name: "slides-q4.pptx", files: 1, total: 61_000_000, done: 38_400_000, status: "active", reason: null, rate: 86_000_000 },
  { id: "c".repeat(32), contact: 4, outgoing: false, name: "ภาพงานเลี้ยง", files: 214, total: 3_800_000_000, done: 1_200_000_000, status: "active", reason: null, rate: 112_000_000 },
  { id: "d".repeat(32), contact: 2, outgoing: true, name: "contract-v3.pdf", files: 1, total: 2_400_000, done: 900_000, status: "paused", reason: null },
  { id: "e".repeat(32), contact: 1, outgoing: true, name: "report-nov.pdf", files: 1, total: 2_100_000, done: 2_100_000, status: "done", reason: null },
  { id: "f".repeat(32), contact: 1, outgoing: false, name: "ภาพหน้าจอ 2026-12-15 09.12.40.png", files: 1, total: 240_000, done: 240_000, status: "done", reason: null },
  { id: "9".repeat(32), contact: 1, outgoing: false, name: "ภาพที่ถูกย้ายไปแล้ว.png", files: 1, total: 120_000, done: 120_000, status: "done", reason: null },
];
// When each transfer started; the rest default to an hour ago.
const started: Record<string, number> = {};
// Pasted images, so their thumbnails show what was pasted.
const pastedData: Record<string, string> = {};
const demoThumb =
  "data:image/svg+xml;base64," +
  btoa('<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="320" height="180" fill="#1d2a3a"/><rect x="20" y="20" width="180" height="16" fill="#3dd6b5"/><rect x="20" y="50" width="280" height="10" fill="#5b6b80"/><rect x="20" y="70" width="240" height="10" fill="#5b6b80"/></svg>');
const isImage = (t: any) => t.status === "done" && t.files === 1 && /\.(png|jpe?g|webp)$/i.test(t.name);

const settings = {
  auto_accept_verified: false,
  avatars_verified_only: false,
  hidden: false,
  notifications: true,
  lock_idle: false,
  share_typing: true,
  has_pin: false,
  retention_days: null as number | null,
  download_dir: "C:\\Users\\me\\Downloads",
  interface: null as string | null,
  interfaces: [
    { name: "Wi-Fi", addrs: ["192.168.1.24"] },
    { name: "Ethernet", addrs: ["10.20.0.15"] },
  ],
  targets: ["10.20.3.0/24"],
  capture_protection: true,
};

let locked = false;
let pin: string | null = null;
let autostart = false;

const handlers: Record<string, (a: any) => any> = {
  // In the browser the "path" is already an object URL from <input type=file>.
  preview_photo: (a) => a.path,
  core_info: () => ({ version: "0.1.0", protocol: 1 }),
  boot_state: () => ({ onboarded, locked, me: locked ? null : me, version: "0.1.0 (mock)" }),
  save_profile: (a) => {
    if (!a.name?.trim()) throw "ต้องใส่ชื่อ";
    Object.assign(me, { name: a.name.trim(), department: a.department, tone: a.tone });
    if (a.photo_path) me.avatar = a.photo_path;
    if (a.remove_photo) me.avatar = null;
    onboarded = true;
    return me;
  },
  // Ended mutes read as off, as the core reports them.
  contacts: () => contacts.map((c) => ({ ...c, muted_until: quiet(c.muted_until) })),
  dnd_state: () => dndJson(),
  set_dnd: (a) => {
    dnd = quietRequest(a.until, a.forever);
    emit("dnd", dndJson());
    return dndJson();
  },
  set_mute: (a) => {
    const c = contacts.find((c) => c.id === a.contact);
    if (!c) throw "ไม่พบคนนี้ในรายชื่อ";
    c.muted_until = quietRequest(a.until, a.forever);
    emit("presence", null);
    return quiet(c.muted_until);
  },
  conversation: (a) => chats[a.contact] ?? [],
  // The same matching as the real search; the whole message is the snippet.
  search_messages: (a) => {
    const q = searchQuery(a.query ?? "");
    if (!q) return [];
    const n = foldAscii(q);
    return Object.values(chats)
      .flat()
      .filter((m) => !m.secret && (a.contact == null || m.contact === a.contact))
      .map((m) => ({ m, at: foldAscii(m.body).indexOf(n) }))
      .filter((x) => x.at >= 0)
      .sort((x, y) => y.m.created_at - x.m.created_at || (y.m.id > x.m.id ? 1 : -1))
      .slice(0, a.contact == null ? 50 : 1000)
      .map(({ m, at }) => ({
        id: m.id,
        contact: m.contact,
        outgoing: m.outgoing,
        created_at: m.created_at,
        snippet: m.body,
        match_start: at,
        match_len: q.length,
      }));
  },
  send_text: (a) => {
    const c = contacts.find((c) => c.id === a.contact)!;
    let reply = null;
    if (a.replyTo) {
      const o = (chats[a.contact] ?? []).find((m) => m.id === a.replyTo && !m.secret);
      if (!o) throw "ไม่พบข้อความที่จะตอบ";
      const chars = [...o.body];
      reply = { id: o.id, mine: o.outgoing, text: chars.length > 200 ? chars.slice(0, 200).join("") + "…" : o.body };
    }
    const m = { ...msg(a.contact, true, a.body, 0, "queued"), reply };
    (chats[a.contact] ??= []).push(m);
    if (c.composer === "offline") {
      setTimeout(() => recount(a.contact), 0);
      return m;
    }
    const step = (status: string, ms: number) =>
      setTimeout(() => {
        m.status = status;
        emit("core", { kind: "status", contact: a.contact, id: m.id, status });
      }, ms);
    step("sent", 50);
    step("delivered", 400);
    // วิทยา starts typing an answer, then thinks better of it.
    if (a.contact === 2) {
      setTimeout(() => emit("core", { kind: "typing", contact: 2, typing: true }), 700);
      setTimeout(() => emit("core", { kind: "typing", contact: 2, typing: false }), 4000);
    }
    // นภา is away: her app answers the first message by itself.
    if (c.presence === "away" && !napaAnswered) {
      napaAnswered = true;
      setTimeout(() => {
        const r = { ...msg(a.contact, false, "ลาพักร้อนถึงวันศุกร์ค่ะ เรื่องด่วนติดต่อคุณธนาได้เลย", 0, "delivered"), auto: true };
        chats[a.contact].push(r);
        emit("core", { kind: "message", message: r });
      }, 600);
    }
    return m;
  },
  // What the core would send; tests read `mock.typingSent`.
  typing: (a) => {
    if (settings.share_typing) typingSent.push({ contact: a.contact, typing: a.typing });
  },
  react: (a) => {
    if (a.emoji != null && !REACTIONS.includes(a.emoji)) throw "ใช้ได้เฉพาะอีโมจิที่มีให้เลือก";
    const m = Object.values(chats)
      .flat()
      .find((m) => m.id === a.id && !m.secret);
    if (!m) throw "ไม่พบข้อความ";
    if (OLD_APP.has(m.contact)) throw "แอปของอีกฝ่ายยังไม่รองรับปฏิกิริยา";
    m.reactions = { mine: a.emoji ?? null, theirs: m.reactions?.theirs ?? null };
    setTimeout(() => emit("core", { kind: "reaction", contact: m.contact, id: m.id, mine: true, emoji: a.emoji ?? null }), 0);
    return null;
  },
  send_text_many: (a) =>
    (a.contacts as number[]).map((contact) => {
      const c = contacts.find((c) => c.id === contact);
      if (!c) return { contact, ok: false, error: "ไม่พบคนนี้ในรายชื่อ" };
      const message = handlers.send_text({ contact, body: a.body });
      return { contact, ok: true, message, waiting: c.composer !== "enabled" };
    }),
  send_files_many: (a) =>
    (a.contacts as number[]).map((contact) => {
      const c = contacts.find((c) => c.id === contact);
      if (!c) return { contact, ok: false, error: "ไม่พบคนนี้ในรายชื่อ" };
      const id = handlers.send_files({ contact, paths: a.paths });
      return { contact, ok: true, id, waiting: c.composer === "offline" };
    }),
  // As the core does: on this device only, at most 10 per chat.
  pin_message: (a) => {
    const m = Object.values(chats)
      .flat()
      .find((m) => m.id === a.id && !m.secret);
    if (!m) throw "ไม่พบข้อความ";
    if (a.on && m.unsent) throw "ปักหมุดข้อความที่ยกเลิกการส่งแล้วไม่ได้";
    if (!a.on) m.pinned_at = null;
    else if (!m.pinned_at) {
      if (chats[m.contact].filter((x) => x.pinned_at && !x.unsent).length >= 10) throw "ปักหมุดได้ไม่เกิน 10 ข้อความต่อแชท เลิกปักหมุดข้อความเก่าก่อน";
      m.pinned_at = Date.now();
    }
    return m.pinned_at ?? null;
  },
  // As the core does: only finished files still on disk ("ย้าย" in the
  // name stands for one that was moved).
  forward_file: (a) => {
    const t = transfers.find((t) => t.id === a.id);
    if (!t || t.status !== "done" || t.outbox) throw "ส่งต่อได้เฉพาะไฟล์ที่ส่งหรือรับเสร็จแล้ว";
    if (t.name.includes("ย้าย")) throw "ไม่พบไฟล์ อาจถูกย้ายหรือลบไปแล้ว";
    return handlers.send_files_many({ contacts: a.contacts, paths: [`C:\\Users\\me\\Downloads\\${t.name}`] });
  },
  // As the core does, but the change "reaches" the other side at once.
  edit_message: (a) => {
    const m = ownMessage(a.id);
    if (!a.body.trim()) throw "ข้อความว่าง ถ้าจะลบให้ใช้ ยกเลิกการส่ง";
    if (m.status !== "queued" && m.status !== "failed") {
      mayChange(m);
      m.edited = true;
    }
    m.body = a.body;
    emit("core", { kind: "changed", message: m });
    return m;
  },
  unsend_message: (a) => {
    const m = ownMessage(a.id);
    if (m.status === "queued" || m.status === "failed") throw "แก้ไขข้อความนี้ไม่ได้";
    mayChange(m);
    Object.assign(m, { body: "", unsent: true, edited: false, reply: null, reactions: null, editable_until: null, pinned_at: null });
    for (const x of chats[m.contact]) if (x.reply?.id === m.id) x.reply = { ...x.reply, text: "" };
    emit("core", { kind: "changed", message: m });
    return m;
  },
  cancel_message: (a) => {
    for (const [k, list] of Object.entries(chats)) {
      const i = list.findIndex((m) => m.id === a.id && m.status === "queued");
      if (i >= 0) {
        list.splice(i, 1);
        recount(Number(k));
        return;
      }
    }
    throw "ข้อความนี้ไม่ได้รอส่งแล้ว";
  },
  retry_message: (a) => {
    for (const [k, list] of Object.entries(chats)) {
      const i = list.findIndex((m) => m.id === a.id && m.status === "failed");
      if (i >= 0) {
        const [m] = list.splice(i, 1);
        Object.assign(m, { status: "queued", created_at: Date.now(), editable_until: Date.now() + EDIT_WINDOW });
        list.push(m);
        recount(Number(k));
        return m;
      }
    }
    throw "ข้อความนี้ไม่ได้รอส่งแล้ว";
  },
  mark_read: (a) => {
    const c = contacts.find((c) => c.id === a.contact);
    if (c) c.unread = 0;
  },
  verify_info: (a) => ({
    contact: contacts.find((c) => c.id === a.contact),
    code: "48 27 91",
    my_fingerprint: me.fingerprint,
  }),
  mark_verified: (a) => {
    const c = contacts.find((c) => c.id === a.contact)!;
    c.state = "verified";
  },
  accept_new_key: (a) => {
    const c = contacts.find((c) => c.id === a.contact)!;
    c.state = "unverified";
    c.fingerprint = c.pending_fingerprint!;
    c.pending_fingerprint = c.old_fingerprint = null;
    c.composer = "enabled";
  },
  send_files: (a) => {
    const id = Math.random().toString(16).slice(2).padEnd(32, "0");
    const name = a.paths[0].split(/[\\/]/).pop();
    const offline = contacts.find((c) => c.id === a.contact)?.composer === "offline";
    transfers.unshift({ id, contact: a.contact, outgoing: true, name, files: a.paths.length, total: 10_000_000, done: 0, status: offline ? "queued" : "offered", reason: null, outbox: offline });
    setTimeout(() => {
      if (offline) recount(a.contact);
      emit("core", offline ? { kind: "outbox", contact: a.contact } : { kind: "transfers" });
    }, 0);
    return id;
  },
  cancel_outbox_file: (a) => {
    const i = transfers.findIndex((t) => t.id === a.id && t.outbox);
    if (i < 0) throw "ไม่พบไฟล์นี้";
    const [t] = transfers.splice(i, 1);
    recount(t.contact);
    emit("core", { kind: "outbox", contact: t.contact });
  },
  transfers: () => transfers,
  chat_files: (a) =>
    transfers
      .filter((t) => t.contact === a.contact)
      .map((t) => ({ ...t, created_at: started[t.id] ?? Date.now() - 3_600_000, image: isImage(t) }))
      .sort((x, y) => x.created_at - y.created_at),
  send_pasted_image: (a) => {
    if (!/^\d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d$/.test(a.stamp)) throw "bad stamp";
    const id = Math.random().toString(16).slice(2).padEnd(32, "0");
    const offline = contacts.find((c) => c.id === a.contact)?.composer === "offline";
    started[id] = Date.now();
    pastedData[id] = `data:image/png;base64,${a.data}`;
    transfers.unshift({ id, contact: a.contact, outgoing: true, name: `ภาพหน้าจอ ${a.stamp}.png`, files: 1, total: Math.floor((a.data.length * 3) / 4), done: 0, status: offline ? "queued" : "offered", reason: null, outbox: offline });
    setTimeout(() => {
      if (offline) {
        recount(a.contact);
        return emit("core", { kind: "outbox", contact: a.contact });
      }
      emit("core", { kind: "transfers" });
      // The other side accepts a moment later.
      setTimeout(() => {
        const t = transfers.find((t) => t.id === id);
        if (t && t.status === "offered") Object.assign(t, { status: "done", done: t.total });
        emit("core", { kind: "transfers" });
      }, 1200);
    }, 0);
    return id;
  },
  image_thumb: (a) => {
    const t = transfers.find((t) => t.id === a.id);
    if (!t) throw "ไม่พบไฟล์นี้";
    if (t.name.includes("ย้าย")) return null;
    return pastedData[a.id] ?? demoThumb;
  },
  open_file: (a) => {
    const t = transfers.find((t) => t.id === a.id);
    if (!t || !isImage(t)) throw "เปิดได้เฉพาะไฟล์ภาพ";
  },
  transfer_action: (a) => {
    const t = transfers.find((t) => t.id === a.id)!;
    t.status = { accept: "active", reject: "rejected", pause: "paused", resume: "active", cancel: "cancelled" }[a.action as string];
    if (a.action === "reject") t.reason = "declined";
    emit("core", { kind: "transfers" });
  },
  send_secret: () => String(seq++).padStart(26, "0"),
  reveal_secret: () => ({ text: "รหัส Wi-Fi ห้องประชุมใหม่คือ Meet-2027-ok ใช้ได้ถึงศุกร์นี้", protected: true }),
  hide_secret: () => {},
  set_capture_protection: () => true,
  settings: () => ({ ...settings, has_pin: pin !== null }),
  away_state: () => ({ ...awayState }),
  set_away: (a) => {
    if (a.replyOn) {
      const t = String(a.message ?? "").trim();
      if (!t) throw "ใส่ข้อความตอบกลับก่อน";
      if ([...t].length > awayState.max) throw `ข้อความตอบกลับยาวได้ไม่เกิน ${awayState.max} ตัวอักษร`;
      awayState.message = t;
    }
    awayState.reply_on = a.replyOn;
    awayState.away = a.away;
    emit("away", { ...awayState });
    return { ...awayState };
  },
  set_flag: (a) => {
    (settings as any)[a.key] = a.on;
  },
  autostart_state: () => autostart,
  // localStorage "mock.autostartFail" = "1" plays the OS refusing.
  set_autostart: (a) => {
    if (localStorage.getItem("mock.autostartFail") === "1") throw "ตั้งค่าการเปิดเองไม่ได้: Access is denied. (os error 5)";
    autostart = a.on;
    return autostart;
  },
  set_retention: (a) => {
    settings.retention_days = a.days;
  },
  set_download_dir: (a) => {
    settings.download_dir = a.dir;
  },
  set_interface: (a) => {
    settings.interface = a.name;
  },
  set_target: (a) => {
    if (!/^\d+\.\d+\.\d+\.\d+(\/\d+)?$/.test(a.target)) throw "ต้องเป็น IPv4 หรือ subnet เช่น 10.20.5.0/24";
    settings.targets = a.add ? [...settings.targets, a.target] : settings.targets.filter((t) => t !== a.target);
  },
  set_pin: (a) => {
    if (a.pin !== null && !/^\d{4,32}$/.test(a.pin)) throw "PIN ต้องเป็นตัวเลข 4-32 หลัก";
    pin = a.pin;
  },
  lock_now: () => {
    if (pin === null) return false;
    locked = true;
    emit("locked", true);
    return true;
  },
  unlock: (a) => {
    if (a.pin !== pin) throw "PIN ไม่ถูกต้อง";
    locked = false;
    emit("locked", false);
  },
  export_backup: () => {},
  quick_target: () => ({ contact: contacts[0], last: chats[1].at(-1) }),
  show_window: () => {},
  open_chat: (a) => emit("open-chat", a.contact),
};

const typingSent: { contact: number; typing: boolean }[] = [];

// Do not disturb and mutes, as the core keeps them.
let dnd: number | "forever" | null = null;
const quiet = (v: any) => (v === "forever" || (typeof v === "number" && v > Date.now()) ? v : null);
const dndJson = () => {
  const v = quiet(dnd);
  return { until: typeof v === "number" ? v : null, forever: v === "forever" };
};
function quietRequest(until: number | null, forever: boolean) {
  if (forever) return "forever" as const;
  if (until === null || until === undefined) return null;
  if (until <= Date.now()) throw "เวลานี้ผ่านไปแล้ว";
  if (until - Date.now() > 7 * 86_400_000) throw "ตั้งได้ไม่เกิน 7 วัน ถ้านานกว่านั้นเลือก จนกว่าจะปิดเอง";
  return until;
}
/** Whether the core would show a banner about `contact`; tests read `mock.notified`. */
const notified: { contact: number; shown: boolean }[] = [];

/** A message from `contact` arrives, as the core would report it. */
function receive(contact: number, body: string) {
  const m = msg(contact, false, body, 0, "delivered");
  chats[contact] ??= [];
  chats[contact].push(m);
  const c = contacts.find((c) => c.id === contact);
  if (c) c.unread += 1;
  notified.push({ contact, shown: !quiet(dnd) && !quiet(c?.muted_until) });
  emit("core", { kind: "message", message: m });
  return m.id;
}

function ownMessage(id: string) {
  const m = Object.values(chats)
    .flat()
    .find((m) => m.id === id);
  if (!m) throw "ไม่พบข้อความ";
  if (!m.outgoing || m.auto || m.unsent || m.secret) throw "แก้ไขข้อความนี้ไม่ได้";
  return m;
}

function mayChange(m: any) {
  if (Date.now() > (m.editable_until ?? 0)) throw "แก้ไขได้ภายใน 15 นาทีหลังส่งเท่านั้น";
  if (OLD_APP.has(m.contact)) throw "แอปของอีกฝ่ายยังไม่รองรับการแก้ไข";
}

export const mock = {
  typingSent,
  notified,
  receive,
  async invoke<T>(cmd: string, args: Record<string, unknown>): Promise<T> {
    const h = handlers[cmd];
    if (!h) throw `mock: no command ${cmd}`;
    return h(args) as T;
  },
  async listen(event: string, f: Listener) {
    if (!listeners.has(event)) listeners.set(event, new Set());
    listeners.get(event)!.add(f);
    return () => listeners.get(event)!.delete(f);
  },
  emit,
};

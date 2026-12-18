<script lang="ts">
  import { untrack } from "svelte";
  import { call, inTauri, on, why, type AwayState, type Contact, type Me, type Message, type Transfer } from "../api";
  import Away from "./Away.svelte";
  import { pickFiles } from "../pick";
  import Chat from "./Chat.svelte";
  import ContactList from "./ContactList.svelte";
  import Menu from "./Menu.svelte";
  import Modal from "./Modal.svelte";
  import Forward, { type Forwarding } from "./Forward.svelte";
  import { HOUR, dndValue, isQuiet, tomorrowAt8, untilText, type DndState, type QuietValue } from "../quiet";
  import MultiSend from "./MultiSend.svelte";
  import Palette, { type Command } from "./Palette.svelte";
  import Radar from "./Radar.svelte";
  import Settings from "./Settings.svelte";
  import UpdateBar from "./UpdateBar.svelte";
  import Transfers from "./Transfers.svelte";
  import Verify from "./Verify.svelte";
  import Avatar from "./Avatar.svelte";

  let { me = $bindable(), version, lock }: { me: Me; version: string; lock: () => void } = $props();

  let contacts = $state<Contact[]>([]);
  let selected = $state<number | null>(null);
  let messages = $state<Message[]>([]);
  /** Files sent to or received from the open chat. */
  let files = $state<Transfer[]>([]);
  /** Secrets received this session, per contact (never stored). */
  let secrets = $state<Record<number, Message[]>>({});
  let transfers = $state<Transfer[]>([]);
  let modal = $state<"" | "verify" | "transfers" | "palette" | "settings" | "multi" | "away" | "forward">("");
  let forwarding = $state<Forwarding | null>(null);
  let away = $state<AwayState | null>(null);

  // Do not disturb: kept by the core, which also stops the banners. The
  // clock ends a timed one here and puts the tray tick right.
  let dnd = $state<DndState | null>(null);
  let statusMenu = $state(false);
  let clock = $state(Date.now());
  const dndOn = $derived(isQuiet(dndValue(dnd), clock));
  $effect(() => {
    const t = setInterval(() => {
      clock = Date.now();
      if (dnd?.until && dnd.until <= clock) call<DndState>("dnd_state").then((s) => (dnd = s)).catch(() => {});
    }, 30_000);
    return () => clearInterval(t);
  });

  async function setDnd(until: number | null, forever = false) {
    try {
      dnd = await call<DndState>("set_dnd", { until, forever });
      clock = Date.now();
      say(until === null && !forever ? "ปิดห้ามรบกวนแล้ว" : `ห้ามรบกวน${untilText(dndValue(dnd), "จนกว่าจะปิดเอง")}`);
    } catch (e) {
      say(why(e));
    }
  }

  /** Mute `contact` (or unmute with both empty). */
  async function mute(contact: number, until: number | null, forever = false) {
    try {
      const v = await call<QuietValue>("set_mute", { contact, until, forever });
      contacts = contacts.map((c) => (c.id === contact ? { ...c, muted_until: v } : c));
      return null;
    } catch (e) {
      return why(e);
    }
  }

  async function back() {
    if (!away) return;
    try {
      away = await call<AwayState>("set_away", { away: false, replyOn: away.reply_on, message: away.message });
    } catch (e) {
      say(why(e));
    }
  }
  /** People chosen for a message to several people. */
  let picked = $state<number[]>([]);
  /** Choosing mode: a click on a person toggles instead of opening the chat. */
  let picking = $state(false);
  let verifyId = $state<number | null>(null);
  let dropTarget = $state<number | null>(null);
  let toast = $state("");
  let narrow = $state(false);

  const current = $derived(contacts.find((c) => c.id === selected) ?? null);

  // Who is typing to us. Each "typing" shows for 6 s unless another comes.
  let typing = $state<Record<number, boolean>>({});
  const typingTimers = new Map<number, ReturnType<typeof setTimeout>>();
  function setTyping(contact: number, on: boolean) {
    clearTimeout(typingTimers.get(contact));
    typingTimers.delete(contact);
    if (on) typingTimers.set(contact, setTimeout(() => setTyping(contact, false), 6000));
    if (on !== !!typing[contact]) typing = { ...typing, [contact]: on };
  }
  // Gone offline: not typing any more.
  $effect(() => {
    for (const c of contacts) if (c.presence === "offline" && untrack(() => typing[c.id])) setTyping(c.id, false);
  });
  const shown = $derived(
    current
      ? [...messages, ...(secrets[current.id] ?? [])].sort((a, b) => a.created_at - b.created_at)
      : [],
  );
  const pickedContacts = $derived(
    picked.map((id) => contacts.find((c) => c.id === id)).filter((c): c is Contact => !!c),
  );
  const online = $derived(contacts.filter((c) => c.presence === "online").length);
  const offers = $derived(transfers.filter((t) => !t.outgoing && t.status === "offered").length);
  const collisionName = $derived(
    current?.collision != null ? (contacts.find((c) => c.id === current!.collision)?.name ?? null) : null,
  );

  async function loadContacts() {
    contacts = await call<Contact[]>("contacts").catch(() => contacts);
  }
  async function loadMessages() {
    if (selected === null) return void (messages = []);
    const id = selected;
    const m = await call<Message[]>("conversation", { contact: id }).catch(() => []);
    if (selected === id) messages = m;
  }
  async function loadFiles() {
    if (selected === null) return void (files = []);
    const id = selected;
    const f = await call<Transfer[]>("chat_files", { contact: id }).catch(() => null);
    if (f && selected === id) files = f;
  }
  async function loadTransfers() {
    const fresh = await call<Transfer[]>("transfers").catch(() => transfers);
    // Keep the last known rate; it only arrives with progress events.
    const rates = new Map(transfers.map((t) => [t.id, t.rate]));
    transfers = fresh.map((t) => ({ ...t, rate: t.rate ?? rates.get(t.id) }));
  }

  function markRead() {
    if (selected !== null && document.hasFocus())
      call("mark_read", { contact: selected }).then(loadContacts).catch(() => {});
  }

  function toggle(id: number) {
    picked = picked.includes(id) ? picked.filter((x) => x !== id) : [...picked, id];
  }

  function stopPicking() {
    picked = [];
    picking = false;
  }

  function pick(id: number) {
    selected = id;
    modal = modal === "palette" ? "" : modal;
  }

  // A message to bring into view once its chat has loaded (a search hit).
  // A new object each time, so picking the same hit again jumps again.
  let focus = $state<{ id: string } | null>(null);
  let pendingFocus: { contact: number; id: string } | null = null;

  function openMessage(contact: number, id: string) {
    if (selected === contact) {
      focus = { id };
    } else {
      pendingFocus = { contact, id };
      pick(contact);
    }
  }

  $effect(() => {
    void selected;
    focus = null;
    loadMessages().then(() => {
      if (pendingFocus && pendingFocus.contact === selected) focus = { id: pendingFocus.id };
      pendingFocus = null;
      markRead();
    });
    files = [];
    loadFiles();
  });

  function say(t: string) {
    toast = t;
    setTimeout(() => toast === t && (toast = ""), 4000);
  }

  // Events from the core.
  $effect(() => {
    loadContacts();
    loadTransfers();
    call<AwayState>("away_state").then((s) => (away = s)).catch(() => {});
    call<DndState>("dnd_state").then((s) => (dnd = s)).catch(() => {});
    const offs = [
      on<any>("core", (p) => {
        switch (p.kind) {
          case "typing":
            setTyping(p.contact, p.typing);
            break;
          // Edited or unsent: replaced in place, never notified.
          case "changed":
            messages = messages.map((m) => (m.id === p.message.id ? keep(m, p.message) : m));
            loadContacts();
            break;
          case "message":
            if (!p.message.outgoing) setTyping(p.message.contact, false);
            if (p.message.contact === selected) {
              messages = [...messages, p.message];
              markRead();
            }
            loadContacts();
            break;
          // A reaction is never notified and never counted as unread.
          case "reaction":
            messages = messages.map((m) =>
              m.id === p.id
                ? { ...m, reactions: { mine: null, theirs: null, ...m.reactions, [p.mine ? "mine" : "theirs"]: p.emoji } }
                : m,
            );
            break;
          case "status":
            messages = messages.map((m) => (m.id === p.id ? { ...m, status: p.status } : m));
            secrets = Object.fromEntries(
              Object.entries(secrets).map(([k, l]) => [k, l.map((m) => (m.id === p.id ? { ...m, status: p.status } : m))]),
            );
            if (p.status === "queued" || p.status === "sent" || p.status === "failed") reloadCountsSoon();
            break;
          case "outbox":
            loadTransfers();
            loadFiles();
            loadContacts();
            break;
          case "secret":
            secrets[p.contact] = [
              ...(secrets[p.contact] ?? []),
              { id: p.id, contact: p.contact, outgoing: false, body: "", created_at: p.created_at, status: "delivered", secret: true },
            ];
            break;
          case "secret_gone":
            secrets[p.contact] = (secrets[p.contact] ?? []).map((m) => (m.id === p.id ? { ...m, status: "read" } : m));
            break;
          case "progress":
            transfers = transfers.map((t) => (t.id === p.id ? { ...t, done: p.done, total: p.total, rate: p.rate, status: "active" } : t));
            files = files.map((t) => (t.id === p.id ? { ...t, done: p.done, total: p.total, status: "active" } : t));
            break;
          case "transfers":
            loadTransfers();
            loadFiles();
            break;
          case "bad_name":
            say(`ไม่รับไฟล์ชื่อ "${p.path}" เพราะชื่อหรือที่อยู่ไม่ปลอดภัย`);
            break;
          default:
            loadContacts();
        }
      }),
      on("presence", loadContacts),
      on<AwayState>("away", (s) => (away = s)),
      on<DndState>("dnd", (s) => {
        dnd = s;
        clock = Date.now();
      }),
      on<number>("open-chat", (id) => pick(id)),
    ];
    const t = setInterval(loadContacts, 15_000);
    const focus = () => markRead();
    addEventListener("focus", focus);
    return () => {
      offs.forEach((o) => o.then((f) => f()));
      clearInterval(t);
      removeEventListener("focus", focus);
    };
  });

  // Narrow layout: list and chat take turns below 860px.
  $effect(() => {
    const mq = matchMedia("(max-width: 859px)");
    narrow = mq.matches;
    const f = () => (narrow = mq.matches);
    mq.addEventListener("change", f);
    return () => mq.removeEventListener("change", f);
  });

  // Keyboard: Ctrl/Cmd+K palette.
  $effect(() => {
    const k = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        modal = modal === "palette" ? "" : "palette";
      } else if (e.key === "Escape" && !modal && (picking || picked.length)) {
        stopPicking();
      }
    };
    addEventListener("keydown", k);
    return () => removeEventListener("keydown", k);
  });

  // Idle lock: 10 minutes without input, when a PIN is set and it is on.
  $effect(() => {
    let last = Date.now();
    const touch = () => (last = Date.now());
    const evs = ["pointerdown", "keydown", "pointermove", "wheel"];
    evs.forEach((e) => addEventListener(e, touch, { passive: true }));
    const t = setInterval(async () => {
      if (Date.now() - last < 10 * 60_000) return;
      const s = await call<any>("settings").catch(() => null);
      if (s?.lock_idle && s.has_pin && (await call<boolean>("lock_now").catch(() => false))) lock();
      last = Date.now();
    }, 30_000);
    return () => {
      evs.forEach((e) => removeEventListener(e, touch));
      clearInterval(t);
    };
  });

  // Dragging files from the desktop onto a person on the radar, list or chat.
  $effect(() => {
    if (!inTauri) return;
    let off: (() => void) | undefined;
    import("@tauri-apps/api/webview").then(async ({ getCurrentWebview }) => {
      off = await getCurrentWebview().onDragDropEvent((e) => {
        const p = e.payload;
        if (p.type === "leave") return void (dropTarget = null);
        const r = devicePixelRatio || 1;
        const el = document.elementFromPoint(p.position.x / r, p.position.y / r);
        const id = Number(el?.closest<HTMLElement>("[data-drop-contact]")?.dataset.dropContact);
        const c = contacts.find((c) => c.id === id);
        if (p.type === "drop") {
          dropTarget = null;
          if (c && picked.includes(c.id) && picked.length > 1) sendFilesMany(picked, p.paths);
          else if (c) sendFiles(c.id, p.paths);
          else if (p.paths.length) say("ปล่อยไฟล์บนคนในเรดาร์ รายชื่อ หรือห้องแชท");
        } else {
          dropTarget = c ? c.id : null;
        }
      });
    });
    return () => off?.();
  });

  async function sendFiles(id: number, paths: string[]) {
    if (!paths.length) return;
    const c = contacts.find((c) => c.id === id);
    try {
      await call("send_files", { contact: id, paths });
      say(
        c?.composer === "enabled"
          ? `ส่งคำขอส่งไฟล์ให้ ${c?.name} แล้ว รออีกฝ่ายกดรับ`
          : `${c?.name} ออฟไลน์อยู่ จะส่งคำขอส่งไฟล์ให้เมื่ออีกฝ่ายกลับมา`,
      );
      loadTransfers();
      loadFiles();
    } catch (e) {
      say(why(e));
    }
  }

  async function sendImage(data: string, stamp: string) {
    if (selected === null) return null;
    try {
      await call("send_pasted_image", { contact: selected, data, stamp });
      loadTransfers();
      loadFiles();
      loadContacts();
      return null;
    } catch (e) {
      return why(e);
    }
  }

  async function fileAction(id: string, action: string) {
    try {
      await call("transfer_action", { id, action });
    } catch (e) {
      say(why(e));
    }
  }

  async function cancelFile(id: string) {
    try {
      await call("cancel_outbox_file", { id });
    } catch (e) {
      say(why(e));
    }
  }

  async function sendFilesMany(ids: number[], paths: string[]) {
    if (!paths.length) return;
    try {
      const res = await call<{ contact: number; ok: boolean; waiting?: boolean; error?: string }[]>("send_files_many", {
        contacts: ids,
        paths,
      });
      const failed = res.filter((r) => !r.ok);
      const waiting = res.filter((r) => r.ok && r.waiting).length;
      say(
        `ส่งคำขอส่งไฟล์ถึง ${res.length - failed.length} คน` +
          (waiting ? ` · ${waiting} คนรอส่งเมื่อกลับมาออนไลน์` : "") +
          (failed.length ? ` · ส่งไม่ได้: ${failed.map((r) => `${contacts.find((c) => c.id === r.contact)?.name} (${r.error})`).join(", ")}` : ""),
      );
      loadTransfers();
      loadContacts();
    } catch (e) {
      say(why(e));
    }
  }

  function multiSent(sentMessages: Message[], summary: string) {
    const mine = sentMessages.filter((m) => m.contact === selected);
    if (mine.length) messages = [...messages, ...mine];
    say(summary);
    loadContacts();
    loadTransfers();
  }

  async function attach() {
    if (selected !== null) sendFiles(selected, await pickFiles());
  }

  async function send(text: string, replyTo?: string) {
    if (selected === null) return null;
    try {
      const m = await call<Message>("send_text", { contact: selected, body: text, replyTo });
      if (m.contact === selected) messages = [...messages, m];
      loadContacts();
      return null;
    } catch (e) {
      return why(e);
    }
  }

  /** A changed message, keeping what only this screen knows (reactions
   * and its pin); an unsent one keeps neither. */
  const keep = (old: Message, m: Message): Message =>
    m.unsent ? { ...m, reactions: null, pinned_at: null } : { ...m, reactions: old.reactions, pinned_at: old.pinned_at };

  /** Pin or unpin a message on this device: null, or what went wrong. */
  async function pin(id: string, on: boolean) {
    try {
      const at = await call<number | null>("pin_message", { id, on });
      messages = messages.map((m) => (m.id === id ? { ...m, pinned_at: at } : m));
      return null;
    } catch (e) {
      return why(e);
    }
  }

  /** Edit or unsend one of our messages: null, or what went wrong. */
  async function change(id: string, body: string | null) {
    try {
      const m = body === null ? await call<Message>("unsend_message", { id }) : await call<Message>("edit_message", { id, body });
      messages = messages.map((x) => (x.id === id ? keep(x, m) : x));
      return null;
    } catch (e) {
      return why(e);
    }
  }

  /** React to a message; `null` takes ours back. The event shows it. */
  async function react(id: string, emoji: string | null) {
    try {
      await call("react", { id, emoji });
      return null;
    } catch (e) {
      return why(e);
    }
  }

  async function cancelMessage(id: string) {
    try {
      await call("cancel_message", { id });
      messages = messages.filter((m) => m.id !== id);
      loadContacts();
    } catch (e) {
      say(why(e));
    }
  }

  async function retryMessage(id: string) {
    try {
      const m = await call<Message>("retry_message", { id });
      // Back at the end of the chat, as a new message would be.
      messages = [...messages.filter((x) => x.id !== id), m];
      loadContacts();
    } catch (e) {
      say(why(e));
    }
  }

  // Waiting counts change with every queued message sent; reload once
  // a burst of status events settles.
  let countsTimer: ReturnType<typeof setTimeout> | undefined;
  function reloadCountsSoon() {
    clearTimeout(countsTimer);
    countsTimer = setTimeout(loadContacts, 300);
  }

  async function sendSecret(text: string) {
    if (selected === null) return null;
    try {
      const id = await call<string>("send_secret", { contact: selected, body: text });
      const s: Message = { id, contact: selected, outgoing: true, body: "", created_at: Date.now(), status: "sent", secret: true };
      secrets[selected] = [...(secrets[selected] ?? []), s];
      return null;
    } catch (e) {
      return why(e);
    }
  }

  function openVerify(id: number) {
    verifyId = id;
    modal = "verify";
  }

  async function lockNow() {
    if (await call<boolean>("lock_now").catch(() => false)) lock();
    else say("ตั้ง PIN ในหน้าตั้งค่าก่อน จึงจะล็อกได้");
  }

  const commands: Command[] = [
    { label: "ส่งไฟล์ให้คนที่เปิดแชทอยู่", run: attach },
    { label: "ส่งโฟลเดอร์ให้คนที่เปิดแชทอยู่", run: async () => selected !== null && sendFiles(selected, await pickFiles(true)) },
    { label: "ศูนย์ส่งไฟล์", run: () => (modal = "transfers") },
    { label: "ส่งถึงหลายคน", run: () => (picking = true) },
    { label: "ยืนยันตัวตนคนที่เปิดแชทอยู่", run: () => selected !== null && openVerify(selected) },
    { label: "แสดงลายนิ้วมือของฉัน", run: () => (modal = "settings") },
    { label: "ตั้งค่า", run: () => (modal = "settings") },
    { label: "ตั้งสถานะไม่อยู่ / ตอบกลับอัตโนมัติ", run: () => (modal = "away") },
    { label: "กลับมาแล้ว (เลิกสถานะไม่อยู่)", run: back },
    { label: "ห้ามรบกวน 1 ชั่วโมง", run: () => setDnd(Date.now() + HOUR) },
    { label: "ห้ามรบกวนถึง 8 โมงเช้าพรุ่งนี้", run: () => setDnd(tomorrowAt8()) },
    { label: "ห้ามรบกวนจนกว่าจะปิดเอง", run: () => setDnd(null, true) },
    { label: "ปิดห้ามรบกวน", run: () => setDnd(null) },
    {
      label: "ปิดเสียง / เปิดเสียง คนที่เปิดแชทอยู่",
      run: async () => {
        if (!current) return say("เปิดแชทกับคนที่จะปิดเสียงก่อน");
        const c = current;
        const muted = isQuiet(c.muted_until, Date.now());
        const r = await (muted ? mute(c.id, null) : mute(c.id, null, true));
        say(r ?? (muted ? `เปิดการแจ้งเตือนของ ${c.name} แล้ว` : `ปิดเสียง ${c.name} จนกว่าจะเปิดเอง`));
      },
    },
    {
      label: "เปลี่ยนสถานะ ซ่อนตัว/แสดงตัวบนเรดาร์",
      run: async () => {
        const s = await call<any>("settings");
        await call("set_flag", { key: "hidden", on: !s.hidden });
        say(s.hidden ? "แสดงตัวบนเรดาร์แล้ว" : "ซ่อนตัวจากเรดาร์แล้ว คนที่ยืนยันแล้วยังส่งหาคุณได้");
      },
    },
    { label: "โหมดลอยตัว", run: () => call("show_window", { label: "dock", show: true }) },
    { label: "ล็อกแอปตอนนี้", run: lockNow },
  ];
</script>

<div class="app" class:narrow class:inchat={narrow && current} class:isaway={away?.away || dndOn}>
  <header class="top">
    <span class="logo">
      <svg width="22" height="22" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="10" fill="none" stroke="#3DD6B5" stroke-width="2"></circle><circle cx="12" cy="12" r="5" fill="none" stroke="#3DD6B5" stroke-width="2"></circle><circle cx="12" cy="12" r="1.6" fill="#3DD6B5"></circle></svg>
      <b>my-message</b>
    </span>
    <button class="search" onclick={() => (modal = "palette")} aria-keyshortcuts="Control+K" aria-label="ค้นหาคน หรือพิมพ์คำสั่ง (Ctrl+K)">
      <span>ค้นหาคน หรือพิมพ์คำสั่ง</span><kbd>Ctrl K</kbd>
    </button>
    <span class="anchor">
      <button
        class="status"
        class:off={away?.away}
        aria-haspopup="menu"
        aria-expanded={statusMenu}
        onclick={() => (statusMenu = !statusMenu)}
        aria-label="สถานะของฉัน: {away?.away ? 'ไม่อยู่' : 'ออนไลน์'}{dndOn ? ' · ห้ามรบกวน' : ''} (กดเพื่อเปลี่ยน)">
        <span class="dot" aria-hidden="true"></span>{away?.away ? "ไม่อยู่" : "ออนไลน์"}{#if dndOn}<span aria-hidden="true">🔕</span>{/if}
      </button>
      {#if statusMenu}
        <Menu
          label="สถานะและการแจ้งเตือน"
          close={() => (statusMenu = false)}
          items={[
            { label: away?.away ? "แก้ไขสถานะไม่อยู่…" : "ตั้งสถานะไม่อยู่…", run: () => (modal = "away") },
            ...(away?.away ? [{ label: "กลับมาแล้ว", run: back }] : []),
            { label: "ห้ามรบกวน 1 ชั่วโมง", run: () => setDnd(Date.now() + HOUR) },
            { label: "ห้ามรบกวนถึง 8 โมงเช้าพรุ่งนี้", run: () => setDnd(tomorrowAt8()) },
            { label: "ห้ามรบกวนจนกว่าจะปิดเอง", run: () => setDnd(null, true) },
            ...(dndOn ? [{ label: "ปิดห้ามรบกวน", run: () => setDnd(null) }] : []),
          ]} />
      {/if}
    </span>
    <span class="lan" role="status"><span class="dot" aria-hidden="true"></span>LAN · {online} คนออนไลน์</span>
    <button class="ib" onclick={() => (modal = "transfers")} aria-label="ศูนย์ส่งไฟล์{offers ? ` มีคำขอ ${offers}` : ''}">
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M12 3v12M7 10l5 5 5-5M5 21h14"></path></svg>
      {#if offers}<span class="nb" aria-hidden="true">{offers}</span>{/if}
    </button>
    <button class="ib" onclick={lockNow} aria-label="ล็อกแอป">
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="5" y="11" width="14" height="10" rx="2"></rect><path d="M8 11V8a4 4 0 018 0v3"></path></svg>
    </button>
    <button class="me" onclick={() => (modal = "settings")} aria-label="ตั้งค่าและโปรไฟล์ของฉัน">
      <Avatar name={me.name} avatar={me.avatar} kp={me.keyprint} tone={me.tone} size={30} />
    </button>
  </header>

  {#if away?.away || dndOn}
  <div class="bars">
  {#if dndOn}
    <div class="awaybar dndbar" role="status">
      <span class="grow">🔕 ห้ามรบกวน{untilText(dndValue(dnd), "จนกว่าจะปิดเอง", clock)} · ข้อความยังเข้าตามปกติแต่ไม่แจ้งเตือน</span>
      <button class="btn small" onclick={() => setDnd(null)}>ปิดห้ามรบกวน</button>
    </div>
  {/if}
  {#if away?.away}
    <div class="awaybar" role="status">
      <span class="grow">
        คุณตั้งสถานะไม่อยู่ ·
        {#if away.reply_on}ตอบกลับอัตโนมัติ: “{away.message}”{:else}ไม่ได้ตอบกลับอัตโนมัติ{/if}
      </span>
      <button class="btn small" onclick={() => (modal = "away")}>แก้ไข</button>
      <button class="btn small primary" onclick={back}>กลับมาแล้ว</button>
    </div>
  {/if}
  </div>
  {/if}

  <aside aria-label="คนในวง LAN">
    <Radar {contacts} {selected} {dropTarget} {pick} {picked} {picking} {toggle} />
    <!-- One row of fixed height, so choosing never moves the list under the pointer. -->
    {#if picking || picked.length}
      <div class="sechead pickbar" role="region" aria-label="เลือกหลายคน">
        <span aria-live="polite">เลือก {picked.length} คน</span>
        <button class="btn small primary" disabled={!picked.length} onclick={() => (modal = "multi")}>เขียนข้อความ</button>
        <button class="btn small" onclick={stopPicking}>ยกเลิก</button>
      </div>
    {:else}
      <div class="sechead">
        <h2 class="sec">ทุกคน <span class="muted">{contacts.length}</span></h2>
        <button class="btn small multi" onclick={() => (picking = true)} title="หรือ Ctrl+คลิกที่คน">ส่งถึงหลายคน</button>
      </div>
    {/if}
    <ContactList {contacts} {selected} {dropTarget} {pick} {picked} {picking} {toggle} />
  </aside>

  <main class="main">
    {#if current}
      {#if narrow}
        <button class="back btn small" onclick={() => (selected = null)}>← รายชื่อ</button>
      {/if}
      <Chat
        contact={current}
        messages={shown}
        {collisionName}
        dropping={dropTarget === current.id}
        {send}
        {react}
        {change}
        {pin}
        mute={(until: number | null, forever?: boolean) => mute(current!.id, until, forever)}
        forward={(what: Forwarding) => {
          forwarding = what;
          modal = "forward";
        }}
        typing={!!typing[current.id]}
        {sendSecret}
        {attach}
        verify={() => openVerify(current!.id)}
        cancel={cancelMessage}
        retry={retryMessage}
        {files}
        {sendImage}
        {fileAction}
        {cancelFile}
        {focus}
        modalOpen={modal !== ""}
      />
    {:else}
      <div class="empty">
        <p>เลือกคนจากเรดาร์หรือรายชื่อเพื่อเริ่มคุย</p>
        <p class="muted">ลากไฟล์มาปล่อยบนคนในเรดาร์เพื่อส่งได้ทันที · Ctrl+K เพื่อค้นหา</p>
      </div>
    {/if}
  </main>

  {#if toast}<div class="toast" role="status">{toast}</div>{/if}
  <UpdateBar busy={transfers.filter((t) => t.status === "active").length} />
</div>

{#if modal === "palette"}
  <Modal label="ค้นหาและคำสั่ง" close={() => (modal = "")} width="600px" top>
    <Palette {contacts} {commands} {pick} {openMessage} close={() => (modal = "")} />
  </Modal>
{:else if modal === "verify" && verifyId !== null}
  <Modal label="ยืนยันตัวตน" close={() => (modal = "")}>
    <Verify contactId={verifyId} close={() => (modal = "")} changed={loadContacts} />
  </Modal>
{:else if modal === "transfers"}
  <Modal label="ศูนย์ส่งไฟล์" close={() => (modal = "")} width="640px">
    <Transfers {transfers} {contacts} verify={openVerify} close={() => (modal = "")} />
  </Modal>
{:else if modal === "multi"}
  <Modal label="ส่งถึงหลายคน" close={() => (modal = "")} width="620px">
    <MultiSend
      recipients={pickedContacts}
      remove={toggle}
      keepOnly={(ids) => (picked = ids)}
      sent={multiSent}
      close={() => {
        modal = "";
        if (!picked.length) stopPicking();
      }}
    />
  </Modal>
{:else if modal === "forward" && forwarding}
  <Modal label={forwarding.kind === "text" ? "ส่งต่อข้อความ" : "ส่งต่อไฟล์"} close={() => (modal = "")} width="520px">
    <Forward what={forwarding} {contacts} sent={multiSent} close={() => (modal = "")} />
  </Modal>
{:else if modal === "away" && away}
  <Modal label="สถานะไม่อยู่" close={() => (modal = "")} width="480px">
    <Away current={away} saved={(s) => (away = s)} close={() => (modal = "")} />
  </Modal>
{:else if modal === "settings"}
  <Modal label="ตั้งค่า" close={() => (modal = "")} width="920px">
    <Settings {me} {version} saved={(m) => ((me = m), loadContacts())} close={() => (modal = "")} />
  </Modal>
{/if}

<style>
  .app {
    height: 100vh;
    display: grid;
    grid-template-columns: 320px minmax(0, 1fr);
    grid-template-rows: 56px minmax(0, 1fr);
    grid-template-areas: "top top" "aside main";
  }
  .app.isaway {
    grid-template-rows: 56px auto minmax(0, 1fr);
    grid-template-areas: "top top" "away away" "aside main";
  }
  .bars {
    grid-area: away;
  }
  .anchor {
    position: relative;
  }
  .awaybar.dndbar {
    background: #17202e;
    border-bottom-color: var(--accent);
  }
  .awaybar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 16px;
    background: #2a2210;
    border-bottom: 1px solid var(--warn);
    color: var(--text);
    font-size: 13px;
  }
  .awaybar .grow {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .status {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 32px;
    padding: 0 10px;
    border: 1px solid var(--line3);
    border-radius: 99px;
    background: transparent;
    color: var(--soft);
    font-size: 12px;
    white-space: nowrap;
  }
  .status.off .dot {
    background: var(--warn);
  }
  .top {
    grid-area: top;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 0 16px;
    border-bottom: 1px solid var(--line);
    background: var(--panel);
  }
  .logo {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 15px;
  }
  .search {
    flex: 1;
    max-width: 460px;
    margin: 0 auto;
    height: 36px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 0 8px 0 14px;
    border-radius: 10px;
    border: 1px solid var(--line2);
    background: var(--field);
    color: var(--muted);
  }
  kbd {
    font-family: var(--mono);
    font-size: 11px;
    padding: 2px 6px;
    border-radius: 6px;
    border: 1px solid var(--line3);
  }
  .lan {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--muted);
    white-space: nowrap;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--accent);
  }
  .ib {
    position: relative;
    width: 36px;
    height: 36px;
    border-radius: 10px;
    border: 1px solid var(--line2);
    background: transparent;
    color: var(--soft);
    display: grid;
    place-items: center;
  }
  .nb {
    position: absolute;
    top: -6px;
    right: -6px;
    min-width: 18px;
    height: 18px;
    border-radius: 99px;
    background: var(--warn);
    color: #1a1305;
    font-size: 11px;
    font-weight: 600;
    line-height: 18px;
  }
  .me {
    padding: 0;
    border: 0;
    background: none;
    line-height: 0;
    border-radius: 50%;
  }
  aside {
    grid-area: aside;
    min-height: 0;
    overflow: auto;
    padding: 18px 12px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    border-right: 1px solid var(--line);
    background: var(--panel);
  }
  .sechead {
    box-sizing: border-box;
    height: 44px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    border: 1px solid transparent;
    border-radius: 10px;
  }
  .sechead .sec {
    margin: 0 10px;
  }
  .sechead .multi {
    min-height: 28px;
    margin-right: 4px;
  }
  .pickbar {
    position: sticky;
    top: -18px;
    z-index: 1;
    padding: 0 6px 0 10px;
    border-color: rgba(61, 214, 181, 0.45);
    background: #10231f;
    font-size: 13px;
    font-weight: 600;
  }
  .pickbar span {
    flex: 1;
  }
  .sec {
    margin: 8px 10px 0;
    font-size: 12px;
    font-weight: 600;
    color: var(--soft);
  }
  .main {
    grid-area: main;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .empty {
    margin: auto;
    text-align: center;
    padding: 24px;
  }
  .empty p {
    margin: 4px 0;
  }
  .back {
    align-self: flex-start;
    margin: 10px 16px 0;
  }
  .toast {
    position: fixed;
    left: 50%;
    bottom: 24px;
    transform: translateX(-50%);
    max-width: min(560px, 92vw);
    padding: 10px 16px;
    border-radius: 10px;
    background: var(--raised);
    border: 1px solid var(--line3);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.4);
  }
  /* Narrow: one column; the list, or the chat once someone is picked. */
  .narrow {
    grid-template-columns: minmax(0, 1fr);
    grid-template-areas: "top" "aside";
  }
  .narrow .lan,
  .narrow .search span {
    display: none;
  }
  .narrow .search {
    flex: 0 0 auto;
    margin: 0 0 0 auto;
  }
  .narrow aside {
    border-right: 0;
  }
  .narrow .main {
    display: none;
  }
  .narrow.inchat {
    grid-template-areas: "top" "main";
  }
  .narrow.isaway {
    grid-template-areas: "top" "away" "aside";
  }
  .narrow.inchat.isaway {
    grid-template-areas: "top" "away" "main";
  }
  .narrow.inchat aside {
    display: none;
  }
  .narrow.inchat .main {
    display: flex;
  }
</style>

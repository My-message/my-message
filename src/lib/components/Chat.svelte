<script lang="ts">
  import { tick, untrack } from "svelte";
  import { call, type Contact, type Message, type SearchHit, type Transfer } from "../api";
  import { markParts, searchQuery, size, STATE, time, transferLine } from "../util";
  import Avatar from "./Avatar.svelte";
  import Menu from "./Menu.svelte";
  import type { Forwarding } from "./Forward.svelte";
  import { HOUR, isQuiet, untilText } from "../quiet";
  import SecretCard from "./SecretCard.svelte";

  let {
    contact,
    messages,
    collisionName = null,
    dropping = false,
    send,
    react,
    change,
    pin,
    mute,
    forward,
    typing = false,
    sendSecret,
    attach,
    verify,
    cancel,
    retry,
    files = [],
    sendImage,
    fileAction,
    cancelFile,
    focus = null,
    modalOpen = false,
  }: {
    contact: Contact;
    messages: Message[];
    /** Name of the verified contact this one shares a name with. */
    collisionName?: string | null;
    dropping?: boolean;
    /** Send text, as a reply to `replyTo` when given. */
    send: (text: string, replyTo?: string) => Promise<string | null>;
    /** React to a message with an emoji; `null` takes ours back. */
    react: (id: string, emoji: string | null) => Promise<string | null>;
    /** Edit one of our messages (`null` unsends it). */
    change: (id: string, body: string | null) => Promise<string | null>;
    /** Pin (`true`) or unpin a message on this device. */
    pin: (id: string, on: boolean) => Promise<string | null>;
    /** Open the forward window for a message or a file. */
    forward: (what: Forwarding) => void;
    /** Mute this person until a time, for good, or (both empty) unmute. */
    mute: (until: number | null, forever?: boolean) => Promise<string | null>;
    /** The contact is typing to us right now. */
    typing?: boolean;
    sendSecret: (text: string) => Promise<string | null>;
    attach: () => void;
    verify: () => void;
    /** Cancel a message still waiting to be sent. */
    cancel: (id: string) => void;
    /** Put a failed message back in the queue. */
    retry: (id: string) => void;
    /** Files sent to or received from this person (`chat_files`). */
    files?: Transfer[];
    /** Send a pasted image: base64 of the image, and the local time. */
    sendImage: (data: string, stamp: string) => Promise<string | null>;
    /** accept / reject an offer, as in the transfer center. */
    fileAction: (id: string, action: string) => void;
    /** Cancel a file offer still waiting to be sent. */
    cancelFile: (id: string) => void;
    /** A message to scroll to and highlight (a search hit). */
    focus?: { id: string } | null;
    /** A dialog is open: Ctrl+F belongs to it, not to the chat. */
    modalOpen?: boolean;
  } = $props();

  type Row = { at: number; m: Message; f?: undefined } | { at: number; f: Transfer; m?: undefined };
  const rows = $derived<Row[]>(
    [
      ...messages.map((m) => ({ at: m.created_at, m })),
      ...files.map((f) => ({ at: f.created_at ?? 0, f })),
    ].sort((a, b) => a.at - b.at),
  );

  // A pasted image waits here until the person sends or drops it.
  let pasted = $state<{ blob: Blob; url: string; w: number; h: number } | null>(null);
  let sendingImage = $state(false);

  function dropPasted() {
    if (pasted) URL.revokeObjectURL(pasted.url);
    pasted = null;
  }

  function onPaste(e: ClipboardEvent) {
    const item = [...(e.clipboardData?.items ?? [])].find((i) => i.kind === "file" && i.type.startsWith("image/"));
    const blob = item?.getAsFile();
    if (!blob) return; // text: paste as usual
    e.preventDefault();
    error = "";
    if (blob.size > 20 * 1024 * 1024) {
      error = "ภาพใหญ่เกิน 20 MB";
      return;
    }
    dropPasted();
    const url = URL.createObjectURL(blob);
    const img = new Image();
    img.onload = () => {
      if (pasted?.url === url) pasted = { ...pasted, w: img.naturalWidth, h: img.naturalHeight };
    };
    img.src = url;
    pasted = { blob, url, w: 0, h: 0 };
  }

  const pad = (n: number) => String(n).padStart(2, "0");
  function stamp(d = new Date()) {
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}.${pad(d.getMinutes())}.${pad(d.getSeconds())}`;
  }

  function base64(blob: Blob): Promise<string> {
    return new Promise((ok, fail) => {
      const r = new FileReader();
      r.onload = () => ok(String(r.result).split(",", 2)[1] ?? "");
      r.onerror = () => fail(r.error);
      r.readAsDataURL(blob);
    });
  }

  async function sendPasted() {
    if (!pasted || sendingImage || keyChanged) return;
    if (secretMode) {
      error = "ภาพส่งเป็นข้อความลับไม่ได้ ปิดโหมดข้อความลับก่อน";
      return;
    }
    sendingImage = true;
    error = "";
    pinned = false;
    try {
      const r = await sendImage(await base64(pasted.blob), stamp());
      if (r) error = r;
      else dropPasted();
    } catch {
      error = "อ่านภาพไม่ได้";
    } finally {
      sendingImage = false;
      input?.focus();
    }
  }

  // Thumbnails: asked for once each, when the card scrolls into view.
  let thumbs = $state<Record<string, string | null>>({});
  function thumb(node: HTMLElement, id: string) {
    const io = new IntersectionObserver((es) => {
      if (!es.some((e) => e.isIntersecting) || id in thumbs) return;
      io.disconnect();
      thumbs[id] = null;
      call<string | null>("image_thumb", { id })
        .then((u) => (thumbs[id] = u ?? ""))
        .catch(() => (thumbs[id] = ""));
    });
    io.observe(node);
    return { destroy: () => io.disconnect() };
  }

  async function openImage(id: string) {
    try {
      await call("open_file", { id });
    } catch (e) {
      error = String(e);
    }
  }

  let draft = $state("");
  let error = $state("");
  let secretMode = $state(false);

  // The message being answered, until sent or dropped.
  let replyTo = $state<Message | null>(null);
  const byId = $derived(new Map(messages.map((m) => [m.id, m])));
  const canQuote = (m: Message) => !m.secret && !!m.body;

  // Pins (on this device only), newest first. Named `pins`: `pinned`
  // means the list is stuck to the bottom.
  const pins = $derived(
    messages.filter((m) => m.pinned_at && !m.unsent && !m.secret).sort((a, b) => (b.pinned_at ?? 0) - (a.pinned_at ?? 0)),
  );
  let pinAt = $state(0);
  const shownPin = $derived(pins.length ? pins[Math.min(pinAt, pins.length - 1)] : null);
  async function togglePin(m: Message, on: boolean) {
    error = "";
    const r = await pin(m.id, on);
    if (r) error = r;
    else if (on) pinAt = 0;
  }

  function startReply(m: Message) {
    if (!canQuote(m) || secretMode || keyChanged) return;
    stopEdit();
    replyTo = m;
    tick().then(() => input?.focus());
  }

  // Our "typing" to the contact: repeated every 3 s while we type, and a
  // stop once when the draft empties, is sent, turns secret, or the chat
  // changes. Never for secrets, offline people or a changed key.
  let typingTo: number | null = null;
  let typingAt = 0;
  function typed() {
    if (!draft.trim() || secretMode || offline || keyChanged || editing) return stopTyping();
    const now = Date.now();
    if (typingTo === contact.id && now - typingAt < 3000) return;
    if (typingTo !== null && typingTo !== contact.id) stopTyping();
    typingTo = contact.id;
    typingAt = now;
    call("typing", { contact: contact.id, typing: true }).catch(() => {});
  }
  function stopTyping() {
    if (typingTo === null) return;
    call("typing", { contact: typingTo, typing: false }).catch(() => {});
    typingTo = null;
    typingAt = 0;
  }
  $effect(() => () => stopTyping());

  // Editing and unsending our messages. The clock hides the buttons when
  // the 15 minutes are up.
  let now = $state(Date.now());
  $effect(() => {
    const t = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(t);
  });
  let editing = $state<Message | null>(null);
  // Muting this person: their banners stop, nothing else changes.
  let bellMenu = $state(false);
  const muted = $derived(isQuiet(contact.muted_until, now));
  async function setMute(until: number | null, forever = false) {
    const r = await mute(until, forever);
    if (r) error = r;
    now = Date.now();
  }
  let confirming = $state<string | null>(null);
  /** What was being typed before "แก้ไข", given back afterwards. */
  let kept = "";
  const notSent = (m: Message) => m.status === "queued" || m.status === "failed";
  const canEdit = (m: Message) =>
    m.outgoing && !m.secret && !m.unsent && !m.auto && !!m.body && !secretMode && !keyChanged && (notSent(m) || (m.editable_until ?? 0) > now);
  const canUnsend = (m: Message) => canEdit(m) && !notSent(m);

  function startEdit(m: Message) {
    if (!canEdit(m)) return;
    if (!editing) kept = draft;
    stopTyping();
    replyTo = null;
    confirming = null;
    editing = m;
    draft = m.body;
    error = "";
    tick().then(() => input?.focus());
  }

  function stopEdit() {
    if (!editing) return;
    editing = null;
    draft = kept;
    kept = "";
  }

  async function unsend(m: Message) {
    confirming = null;
    error = "";
    const r = await change(m.id, null);
    if (r) error = r;
    else if (editing?.id === m.id) stopEdit();
  }

  // Reactions: the six offered, and the message whose picker is open.
  const EMOJI = ["👍", "❤️", "😂", "😮", "😢", "🙏"];
  let picking = $state<string | null>(null);

  async function choose(m: Message, emoji: string | null) {
    const back = document.querySelector<HTMLElement>(`li[data-id="${m.id}"] .react`);
    picking = null;
    back?.focus();
    error = "";
    const r = await react(m.id, emoji);
    if (r) error = r;
  }

  function closePicker(e: KeyboardEvent) {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopPropagation();
    const id = picking;
    picking = null;
    document.querySelector<HTMLElement>(`li[data-id="${id}"] .react`)?.focus();
  }

  // A click anywhere but the picker or its button closes it.
  function outside(e: PointerEvent) {
    if (picking && !(e.target as Element | null)?.closest?.(".picker, .react")) picking = null;
  }

  // A secret answers nothing: secret mode drops the reply.
  $effect(() => {
    if (secretMode) untrack(() => ((replyTo = null), (picking = null), stopTyping()));
  });
  let list: HTMLElement | undefined = $state();
  let input: HTMLInputElement | undefined = $state();

  const keyChanged = $derived(contact.composer === "key_changed");
  const offline = $derived(contact.composer === "offline");
  const placeholder = $derived(
    keyChanged
      ? "ส่งไม่ได้จนกว่าจะยืนยันกุญแจใหม่"
      : offline
        ? "ออฟไลน์อยู่ ข้อความจะถูกส่งเมื่ออีกฝ่ายกลับมา"
        : secretMode
          ? "ข้อความลับ อ่านแล้วลบ"
          : "พิมพ์ข้อความ หรือลากไฟล์มาวาง",
  );

  $effect(() => {
    // Scroll to the newest message when the list grows or the chat changes,
    // unless the view is held at a message the person went looking for.
    void messages.length;
    void files.length;
    void contactId;
    tick().then(() => {
      if (!pinned) list?.scrollTo({ top: list.scrollHeight });
    });
  });

  // ----- going to a message ------------------------------------------------

  // Held at a message found by search: new messages do not pull the view
  // down until the person scrolls, sends or changes chat.
  let pinned = false;
  let flash = $state<string | null>(null);
  let flashTimer: ReturnType<typeof setTimeout> | undefined;

  function bringIntoView(id: string, highlight: boolean) {
    const el = list?.querySelector<HTMLElement>(`li[data-id="${CSS.escape(id)}"]`);
    if (!el) return;
    pinned = true;
    el.scrollIntoView({ block: "center" });
    if (!highlight) return;
    flash = id;
    clearTimeout(flashTimer);
    flashTimer = setTimeout(() => (flash = null), 2500);
  }

  // Wheel, touch and grabbing the scroll bar are the person moving the
  // list themselves.
  const unpin = () => (pinned = false);

  $effect(() => {
    const f = focus;
    if (f) untrack(() => tick().then(() => bringIntoView(f.id, true)));
  });

  // ----- find in this chat (Ctrl+F) -----------------------------------------

  let finding = $state(false);
  let findQ = $state("");
  let findInput: HTMLInputElement | undefined = $state();
  /** Ids of matching messages, newest first, and the query that found them. */
  let found = $state<{ q: string; ids: string[] } | null>(null);
  let findAt = $state(0);
  let findError = $state("");
  let findGeneration = 0;
  const foundSet = $derived(new Set(found?.ids ?? []));
  const currentHit = $derived(found?.ids[findAt] ?? null);

  function openFind() {
    finding = true;
    tick().then(() => {
      findInput?.focus();
      findInput?.select();
    });
  }

  function closeFind() {
    finding = false;
    findQ = "";
    found = null;
    findError = "";
    findGeneration++;
    input?.focus();
  }

  $effect(() => {
    const term = finding ? searchQuery(findQ) : null;
    const who = contactId;
    const mine = ++findGeneration;
    findError = "";
    if (!term) {
      found = null;
      return;
    }
    const t = setTimeout(() => {
      call<SearchHit[]>("search_messages", { query: term, contact: who })
        .then((h) => {
          if (mine !== findGeneration) return;
          const here = new Set(untrack(() => messages).map((m) => m.id));
          found = { q: term, ids: h.map((x) => x.id).filter((id) => here.has(id)) };
          findAt = 0;
          if (found.ids.length) tick().then(() => bringIntoView(found!.ids[0], false));
        })
        .catch((e) => {
          if (mine !== findGeneration) return;
          found = null;
          findError = `ค้นไม่ได้: ${e}`;
        });
    }, 150);
    return () => clearTimeout(t);
  });

  /** Enter goes to the older match, Shift+Enter to the newer one. */
  function step(older: boolean) {
    if (!found?.ids.length) return;
    findAt = Math.max(0, Math.min(found.ids.length - 1, findAt + (older ? 1 : -1)));
    bringIntoView(found.ids[findAt], false);
  }

  function findKey(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      step(!e.shiftKey);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeFind();
    }
  }

  function windowKey(e: KeyboardEvent) {
    if (modalOpen || !(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
    if (e.key.toLowerCase() !== "f") return;
    // The WebView's own find bar would only search what is on screen.
    e.preventDefault();
    openFind();
  }

  // Only a different person resets the composer: the contact object is
  // replaced whenever the list reloads (a message arrives, someone comes
  // online), and that must not wipe what is being typed.
  const contactId = $derived(contact.id);
  $effect(() => {
    void contactId;
    draft = "";
    error = "";
    secretMode = false;
    pinned = false;
    flash = null;
    replyTo = null;
    picking = null;
    editing = null;
    confirming = null;
    pinAt = 0;
    kept = "";
    untrack(() => {
      stopTyping();
      dropPasted();
      if (finding) {
        finding = false;
        findQ = "";
        found = null;
      }
    });
  });

  // Secrets are never queued: leave secret mode when the person goes offline.
  $effect(() => {
    if (offline) secretMode = false;
  });

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (pasted) return void sendPasted();
    if (editing) {
      error = "";
      const r = await change(editing.id, draft);
      if (r) error = r;
      else stopEdit();
      input?.focus();
      return;
    }
    const text = draft.trim();
    if (!text || keyChanged || (offline && secretMode)) return;
    error = "";
    pinned = false;
    const r = await (secretMode ? sendSecret(text) : send(text, replyTo?.id));
    if (r) error = r;
    else {
      draft = "";
      secretMode = false;
      replyTo = null;
      stopTyping();
    }
    input?.focus();
  }

  const statusText = { queued: "รอส่ง", sent: "ส่งแล้ว", delivered: "ถึงแล้ว", read: "อ่านแล้ว", failed: "ส่งไม่สำเร็จ" };
</script>

<svelte:window onkeydown={windowKey} onpointerdown={outside} />

<section class="chat" class:dropping data-drop-contact={contact.id} aria-label="ห้องแชทกับ {contact.name}">
  <header>
    <Avatar name={contact.name} avatar={contact.avatar} kp={contact.keyprint} state={contact.state} size={44} corner />
    <div class="who">
      <h2>{contact.name}</h2>
      {#if typing}
        <span class="sub typing" aria-hidden="true">กำลังพิมพ์…</span>
      {:else}
        <span class="mono sub">{contact.host ?? "ออฟไลน์"} · {contact.fingerprint.split(" ").slice(0, 3).join("·")}</span>
      {/if}
      <span class="sr" role="status">{typing ? `${contact.name} กำลังพิมพ์` : ""}</span>
    </div>
    <span class="anchor">
      <button
        type="button"
        class="icon bell"
        class:on={muted}
        aria-haspopup="menu"
        aria-expanded={bellMenu}
        aria-label="การแจ้งเตือนของ {contact.name}: {muted ? `ปิดเสียง${untilText(contact.muted_until ?? null, 'จนกว่าจะเปิดเอง', now)}` : 'เปิดอยู่'}"
        title={muted ? `ปิดเสียง${untilText(contact.muted_until ?? null, "จนกว่าจะเปิดเอง", now)}` : "ปิดเสียงคนนี้"}
        onclick={() => (bellMenu = !bellMenu)}>{muted ? "🔕" : "🔔"}</button>
      {#if bellMenu}
        <Menu
          label="การแจ้งเตือนของ {contact.name}"
          align="right"
          close={() => (bellMenu = false)}
          items={muted
            ? [{ label: "เปิดการแจ้งเตือน", run: () => setMute(null) }]
            : [
                { label: "ปิดเสียง 1 ชั่วโมง", run: () => setMute(Date.now() + HOUR) },
                { label: "ปิดเสียง 8 ชั่วโมง", run: () => setMute(Date.now() + 8 * HOUR) },
                { label: "ปิดเสียงจนกว่าจะเปิดเอง", run: () => setMute(null, true) },
              ]} />
      {/if}
    </span>
    <span class="state" style="color:{STATE[contact.state].color}">
      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z"></path></svg>
      {STATE[contact.state].long}
    </span>
  </header>

  {#if shownPin}
    {@const p = shownPin}
    <div class="pinbar" role="region" aria-label="ข้อความที่ปักหมุด">
      <span aria-hidden="true">📌</span>
      <button type="button" class="ptext" onclick={() => bringIntoView(p.id, true)} aria-label="ไปที่ข้อความที่ปักหมุด: {p.body}">
        <b>{p.outgoing ? "คุณ" : contact.name}</b>
        <span>{p.body}</span>
      </button>
      <span class="pcount">{Math.min(pinAt, pins.length - 1) + 1}/{pins.length}</span>
      {#if pins.length > 1}
        <button type="button" class="link" aria-label="หมุดถัดไป" onclick={() => (pinAt = (Math.min(pinAt, pins.length - 1) + 1) % pins.length)}>▾</button>
      {/if}
      <button type="button" class="link" aria-label="เลิกปักหมุดข้อความที่แสดงในแถบ" onclick={() => togglePin(p, false)}>เลิกปักหมุด</button>
    </div>
  {/if}
  {#if keyChanged}
    <div class="banner red" role="alert">
      <span><b>กุญแจของ {contact.name} เปลี่ยน</b> อาจลงแอปใหม่ หรือมีคนปลอมตัว หยุดส่งข้อความไว้ก่อนจนกว่าจะยืนยันใหม่</span>
      <button class="btn small redbtn" onclick={verify}>ตรวจสอบ</button>
    </div>
  {:else if contact.state !== "verified"}
    <div class="banner">
      <span>ข้อความเข้ารหัสแล้ว แต่ยังไม่ได้ยืนยันว่าเป็นตัวจริง เทียบรหัส 6 หลักกับอีกฝ่ายเพื่อยืนยัน</span>
      <button class="btn small primary" onclick={verify}>ยืนยันตัวตน</button>
    </div>
  {/if}
  {#if collisionName}
    <div class="banner red" role="note">
      <span>ชื่อนี้ซ้ำกับ <b>{collisionName}</b> ที่คุณยืนยันแล้ว แต่ใช้กุญแจคนละดอก ระวังคนปลอมตัว</span>
    </div>
  {/if}

  {#if finding}
    <div class="find" role="search" aria-label="ค้นในแชทนี้">
      <label for="find" class="sr">ค้นในแชทกับ {contact.name}</label>
      <input
        id="find"
        class="field"
        bind:this={findInput}
        bind:value={findQ}
        onkeydown={findKey}
        placeholder="ค้นในแชทนี้"
        autocomplete="off"
        maxlength="200"
      />
      <span class="count" role="status">
        {#if findError}{findError}{:else if found}{found.ids.length ? `${found.ids.length - findAt}/${found.ids.length}` : "ไม่พบ"}{/if}
      </span>
      <button type="button" class="icon" aria-label="ข้อความก่อนหน้า" disabled={!found || findAt >= found.ids.length - 1} onclick={() => step(true)}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M18 15l-6-6-6 6"></path></svg>
      </button>
      <button type="button" class="icon" aria-label="ข้อความถัดไป" disabled={!found || findAt <= 0} onclick={() => step(false)}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M6 9l6 6 6-6"></path></svg>
      </button>
      <button type="button" class="icon" aria-label="ปิดการค้น" onclick={closeFind}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18"></path></svg>
      </button>
    </div>
  {/if}

  <ol
    class="msgs"
    bind:this={list}
    aria-label="ข้อความ"
    aria-live="polite"
    onwheel={unpin}
    ontouchmove={unpin}
    onpointerdown={unpin}
  >
    {#each rows as r (r.m ? r.m.id : `f${r.f.id}`)}
      {#if r.f}
        {@const f = r.f}
        {@const l = transferLine(f)}
        <li class:me={f.outgoing}>
          <div class="file" style="--c:{l.color}">
            {#if f.image}
              {#if thumbs[f.id]}
                <button type="button" class="shot" onclick={() => openImage(f.id)} aria-label="เปิดภาพ {f.name}">
                  <img src={thumbs[f.id]} alt={f.name} />
                </button>
              {:else}
                <div class="shot none" use:thumb={f.id}>{thumbs[f.id] === "" ? "ไม่พบไฟล์" : "…"}</div>
              {/if}
            {/if}
            <div class="frow">
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M14 3H6a2 2 0 00-2 2v14a2 2 0 002 2h12a2 2 0 002-2V9z"></path><path d="M14 3v6h6"></path></svg>
              <span class="fname">{f.name}</span>
              <span class="fsize">{f.files && f.files > 1 ? `${f.files} ไฟล์ · ` : ""}{size(f.total)}</span>
            </div>
            <span class="fstate">{l.text}</span>
            {#if f.status === "active" || f.status === "paused"}
              <div class="bar" aria-hidden="true"><span style="width:{l.pct}%"></span></div>
            {/if}
            {#if !f.outgoing && f.status === "offered"}
              <div class="fbtns">
                <button type="button" class="btn small primary" onclick={() => fileAction(f.id, "accept")}>รับไฟล์</button>
                <button type="button" class="btn small" onclick={() => fileAction(f.id, "reject")}>ปฏิเสธ</button>
              </div>
            {:else if f.outbox && f.status === "queued"}
              <div class="fbtns">
                <button type="button" class="link" aria-label="ยกเลิกไฟล์ที่รอส่ง {f.name}" onclick={() => cancelFile(f.id)}>ยกเลิก</button>
              </div>
            {:else if f.status === "done" && !f.outbox}
              <div class="fbtns">
                <button type="button" class="link" aria-label="ส่งต่อไฟล์ {f.name}" onclick={() => forward({ kind: "file", id: f.id, name: f.name, total: f.total })}>ส่งต่อ</button>
              </div>
            {/if}
          </div>
          {#if f.created_at}<span class="meta">{time(f.created_at)}</span>{/if}
        </li>
      {:else}
      {@const m = r.m}
      <li class:me={m.outgoing} class:flash={flash === m.id} class:picking={picking === m.id} data-id={m.id}>
        {#if m.secret && !m.outgoing}
          <SecretCard id={m.id} from={contact.name} gone={m.status === "read"} />
        {:else if m.secret}
          <div class="bubble secret">
            🔒 ข้อความลับ · {m.status === "read" ? "เปิดอ่านแล้ว ลบจากทั้งสองเครื่อง" : "รอเปิดอ่าน"}
          </div>
        {:else if m.unsent}
          <div class="bubble unsent">{m.outgoing ? "คุณยกเลิกการส่งข้อความนี้" : `${contact.name} ยกเลิกการส่งข้อความนี้`}</div>
          <span class="meta" class:bad={m.change === "refused"}>
            {time(m.created_at)}{#if m.change === "pending"} · รอส่งการยกเลิก{:else if m.change === "refused"} · อีกฝ่ายใช้แอปรุ่นเก่า ยังเห็นข้อความเดิม{/if}
          </span>
        {:else}
          {#if m.reply}
            {@const o = byId.get(m.reply.id)}
            {#if m.reply.text === "" || o?.unsent}
              <div class="quote gone">
                <span class="qnote">ข้อความเดิมถูกยกเลิกแล้ว</span>
              </div>
            {:else if o && canQuote(o)}
              <button type="button" class="quote" onclick={() => bringIntoView(o.id, true)} aria-label="ตอบกลับ {o.outgoing ? 'ข้อความของคุณ' : contact.name}: {o.body} (กดเพื่อไปที่ข้อความนั้น)">
                <b>{o.outgoing ? "คุณ" : contact.name}</b>
                <span class="qtext">{o.body}</span>
              </button>
            {:else}
              <div class="quote gone">
                <b>{m.reply.mine ? "คุณ" : contact.name}</b>
                <span class="qtext">{m.reply.text}</span>
                <span class="qnote">ข้อความเดิมไม่อยู่ในเครื่องนี้แล้ว</span>
              </div>
            {/if}
          {/if}
          <!-- One line: the bubble keeps white space (pre-wrap). -->
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div class="bubble" class:waiting={m.status === "queued"} oncontextmenu={(e) => { if (canQuote(m) && !secretMode && !keyChanged) { e.preventDefault(); startReply(m); } }}>{#if found && foundSet.has(m.id)}{#each markParts(m.body, found.q) as p, i (i)}{#if p.hit}<mark class:current={currentHit === m.id}>{p.text}</mark>{:else}{p.text}{/if}{/each}{:else}{m.body}{/if}</div>
          <span class="meta" class:bad={m.outgoing && m.status === "failed"}>
            {#if m.outgoing && m.status === "queued"}
              <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" aria-hidden="true"><circle cx="12" cy="12" r="9"></circle><path d="M12 7v5l3 2"></path></svg>
            {/if}
            {#if m.auto}<span class="auto">ตอบกลับอัตโนมัติ ·</span>{/if}
            {time(m.created_at)}{m.outgoing ? ` · ${statusText[m.status]}` : ""}
            {#if m.edited}<span class="edited">· แก้ไขแล้ว</span>{/if}
            {#if m.pinned_at}<span class="pinmark" title="ปักหมุดไว้">📌<span class="sr">ปักหมุดไว้</span></span>{/if}
            {#if m.change === "pending"}<span>· รอส่งการแก้ไข</span>{:else if m.change === "refused"}<span class="refused">· อีกฝ่ายใช้แอปรุ่นเก่า ยังเห็นข้อความเดิม</span>{/if}
            {#if canQuote(m)}
              {#if m.pinned_at}
                <button type="button" class="link reply" aria-label="เลิกปักหมุดข้อความนี้" onclick={() => togglePin(m, false)}>เลิกปักหมุด</button>
              {:else}
                <button type="button" class="link reply" aria-label="ปักหมุดข้อความนี้" onclick={() => togglePin(m, true)}>ปักหมุด</button>
              {/if}
            {/if}
            {#if canQuote(m) && !secretMode && !keyChanged}
              <button type="button" class="link reply" aria-label="ตอบกลับข้อความนี้" onclick={() => startReply(m)}>ตอบกลับ</button>
              <button type="button" class="link reply" aria-label="ส่งต่อข้อความนี้" onclick={() => forward({ kind: "text", body: m.body })}>ส่งต่อ</button>
              <button
                type="button"
                class="link reply react"
                aria-label="แสดงความรู้สึกต่อข้อความนี้"
                aria-expanded={picking === m.id}
                onclick={() => (picking = picking === m.id ? null : m.id)}>แสดงความรู้สึก</button>
            {/if}
            {#if canEdit(m) && confirming !== m.id}
              <button type="button" class="link reply" aria-label="แก้ไขข้อความนี้" onclick={() => startEdit(m)}>แก้ไข</button>
            {/if}
            {#if canUnsend(m)}
              {#if confirming === m.id}
                <!-- svelte-ignore a11y_no_static_element_interactions -->
                <span class="confirm" onkeydown={(e) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); confirming = null; } }}>
                  ยกเลิกการส่งทั้งสองเครื่อง?
                  <button type="button" class="link danger" onclick={() => unsend(m)}>ยืนยันยกเลิกการส่ง</button>
                  <button type="button" class="link" onclick={() => (confirming = null)}>ไม่</button>
                </span>
              {:else}
                <button type="button" class="link reply" aria-label="ยกเลิกการส่งข้อความนี้" onclick={() => { confirming = m.id; tick().then(() => document.querySelector<HTMLElement>(`li[data-id="${m.id}"] .confirm .danger`)?.focus()); }}>ยกเลิกการส่ง</button>
              {/if}
            {/if}
            {#if m.outgoing && m.status === "queued"}
              <button type="button" class="link" aria-label="ยกเลิกข้อความที่รอส่ง" onclick={() => cancel(m.id)}>ยกเลิก</button>
            {:else if m.outgoing && m.status === "failed"}
              <button type="button" class="link" aria-label="ส่งข้อความนี้ใหม่" onclick={() => retry(m.id)}>ส่งใหม่</button>
            {/if}
          </span>
          {#if picking === m.id}
            <!-- Esc anywhere in the group closes it. -->
            <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
            <div class="picker" role="group" aria-label="เลือกความรู้สึก" onkeydown={closePicker}>
              {#each EMOJI as e (e)}
                {@const on = m.reactions?.mine === e}
                <button type="button" aria-pressed={on} aria-label={e} onclick={() => choose(m, on ? null : e)}>{e}</button>
              {/each}
            </div>
          {/if}
          {#if m.reactions?.mine || m.reactions?.theirs}
            <div class="chips">
              {#if m.reactions.mine}
                <button type="button" class="chip mine" aria-label="ความรู้สึกของคุณ {m.reactions.mine} กดเพื่อเอาออก" onclick={() => choose(m, null)}>{m.reactions.mine} คุณ</button>
              {/if}
              {#if m.reactions.theirs}
                <span class="chip">{m.reactions.theirs} {contact.name}</span>
              {/if}
            </div>
          {/if}
        {/if}
      </li>
      {/if}
    {:else}
      <li class="empty">ยังไม่มีข้อความ เริ่มคุยได้เลย ข้อความเข้ารหัสระหว่างเครื่องต่อเครื่อง</li>
    {/each}
  </ol>

  {#if dropping}
    <div class="dropzone" aria-hidden="true">ปล่อยเพื่อส่งไฟล์ให้ {contact.name}</div>
  {/if}

  {#if pasted}
    <div class="pasted" role="group" aria-label="ภาพที่วาง">
      <img src={pasted.url} alt="ภาพที่วาง" />
      <div class="col">
        <b>ส่งภาพนี้ให้ {contact.name}?</b>
        <span class="muted small">{pasted.w ? `${pasted.w}×${pasted.h} · ` : ""}{size(pasted.blob.size)} · Enter เพื่อส่ง · Esc เพื่อยกเลิก</span>
      </div>
      <button type="button" class="btn small primary" disabled={sendingImage || keyChanged} onclick={sendPasted}>{sendingImage ? "กำลังส่ง…" : "ส่งภาพ"}</button>
      <button type="button" class="btn small" onclick={() => { dropPasted(); input?.focus(); }}>ยกเลิก</button>
    </div>
  {/if}

  {#if editing}
    <div class="replying" role="group" aria-label="กำลังแก้ไขข้อความ">
      <span class="qtext one"><b>กำลังแก้ไขข้อความ</b> Enter เพื่อบันทึก · Esc เพื่อยกเลิก</span>
      <button type="button" class="link" aria-label="ยกเลิกการแก้ไข" onclick={() => { stopEdit(); input?.focus(); }}>✕</button>
    </div>
  {/if}
  {#if replyTo}
    <div class="replying" role="group" aria-label="กำลังตอบกลับ">
      <span class="qtext one"><b>ตอบกลับ {replyTo.outgoing ? "ข้อความของคุณ" : contact.name}:</b> {replyTo.body}</span>
      <button type="button" class="link" aria-label="ยกเลิกการตอบกลับ" onclick={() => { replyTo = null; input?.focus(); }}>✕</button>
    </div>
  {/if}

  <form class="composer" onsubmit={submit}>
    <button type="button" class="icon" aria-label="แนบไฟล์" onclick={attach} disabled={keyChanged}>
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M21 11l-8.5 8.5a5 5 0 01-7-7L14 4a3.5 3.5 0 015 5l-8.5 8.5a2 2 0 01-3-3L15 7"></path></svg>
    </button>
    <label for="msg" class="sr">ข้อความ</label>
    <input
      id="msg"
      bind:this={input}
      bind:value={draft}
      oninput={typed}
      class="field"
      class:secretfield={secretMode}
      disabled={keyChanged}
      {placeholder}
      maxlength="32768"
      autocomplete="off"
      onpaste={onPaste}
      onkeydown={(e) => {
        if (e.key === "Escape" && pasted) {
          e.preventDefault();
          e.stopPropagation();
          dropPasted();
        } else if (e.key === "Escape" && editing) {
          e.preventDefault();
          e.stopPropagation();
          stopEdit();
        } else if (e.key === "Escape" && replyTo) {
          e.preventDefault();
          e.stopPropagation();
          replyTo = null;
        }
      }}
    />
    <button
      type="button"
      class="icon lock"
      class:on={secretMode}
      aria-label="ข้อความลับ อ่านแล้วลบ"
      aria-pressed={secretMode}
      disabled={keyChanged || offline || !!editing}
      title={offline ? "ข้อความลับส่งได้เฉพาะตอนอีกฝ่ายออนไลน์" : undefined}
      onclick={() => (secretMode = !secretMode)}
    >
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="5" y="11" width="14" height="10" rx="2"></rect><path d="M8 11V8a4 4 0 018 0v3"></path></svg>
    </button>
    <button type="submit" class="btn primary send" disabled={keyChanged || (!editing && !draft.trim() && !pasted)}>{editing ? "บันทึก" : "ส่ง"}</button>
  </form>
  {#if error}<p class="err pad" role="alert">{error}</p>{/if}
</section>

<style>
  .file {
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-width: min(360px, 80%);
    padding: 10px 12px;
    border: 1px solid var(--line3);
    border-left: 3px solid var(--c);
    border-radius: 12px;
    background: var(--card);
  }
  .me .file {
    align-self: flex-end;
  }
  .frow {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .fname {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 500;
  }
  .fsize,
  .fstate {
    font-size: 12px;
    color: var(--muted);
  }
  .fstate {
    color: var(--c);
  }
  .bar {
    height: 4px;
    border-radius: 2px;
    background: var(--line3);
    overflow: hidden;
  }
  .bar span {
    display: block;
    height: 100%;
    background: var(--c);
  }
  .fbtns {
    display: flex;
    gap: 8px;
  }
  .shot {
    display: block;
    padding: 0;
    border: 0;
    border-radius: 8px;
    overflow: hidden;
    background: none;
    cursor: zoom-in;
  }
  .shot img {
    display: block;
    max-width: 100%;
    max-height: 240px;
  }
  .shot.none {
    display: grid;
    place-items: center;
    height: 72px;
    background: var(--line);
    color: var(--muted);
    font-size: 12px;
    cursor: default;
  }
  .pasted {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 0 24px;
    padding: 10px 12px;
    border: 1px solid var(--accent-dim);
    border-radius: 12px;
    background: var(--card);
  }
  .pasted img {
    width: 72px;
    height: 48px;
    object-fit: cover;
    border-radius: 6px;
  }
  .small {
    font-size: 12px;
  }
  .pasted .col {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .chat {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 12px;
    padding: 14px 24px;
    border-bottom: 1px solid var(--line);
  }
  .who {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  h2 {
    margin: 0;
    font-size: 16px;
    font-weight: 600;
  }
  .typing {
    color: var(--accent);
    font-style: italic;
  }
  .sub {
    font-size: 12px;
    color: var(--muted);
  }
  .anchor {
    position: relative;
    margin-left: auto;
  }
  .pinbar {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 8px 24px 0;
    padding: 6px 12px;
    border: 1px solid var(--line2);
    border-radius: 8px;
    background: var(--card);
    font-size: 13px;
  }
  .ptext {
    flex: 1;
    min-width: 0;
    display: flex;
    gap: 6px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--text);
    text-align: left;
    font: inherit;
  }
  .ptext span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pcount {
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .pinmark {
    margin-left: 2px;
  }
  .icon.bell {
    width: 36px;
    height: 36px;
    font-size: 16px;
    opacity: 0.6;
  }
  .bell.on,
  .bell:hover {
    opacity: 1;
  }
  .state {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
  }
  .banner {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 12px;
    margin: 16px 24px 0;
    padding: 12px 16px;
    border: 1px solid var(--line3);
    border-radius: 12px;
    background: var(--card);
    color: var(--soft);
  }
  .banner span {
    flex: 1 1 260px;
    line-height: 1.5;
  }
  .banner.red {
    border-color: var(--danger);
    background: #2a1416;
    color: #ffd9d4;
  }
  .redbtn {
    border: 0;
    background: var(--danger);
    color: #1a0b0c;
    font-weight: 600;
  }
  .msgs {
    list-style: none;
    margin: 0;
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 20px 24px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .msgs li {
    align-self: flex-start;
    max-width: 70%;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .msgs li.me {
    align-self: flex-end;
    align-items: flex-end;
  }
  .bubble {
    padding: 10px 14px;
    border-radius: 14px;
    background: var(--raised);
    line-height: 1.5;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .me .bubble {
    background: var(--accent);
    color: var(--bg);
  }
  .me .bubble mark:not(.current) {
    background: var(--bg);
    color: var(--accent);
  }
  .auto {
    color: var(--warn);
  }
  /* Shown on pointing at or moving into the message, but always there for
     the keyboard and screen readers. */
  .reply {
    opacity: 0;
  }
  .msgs li:hover .reply,
  .msgs li:focus-within .reply,
  .msgs li.picking .reply {
    opacity: 1;
  }
  .bubble.unsent,
  .me .bubble.unsent {
    background: none;
    border: 1px dashed var(--line2);
    color: var(--muted);
    font-style: italic;
  }
  .edited {
    font-style: italic;
  }
  .refused {
    color: var(--warn);
  }
  .confirm {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    color: var(--soft);
  }
  .link.danger {
    color: var(--danger);
  }
  .picker {
    display: flex;
    gap: 2px;
    padding: 4px;
    border: 1px solid var(--line2);
    border-radius: 999px;
    background: var(--card);
  }
  .picker button {
    width: 34px;
    height: 34px;
    border: 0;
    border-radius: 50%;
    background: none;
    font-size: 18px;
    cursor: pointer;
  }
  .picker button:hover,
  .picker button[aria-pressed="true"] {
    background: var(--raised);
  }
  .picker button[aria-pressed="true"] {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .picker button:focus-visible,
  .chip.mine:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 8px;
    border: 1px solid var(--line2);
    border-radius: 999px;
    background: var(--card);
    color: var(--soft);
    font: inherit;
    font-size: 12px;
  }
  .chip.mine {
    border-color: var(--accent);
    color: var(--text, inherit);
    cursor: pointer;
  }
  .quote {
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-width: 100%;
    padding: 6px 10px;
    border: 0;
    border-left: 3px solid var(--accent);
    border-radius: 8px;
    background: var(--card);
    color: var(--soft);
    font: inherit;
    font-size: 12px;
    text-align: left;
  }
  button.quote {
    cursor: pointer;
  }
  button.quote:hover {
    background: var(--raised);
  }
  .quote.gone {
    border-left-color: var(--line3);
  }
  .quote b {
    color: var(--text);
  }
  .qtext {
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    overflow-wrap: anywhere;
  }
  .qtext.one {
    -webkit-line-clamp: 1;
    line-clamp: 1;
    flex: 1;
    min-width: 0;
  }
  .qnote {
    color: var(--muted);
    font-style: italic;
  }
  .replying {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 24px;
    padding: 8px 12px;
    border-left: 3px solid var(--accent);
    border-radius: 8px;
    background: var(--card);
    font-size: 13px;
  }
  .flash .bubble {
    outline: 2px solid var(--warn);
    outline-offset: 2px;
  }
  .find {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 16px;
    border-bottom: 1px solid var(--line);
  }
  .find .field {
    height: 36px;
    flex: 1;
  }
  .find .icon {
    width: 36px;
    height: 36px;
  }
  .count {
    min-width: 56px;
    font-size: 12px;
    color: var(--muted);
    text-align: center;
  }
  .me .bubble.waiting {
    opacity: 0.6;
  }
  .meta {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .meta.bad {
    color: var(--danger);
  }
  .link {
    background: none;
    border: 0;
    padding: 0 2px;
    margin-left: 4px;
    font: inherit;
    color: var(--accent);
    text-decoration: underline;
    cursor: pointer;
  }
  .link:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
    border-radius: 3px;
  }
  .bubble.secret,
  .me .bubble.secret {
    background: #221b0e;
    color: #e8cf9a;
    border: 1px solid #5a4a2a;
  }
  .meta {
    font-size: 11px;
    color: var(--muted);
  }
  .empty {
    color: var(--muted);
    font-size: 13px;
    max-width: none !important;
  }
  .composer {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 14px 24px;
    border-top: 1px solid var(--line);
  }
  .composer .field {
    flex: 1;
    min-width: 0;
    background: var(--panel);
  }
  .secretfield {
    border-color: var(--warn) !important;
  }
  .icon {
    width: 44px;
    height: 44px;
    flex: none;
    border-radius: 10px;
    border: 1px solid var(--line2);
    background: var(--field);
    color: var(--muted);
    display: grid;
    place-items: center;
  }
  .lock {
    color: var(--warn);
  }
  .lock.on {
    background: var(--warn);
    color: #1a1305;
  }
  .send {
    height: 44px;
  }
  .pad {
    margin: 0 24px 12px;
  }
  .dropping {
    outline: 2px dashed var(--accent);
    outline-offset: -8px;
  }
  .dropzone {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    background: rgba(11, 14, 19, 0.75);
    color: var(--accent);
    font-weight: 600;
    font-size: 16px;
    pointer-events: none;
  }
</style>

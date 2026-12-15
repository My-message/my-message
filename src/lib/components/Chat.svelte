<script lang="ts">
  import { tick } from "svelte";
  import type { Contact, Message } from "../api";
  import { STATE, time } from "../util";
  import Avatar from "./Avatar.svelte";
  import SecretCard from "./SecretCard.svelte";

  let {
    contact,
    messages,
    collisionName = null,
    dropping = false,
    send,
    sendSecret,
    attach,
    verify,
    cancel,
    retry,
  }: {
    contact: Contact;
    messages: Message[];
    /** Name of the verified contact this one shares a name with. */
    collisionName?: string | null;
    dropping?: boolean;
    send: (text: string) => Promise<string | null>;
    sendSecret: (text: string) => Promise<string | null>;
    attach: () => void;
    verify: () => void;
    /** Cancel a message still waiting to be sent. */
    cancel: (id: string) => void;
    /** Put a failed message back in the queue. */
    retry: (id: string) => void;
  } = $props();

  let draft = $state("");
  let error = $state("");
  let secretMode = $state(false);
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
    // Scroll to the newest message when the list grows or the chat changes.
    void messages.length;
    void contact.id;
    tick().then(() => list?.scrollTo({ top: list.scrollHeight }));
  });

  $effect(() => {
    void contact.id;
    draft = "";
    error = "";
    secretMode = false;
  });

  // Secrets are never queued: leave secret mode when the person goes offline.
  $effect(() => {
    if (offline) secretMode = false;
  });

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    const text = draft.trim();
    if (!text || keyChanged || (offline && secretMode)) return;
    error = "";
    const r = await (secretMode ? sendSecret(text) : send(text));
    if (r) error = r;
    else {
      draft = "";
      secretMode = false;
    }
    input?.focus();
  }

  const statusText = { queued: "รอส่ง", sent: "ส่งแล้ว", delivered: "ถึงแล้ว", read: "อ่านแล้ว", failed: "ส่งไม่สำเร็จ" };
</script>

<section class="chat" class:dropping data-drop-contact={contact.id} aria-label="ห้องแชทกับ {contact.name}">
  <header>
    <Avatar name={contact.name} avatar={contact.avatar} kp={contact.keyprint} state={contact.state} size={44} corner />
    <div class="who">
      <h2>{contact.name}</h2>
      <span class="mono sub">{contact.host ?? "ออฟไลน์"} · {contact.fingerprint.split(" ").slice(0, 3).join("·")}</span>
    </div>
    <span class="state" style="color:{STATE[contact.state].color}">
      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z"></path></svg>
      {STATE[contact.state].long}
    </span>
  </header>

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

  <ol class="msgs" bind:this={list} aria-label="ข้อความ" aria-live="polite">
    {#each messages as m (m.id)}
      <li class:me={m.outgoing}>
        {#if m.secret && !m.outgoing}
          <SecretCard id={m.id} from={contact.name} gone={m.status === "read"} />
        {:else if m.secret}
          <div class="bubble secret">
            🔒 ข้อความลับ · {m.status === "read" ? "เปิดอ่านแล้ว ลบจากทั้งสองเครื่อง" : "รอเปิดอ่าน"}
          </div>
        {:else}
          <div class="bubble" class:waiting={m.status === "queued"}>{m.body}</div>
          <span class="meta" class:bad={m.outgoing && m.status === "failed"}>
            {#if m.outgoing && m.status === "queued"}
              <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" aria-hidden="true"><circle cx="12" cy="12" r="9"></circle><path d="M12 7v5l3 2"></path></svg>
            {/if}
            {time(m.created_at)}{m.outgoing ? ` · ${statusText[m.status]}` : ""}
            {#if m.outgoing && m.status === "queued"}
              <button type="button" class="link" aria-label="ยกเลิกข้อความที่รอส่ง" onclick={() => cancel(m.id)}>ยกเลิก</button>
            {:else if m.outgoing && m.status === "failed"}
              <button type="button" class="link" aria-label="ส่งข้อความนี้ใหม่" onclick={() => retry(m.id)}>ส่งใหม่</button>
            {/if}
          </span>
        {/if}
      </li>
    {:else}
      <li class="empty">ยังไม่มีข้อความ เริ่มคุยได้เลย ข้อความเข้ารหัสระหว่างเครื่องต่อเครื่อง</li>
    {/each}
  </ol>

  {#if dropping}
    <div class="dropzone" aria-hidden="true">ปล่อยเพื่อส่งไฟล์ให้ {contact.name}</div>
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
      class="field"
      class:secretfield={secretMode}
      disabled={keyChanged}
      {placeholder}
      maxlength="32768"
      autocomplete="off"
    />
    <button
      type="button"
      class="icon lock"
      class:on={secretMode}
      aria-label="ข้อความลับ อ่านแล้วลบ"
      aria-pressed={secretMode}
      disabled={keyChanged || offline}
      title={offline ? "ข้อความลับส่งได้เฉพาะตอนอีกฝ่ายออนไลน์" : undefined}
      onclick={() => (secretMode = !secretMode)}
    >
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="5" y="11" width="14" height="10" rx="2"></rect><path d="M8 11V8a4 4 0 018 0v3"></path></svg>
    </button>
    <button type="submit" class="btn primary send" disabled={keyChanged || !draft.trim()}>ส่ง</button>
  </form>
  {#if error}<p class="err pad" role="alert">{error}</p>{/if}
</section>

<style>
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
  .sub {
    font-size: 12px;
    color: var(--muted);
  }
  .state {
    margin-left: auto;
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

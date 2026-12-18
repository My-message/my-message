<script lang="ts" module></script>

<script lang="ts">
  // Forward a message or a file from a chat to one or more people. Each gets
  // it as an ordinary message (or file offer) from us, in their own chat.
  import { call, why, type Contact, type Message } from "../api";
  import Avatar from "./Avatar.svelte";
  import { PRESENCE, matches, size, summarize, type Outcome } from "../util";

  export type Forwarding = { kind: "text"; body: string } | { kind: "file"; id: string; name: string; total: number };

  let {
    what,
    contacts,
    sent,
    close,
  }: {
    what: Forwarding;
    contacts: Contact[];
    /** Messages that went into chats, and the summary to show. */
    sent: (messages: Message[], summary: string) => void;
    close: () => void;
  } = $props();

  const MAX = 100;
  // svelte-ignore state_referenced_locally
  let text = $state(what.kind === "text" ? what.body : "");
  let q = $state("");
  let chosen = $state<number[]>([]);
  let busy = $state(false);
  let errors = $state<{ name: string; error: string }[]>([]);
  let search: HTMLInputElement | undefined = $state();

  $effect(() => {
    const t = setTimeout(() => search?.focus(), 0);
    return () => clearTimeout(t);
  });

  const title = $derived(what.kind === "text" ? "ส่งต่อข้อความ" : "ส่งต่อไฟล์");
  const shown = $derived(contacts.filter((c) => matches(c, q)));
  const canSend = $derived(!busy && chosen.length > 0 && (what.kind === "file" || text.trim() !== ""));
  const nameOf = (id: number) => contacts.find((c) => c.id === id)?.name ?? "?";

  function toggle(c: Contact) {
    if (c.state === "key_changed") return;
    if (chosen.includes(c.id)) chosen = chosen.filter((id) => id !== c.id);
    else if (chosen.length < MAX) chosen = [...chosen, c.id];
  }

  async function send(e: SubmitEvent) {
    e.preventDefault();
    if (!canSend) return;
    busy = true;
    errors = [];
    const to = [...chosen];
    try {
      const results =
        what.kind === "text"
          ? await call<Outcome[]>("send_text_many", { contacts: to, body: text.trim() })
          : await call<Outcome[]>("forward_file", { id: what.id, contacts: to });
      const { text: summary, failed } = summarize(results, to.length);
      sent(results.filter((r) => r.ok && r.message).map((r) => r.message!), summary);
      if (!failed.size) return close();
      // Keep only the people it could not reach, to try again.
      errors = [...failed].map(([id, error]) => ({ name: nameOf(id), error }));
      chosen = [...failed.keys()];
    } catch (err) {
      errors = [{ name: "ทุกคน", error: why(err) }];
    } finally {
      busy = false;
    }
  }
</script>

<form class="fw" onsubmit={send}>
  <div class="top">
    <h1>{title}</h1>
    <button type="button" class="btn small" onclick={close} aria-label="ปิดหน้าต่าง{title}">ปิด</button>
  </div>
  <p class="muted small">แต่ละคนได้รับเป็นของคุณในแชทของตัวเอง ไม่บอกว่าเดิมมาจากใคร คนที่ออฟไลน์จะได้เมื่อกลับมา</p>

  {#if what.kind === "text"}
    <label class="sr" for="fw-text">ข้อความที่จะส่งต่อ</label>
    <textarea
      id="fw-text"
      bind:value={text}
      rows="3"
      onkeydown={(e) => {
        if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
          e.preventDefault();
          e.currentTarget.form?.requestSubmit();
        }
      }}
    ></textarea>
  {:else}
    <p class="file">📎 <b>{what.name}</b> <span class="muted">· {size(what.total)}</span></p>
  {/if}

  <label class="sr" for="fw-q">ค้นหาชื่อ</label>
  <input id="fw-q" type="search" placeholder="ค้นหาชื่อ" bind:this={search} bind:value={q} />

  <ul class="people" aria-label="เลือกคนที่จะส่งต่อให้">
    {#each shown as c (c.id)}
      {@const on = chosen.includes(c.id)}
      <li>
        <button type="button" aria-pressed={on} disabled={c.state === "key_changed"} onclick={() => toggle(c)}>
          <span class="check" aria-hidden="true">{on ? "✓" : ""}</span>
          <Avatar name={c.name} avatar={c.avatar} kp={c.keyprint} state={c.state} size={28} />
          <span class="name">{c.name}</span>
          <span class="muted small">{c.state === "key_changed" ? "กุญแจเปลี่ยน ยืนยันใหม่ก่อน" : c.composer === "enabled" ? PRESENCE[c.presence] : "ออฟไลน์ · รอส่ง"}</span>
        </button>
      </li>
    {:else}
      <li class="muted small none">ไม่พบชื่อนี้</li>
    {/each}
  </ul>

  {#if errors.length}
    <div class="err" role="alert">
      {#each errors as e}
        <p><b>{e.name}</b>: {e.error}</p>
      {/each}
    </div>
  {/if}

  <div class="row">
    <span class="muted small" aria-live="polite">เลือก {chosen.length} คน</span>
    <span class="grow"></span>
    <button type="submit" class="btn primary" disabled={!canSend}>
      {busy ? "กำลังส่ง…" : chosen.length ? `ส่งต่อ (${chosen.length} คน)` : "ส่งต่อ"}
    </button>
  </div>
</form>

<style>
  .fw {
    padding: 24px 28px 28px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  h1 {
    margin: 0;
    font-size: 18px;
  }
  p {
    margin: 0;
  }
  .file {
    padding: 10px 12px;
    border: 1px solid var(--line3);
    border-radius: 8px;
    overflow-wrap: anywhere;
  }
  .people {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: 260px;
    overflow: auto;
    border: 1px solid var(--line2);
    border-radius: 8px;
  }
  .people button {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 6px 10px;
    border: 0;
    background: none;
    color: var(--text);
    text-align: left;
  }
  .people button:hover:not(:disabled),
  .people button:focus-visible {
    background: var(--card);
  }
  .people button:disabled {
    opacity: 0.5;
  }
  .people .name {
    flex: 1;
    min-width: 0;
  }
  .check {
    width: 18px;
    height: 18px;
    flex: none;
    display: grid;
    place-items: center;
    border: 1px solid var(--line3);
    border-radius: 4px;
    color: var(--accent);
    font-size: 12px;
  }
  [aria-pressed="true"] .check {
    border-color: var(--accent);
  }
  .none {
    padding: 10px;
  }
  textarea,
  input {
    padding: 10px 12px;
    border-radius: 10px;
    border: 1px solid var(--line3);
    background: var(--raised);
    color: var(--text);
    font: inherit;
    line-height: 1.5;
  }
  textarea {
    resize: vertical;
  }
  .err {
    padding: 8px 12px;
    border: 1px solid var(--danger);
    border-radius: 8px;
    font-size: 13px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .grow {
    flex: 1;
  }
</style>

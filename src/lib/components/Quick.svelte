<script lang="ts">
  // The small always-on-top window opened with Ctrl+Shift+Space: reply to
  // whoever wrote last without bringing up the main window.
  import { call, on, why, type Contact, type Message } from "../api";
  import { time } from "../util";
  import Avatar from "./Avatar.svelte";

  let target = $state<{ contact: Contact; last: Message | null } | null>(null);
  let locked = $state(false);
  let text = $state("");
  let error = $state("");
  let sent = $state(false);
  let input: HTMLInputElement | undefined = $state();

  async function load() {
    error = "";
    sent = false;
    const r = await call<any>("quick_target").catch((e) => ((error = why(e)), null));
    locked = !!r?.locked;
    target = r && !r.locked ? r : null;
    queueMicrotask(() => input?.focus());
  }
  $effect(() => {
    load();
    const offs = [on("quick-open", load), on("core", (p: any) => p.kind === "message" && load())];
    const esc = (e: KeyboardEvent) => e.key === "Escape" && hide();
    addEventListener("keydown", esc);
    return () => {
      offs.forEach((o) => o.then((f) => f()));
      removeEventListener("keydown", esc);
    };
  });

  const hide = () => call("show_window", { label: "quick", show: false });

  async function send(e: SubmitEvent) {
    e.preventDefault();
    if (!target || !text.trim()) return;
    try {
      await call("send_text", { contact: target.contact.id, body: text.trim() });
      await call("mark_read", { contact: target.contact.id }).catch(() => {});
      text = "";
      sent = true;
      setTimeout(hide, 600);
    } catch (e) {
      error = why(e);
    }
  }
</script>

<main class="q" data-tauri-drag-region>
  {#if locked}
    <p class="muted">แอปล็อกอยู่ เปิดหน้าหลักเพื่อปลดล็อก</p>
    <button class="btn small" onclick={() => call("show_window", { label: "main", show: true })}>เปิดหน้าหลัก</button>
  {:else if !target}
    <p class="muted">ยังไม่มีข้อความเข้ามาให้ตอบ</p>
    <button class="btn small" onclick={hide}>ปิด (Esc)</button>
  {:else}
    {@const c = target.contact}
    <div class="head" data-tauri-drag-region>
      <Avatar name={c.name} avatar={c.avatar} kp={c.keyprint} state={c.state} size={32} />
      <strong>{c.name}</strong>
      {#if target.last}<span class="muted small">{time(target.last.created_at)}</span>{/if}
      <button class="x" aria-label="ปิด" onclick={hide}>×</button>
    </div>
    {#if target.last}<p class="last">{target.last.body}</p>{/if}
    <form onsubmit={send}>
      <label for="qr" class="sr">ตอบ {c.name}</label>
      <input id="qr" bind:this={input} class="field" bind:value={text} placeholder="ตอบ {c.name} แล้วกด Enter" disabled={c.composer !== "enabled"} />
      <button class="btn primary" disabled={!text.trim() || c.composer !== "enabled"}>ส่ง</button>
    </form>
    {#if c.composer === "key_changed"}<p class="err">กุญแจของคนนี้เปลี่ยน ต้องยืนยันในหน้าหลักก่อน</p>{/if}
    {#if sent}<p class="ok" role="status">ส่งแล้ว</p>{/if}
  {/if}
  {#if error}<p class="err" role="alert">{error}</p>{/if}
</main>

<style>
  .q {
    height: 100vh;
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    background: var(--card);
    border: 1px solid var(--line3);
    border-radius: 12px;
    overflow: hidden;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .small {
    font-size: 12px;
  }
  .x {
    margin-left: auto;
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--muted);
    font-size: 18px;
  }
  .last {
    margin: 0;
    padding: 8px 12px;
    border-radius: 10px;
    background: var(--raised);
    line-height: 1.5;
    max-height: 70px;
    overflow: auto;
  }
  form {
    display: flex;
    gap: 8px;
  }
  p {
    margin: 0;
  }
  .ok {
    color: var(--accent);
    font-size: 13px;
  }
</style>

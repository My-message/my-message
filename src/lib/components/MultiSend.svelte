<script lang="ts">
  // One message (and/or files) to several people. Each person gets it as a
  // normal message in their own chat; nobody sees who else got it.
  import { call, why, type Contact, type Message } from "../api";
  import { pickFiles } from "../pick";
  import Avatar from "./Avatar.svelte";

  type Outcome = { contact: number; ok: boolean; error?: string; waiting?: boolean; message?: Message };

  let {
    recipients,
    remove,
    keepOnly,
    sent,
    close,
  }: {
    recipients: Contact[];
    /** Take one person off the list. */
    remove: (id: number) => void;
    /** After a partial failure: keep only these people chosen. */
    keepOnly: (ids: number[]) => void;
    /** Messages that went into chats, and the summary to show. */
    sent: (messages: Message[], summary: string) => void;
    close: () => void;
  } = $props();

  let text = $state("");
  let paths = $state<string[]>([]);
  let busy = $state(false);
  let errors = $state<{ name: string; error: string }[]>([]);
  let input: HTMLTextAreaElement | undefined = $state();

  // The dialog focuses its first button when it opens, after this effect;
  // move focus to the text box once it has.
  $effect(() => {
    const t = setTimeout(() => input?.focus(), 0);
    return () => clearTimeout(t);
  });

  const nameOf = (id: number) => recipients.find((c) => c.id === id)?.name ?? "?";
  const baseName = (p: string) => p.split(/[\\/]/).pop() ?? p;
  const canSend = $derived(!busy && recipients.length > 0 && (text.trim() !== "" || paths.length > 0));

  async function attach(folder: boolean) {
    const p = await pickFiles(folder);
    paths = [...new Set([...paths, ...p])];
  }

  async function send(e: SubmitEvent) {
    e.preventDefault();
    if (!canSend) return;
    busy = true;
    errors = [];
    const contacts = recipients.map((c) => c.id);
    const body = text.trim();
    try {
      const results: Outcome[] = [];
      if (body) results.push(...(await call<Outcome[]>("send_text_many", { contacts, body })));
      if (paths.length) results.push(...(await call<Outcome[]>("send_files_many", { contacts, paths })));

      const failed = new Map<number, string>();
      const waiting = new Set<number>();
      for (const r of results) {
        if (!r.ok) failed.set(r.contact, r.error ?? "ส่งไม่สำเร็จ");
        else if (r.waiting) waiting.add(r.contact);
      }
      const messages = results.filter((r) => r.ok && r.message).map((r) => r.message!);
      const reached = contacts.length - failed.size;
      const w = [...waiting].filter((id) => !failed.has(id)).length;
      const summary =
        `ส่งถึง ${reached} คน` + (w ? ` · ${w} คนรอส่งเมื่อกลับมาออนไลน์` : "") + (failed.size ? ` · ส่งไม่ได้ ${failed.size} คน` : "");
      sent(messages, summary);
      if (failed.size === 0) {
        keepOnly([]); // everyone reached: clear the choice
        close();
        return;
      }
      // Keep the text and the people it could not reach, so nothing is retyped.
      errors = [...failed].map(([id, error]) => ({ name: nameOf(id), error }));
      keepOnly([...failed.keys()]);
    } catch (err) {
      errors = [{ name: "ทุกคน", error: why(err) }];
    } finally {
      busy = false;
    }
  }
</script>

<form class="ms" onsubmit={send}>
  <div class="top">
    <h1>ส่งถึงหลายคน</h1>
    <button type="button" class="btn small" onclick={close} aria-label="ปิดหน้าต่างส่งถึงหลายคน">ปิด</button>
  </div>
  <p class="muted small">แต่ละคนได้ข้อความในแชทของตัวเอง และไม่เห็นว่ามีใครได้อีก คนที่ออฟไลน์จะได้เมื่อกลับมา</p>

  <ul class="to" aria-label="ผู้รับ {recipients.length} คน">
    {#each recipients as c (c.id)}
      <li>
        <Avatar name={c.name} avatar={c.avatar} kp={c.keyprint} state={c.state} size={22} />
        <span>{c.name}</span>
        {#if c.composer !== "enabled"}<span class="muted small">· รอส่ง</span>{/if}
        <button type="button" class="x" aria-label="เอา {c.name} ออกจากผู้รับ" onclick={() => remove(c.id)}>×</button>
      </li>
    {:else}
      <li class="muted small">ยังไม่มีผู้รับ</li>
    {/each}
  </ul>

  <label class="sr" for="ms-text">ข้อความ</label>
  <textarea
    id="ms-text"
    bind:this={input}
    bind:value={text}
    rows="4"
    placeholder="พิมพ์ข้อความถึงทุกคน"
    onkeydown={(e) => {
      if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
        e.preventDefault();
        e.currentTarget.form?.requestSubmit();
      }
    }}
  ></textarea>

  {#if paths.length}
    <ul class="files" aria-label="ไฟล์ที่แนบ">
      {#each paths as p (p)}
        <li>
          <span>📎 {baseName(p)}</span>
          <button type="button" class="x" aria-label="เอา {baseName(p)} ออก" onclick={() => (paths = paths.filter((x) => x !== p))}>×</button>
        </li>
      {/each}
    </ul>
  {/if}

  {#if errors.length}
    <div class="err" role="alert">
      {#each errors as e}
        <p><b>{e.name}</b>: {e.error}</p>
      {/each}
    </div>
  {/if}

  <div class="row">
    <button type="button" class="btn small" onclick={() => attach(false)}>แนบไฟล์</button>
    <button type="button" class="btn small" onclick={() => attach(true)}>แนบโฟลเดอร์</button>
    <span class="grow"></span>
    <button type="submit" class="btn primary" disabled={!canSend}>
      {busy ? "กำลังส่ง…" : `ส่งถึง ${recipients.length} คน`}
    </button>
  </div>
</form>

<style>
  .ms {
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
  .to,
  .files {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    max-height: 132px;
    overflow: auto;
  }
  .to li,
  .files li {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 3px 4px 3px 4px;
    border: 1px solid var(--line3);
    border-radius: 99px;
    font-size: 13px;
  }
  .files li {
    padding-left: 10px;
  }
  .x {
    width: 22px;
    height: 22px;
    border: 0;
    border-radius: 50%;
    background: transparent;
    color: var(--soft);
    font-size: 15px;
    line-height: 1;
  }
  .x:hover,
  .x:focus-visible {
    background: var(--raised);
    color: var(--text);
  }
  textarea {
    resize: vertical;
    min-height: 96px;
    padding: 10px 12px;
    border-radius: 10px;
    border: 1px solid var(--line3);
    background: var(--raised);
    color: var(--text);
    font: inherit;
    line-height: 1.5;
  }
  .err {
    padding: 8px 12px;
    border-radius: 10px;
    border: 1px solid var(--danger);
    color: #ff8a7d;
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
  .small {
    font-size: 12px;
  }
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }
</style>

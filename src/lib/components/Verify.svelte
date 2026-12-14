<script lang="ts">
  import { call, why, type Contact } from "../api";
  import Avatar from "./Avatar.svelte";
  import KeyprintView from "./Keyprint.svelte";

  let { contactId, close, changed }: { contactId: number; close: () => void; changed: () => void } =
    $props();

  let info = $state<{ contact: Contact; code: string | null; my_fingerprint: string } | null>(null);
  let error = $state("");
  let result = $state<"" | "verified" | "mismatch" | "accepted">("");

  $effect(() => {
    void contactId;
    call<typeof info>("verify_info", { contact: contactId })
      .then((v) => (info = v))
      .catch((e) => (error = why(e)));
  });

  async function act(cmd: string, r: typeof result) {
    error = "";
    try {
      await call(cmd, { contact: contactId });
      result = r;
      changed();
    } catch (e) {
      error = why(e);
    }
  }

  const c = $derived(info?.contact);
  const digits = $derived(info?.code?.split(" ") ?? []);
</script>

<div class="v">
  {#if !c}
    <p class="muted">กำลังโหลด…</p>
  {:else}
    <div class="head">
      <Avatar name={c.name} avatar={c.avatar} kp={c.keyprint} state={c.state} size={48} />
      <div>
        <h1>{c.state === "key_changed" ? `กุญแจของ ${c.name} เปลี่ยน` : `ยืนยันตัวตนกับ ${c.name}`}</h1>
        <span class="muted">{c.host ?? "ออฟไลน์"} · {c.state === "verified" ? "ยืนยันแล้ว" : c.state === "key_changed" ? "กุญแจเปลี่ยน" : "ยังไม่ยืนยัน"}</span>
      </div>
    </div>

    {#if c.state === "key_changed"}
      <div class="alert" role="alert">
        <div class="t">
          <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="#FF6B5B" stroke-width="2" aria-hidden="true"><path d="M12 3l10 18H2z"></path><path d="M12 10v5M12 18v.5"></path></svg>
          มีคนใช้ชื่อ {c.name} มาด้วยกุญแจใหม่
        </div>
        <dl>
          <dt>เดิม</dt><dd class="mono old">{c.old_fingerprint}</dd>
          <dt>ใหม่</dt><dd class="mono">{c.pending_fingerprint}</dd>
        </dl>
        <p>ถ้า{c.name}ไม่ได้ลงแอปใหม่ อาจมีคนปลอมตัว ให้ถามเจ้าตัวก่อนกดยอมรับ ระหว่างนี้แอปจะไม่ส่งอะไรถึงคนนี้</p>
        {#if result === "accepted"}
          <p class="ok" role="status">ยอมรับกุญแจใหม่แล้ว สถานะเป็น "ยังไม่ยืนยัน" ควรเทียบรหัสอีกครั้ง</p>
          <button class="btn primary" onclick={close}>ปิด</button>
        {:else}
          <div class="row">
            <button class="btn danger" onclick={() => act("accept_new_key", "accepted")}>ยอมรับกุญแจใหม่</button>
            <button class="btn" onclick={close}>ยังไม่ยอมรับ</button>
          </div>
        {/if}
      </div>
    {:else}
      <p class="lead">เปิดหน้านี้พร้อมกันทั้งสองเครื่อง แล้วดูว่ารหัสด้านล่างตรงกันไหม คุยกันต่อหน้าหรือโทรถามก็ได้ ไม่ต้องส่งรหัสผ่านแชท</p>
      <div class="code" role="group" aria-label="รหัสยืนยัน {info?.code}">
        {#each digits as d, i (i)}<span>{d}</span>{/each}
      </div>
      <div class="fp">
        <span class="label">ลายนิ้วมือกุญแจของ{c.name}</span>
        <div class="fprow">
          <KeyprintView kp={c.keyprint} size={40} label="Keyprint ของ {c.name}" />
          <span class="mono">{c.fingerprint}</span>
        </div>
      </div>
      {#if result === "verified" || c.state === "verified"}
        <p class="ok" role="status">✓ ยืนยันตัวตนกับ {c.name} แล้ว</p>
        <button class="btn primary" onclick={close}>กลับไปแชท</button>
      {:else if result === "mismatch"}
        <p class="bad" role="alert">รหัสไม่ตรงกัน อย่าเพิ่งส่งข้อมูลสำคัญ ให้ตรวจกับเจ้าตัวทางอื่น เช่น โทรหรือเดินไปถาม สถานะยังเป็น "ยังไม่ยืนยัน"</p>
        <button class="btn" onclick={close}>ปิด</button>
      {:else}
        <div class="row">
          <button class="btn primary big" onclick={() => act("mark_verified", "verified")}>ตรงกัน ยืนยันเลย</button>
          <button class="btn danger big" onclick={() => (result = "mismatch")}>ไม่ตรงกัน</button>
        </div>
        <button class="btn small link" onclick={close}>ไว้ทีหลัง</button>
      {/if}
    {/if}
  {/if}
  {#if error}<p class="err" role="alert">{error}</p>{/if}
</div>

<style>
  .v {
    padding: 32px;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }
  .head {
    display: flex;
    gap: 14px;
    align-items: center;
  }
  h1 {
    margin: 0;
    font-size: 22px;
    font-weight: 600;
  }
  .lead {
    margin: 0;
    color: var(--soft);
    line-height: 1.6;
  }
  .code {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
  }
  .code span {
    padding: 16px 0;
    border-radius: 12px;
    background: var(--field);
    border: 1px solid var(--line2);
    text-align: center;
    font-family: var(--mono);
    font-size: 28px;
    letter-spacing: 0.1em;
  }
  .fp {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 14px 16px;
    border-radius: 12px;
    background: var(--panel);
    border: 1px solid var(--line);
  }
  .fprow {
    display: flex;
    gap: 12px;
    align-items: center;
  }
  .fprow .mono {
    font-size: 13px;
    color: var(--soft);
    word-break: break-all;
  }
  .row {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
  }
  .big {
    flex: 1;
    height: 48px;
    font-weight: 600;
  }
  .link {
    align-self: center;
    border: 0;
    color: var(--muted);
  }
  .ok {
    margin: 0;
    color: var(--accent);
    font-weight: 600;
  }
  .bad {
    margin: 0;
    color: #ffd9d4;
    line-height: 1.6;
  }
  .alert {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 16px;
    border-radius: 12px;
    border: 1px solid var(--danger);
    background: #2a1416;
  }
  .alert .t {
    display: flex;
    gap: 8px;
    align-items: center;
    color: #ffd9d4;
    font-weight: 600;
  }
  .alert p {
    margin: 0;
    font-size: 13px;
    color: #e9bdb6;
    line-height: 1.6;
  }
  dl {
    display: grid;
    grid-template-columns: 48px minmax(0, 1fr);
    gap: 4px 10px;
    margin: 0;
    font-size: 12px;
  }
  dt {
    color: #c9a9a4;
  }
  dd {
    margin: 0;
    color: #ffd9d4;
    word-break: break-all;
  }
  .old {
    text-decoration: line-through;
  }
</style>

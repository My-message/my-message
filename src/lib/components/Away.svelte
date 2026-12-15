<script lang="ts">
  import { untrack } from "svelte";
  import { call, why, type AwayState } from "../api";

  let {
    current,
    saved,
    close,
  }: {
    current: AwayState;
    saved: (s: AwayState) => void;
    close: () => void;
  } = $props();

  // Edited here (starting from what is saved), saved only by the buttons.
  let replyOn = $state(untrack(() => current.reply_on));
  let message = $state(untrack(() => current.message));
  let error = $state("");
  let busy = $state(false);
  const count = $derived([...message.trim()].length);

  async function save(away: boolean) {
    busy = true;
    error = "";
    try {
      saved(await call<AwayState>("set_away", { away, replyOn, message }));
      close();
    } catch (e) {
      error = why(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="away">
  <h2>{current.away ? "คุณตั้งสถานะไม่อยู่" : "ตั้งสถานะไม่อยู่"}</h2>
  <p class="muted">คนในวงจะเห็นคุณเป็น "ไม่อยู่" บนเรดาร์และในรายชื่อ จนกว่าคุณจะกด "กลับมาแล้ว"</p>

  <div class="tg">
    <div class="grow">
      <span id="away-reply-l">ตอบกลับอัตโนมัติ</span>
      <span class="muted small" id="away-reply-d">ตอบคนที่ทักมาคนละครั้ง ด้วยข้อความด้านล่าง แม้หน้าต่างจะซ่อนอยู่</span>
    </div>
    <button
      role="switch"
      aria-checked={replyOn}
      aria-labelledby="away-reply-l"
      aria-describedby="away-reply-d"
      class="sw"
      class:on={replyOn}
      onclick={() => (replyOn = !replyOn)}><span></span></button
    >
  </div>

  <label for="away-msg" class="label">ข้อความตอบกลับ</label>
  <textarea id="away-msg" class="field" rows="3" bind:value={message} disabled={!replyOn}></textarea>
  <div class="row">
    <button type="button" class="link" disabled={!replyOn} onclick={() => (message = current.default_message)}>ใช้ข้อความเริ่มต้น</button>
    <span class="muted small" class:bad={count > current.max}>{count}/{current.max}</span>
  </div>

  {#if error}<p class="err" role="alert">{error}</p>{/if}

  <div class="btns">
    {#if current.away}
      <button type="button" class="btn" disabled={busy} onclick={() => save(true)}>บันทึกข้อความ</button>
      <button type="button" class="btn primary" disabled={busy} onclick={() => save(false)}>กลับมาแล้ว</button>
    {:else}
      <button type="button" class="btn" onclick={close}>ยกเลิก</button>
      <button type="button" class="btn primary" disabled={busy} onclick={() => save(true)}>ตั้งเป็นไม่อยู่</button>
    {/if}
  </div>
</div>

<style>
  .away {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 24px;
  }
  h2 {
    margin: 0;
    font-size: 18px;
  }
  p {
    margin: 0;
  }
  .small {
    font-size: 12px;
  }
  .tg {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .grow {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  textarea.field {
    height: auto;
    padding: 10px 14px;
    resize: vertical;
    font: inherit;
  }
  textarea:disabled {
    opacity: 0.55;
  }
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .bad {
    color: #ff8a7d;
  }
  .link {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent);
    font-size: 12px;
  }
  .btns {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .sw {
    flex: none;
    width: 48px;
    height: 28px;
    padding: 3px;
    border: 0;
    border-radius: 99px;
    background: var(--edge);
    display: flex;
    justify-content: flex-start;
  }
  .sw.on {
    background: var(--accent);
    justify-content: flex-end;
  }
  .sw span {
    width: 22px;
    height: 22px;
    border-radius: 50%;
    background: var(--text);
  }
</style>

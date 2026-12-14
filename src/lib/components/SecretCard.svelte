<script lang="ts">
  // Burn-after-read: the text is fetched only while the button is held,
  // blurred again on release, and gone after 10 s of reading in total.
  import { call, why } from "../api";

  let { id, from, gone = false }: { id: string; from: string; gone?: boolean } = $props();

  const READ_MS = 10_000;
  const C = 2 * Math.PI * 40;
  let text = $state<string | null>(null);
  let protectedScreen = $state(true);
  let used = $state(0);
  let shownAt = 0;
  let timer: ReturnType<typeof setInterval> | undefined;
  let error = $state("");
  let holding = false;

  async function show() {
    if (gone || holding) return;
    holding = true;
    try {
      const r = await call<{ text: string | null; protected: boolean }>("reveal_secret", { id });
      if (!holding) return void call("hide_secret", { id });
      if (r.text === null) {
        gone = true;
        return;
      }
      text = r.text;
      protectedScreen = r.protected;
      shownAt = performance.now();
      timer = setInterval(() => {
        const total = used + (performance.now() - shownAt);
        if (total >= READ_MS) {
          used = READ_MS;
          hide();
          gone = true;
        }
      }, 100);
    } catch (e) {
      error = why(e);
      holding = false;
    }
  }

  function hide() {
    if (!holding) return;
    holding = false;
    clearInterval(timer);
    if (text !== null) used = Math.min(READ_MS, used + (performance.now() - shownAt));
    text = null;
    call("hide_secret", { id }).catch(() => {});
  }

  function key(e: KeyboardEvent) {
    if ((e.key === " " || e.key === "Enter") && !e.repeat) {
      e.preventDefault();
      show();
    }
  }
  function keyUp(e: KeyboardEvent) {
    if (e.key === " " || e.key === "Enter") hide();
  }

  // Redraw the ring while held.
  let now = $state(0);
  $effect(() => {
    if (text === null) return;
    const t = setInterval(() => (now = performance.now()), 100);
    return () => clearInterval(t);
  });
  const left = $derived(
    Math.max(0, READ_MS - (used + (text !== null ? now - shownAt : 0))),
  );
</script>

<div class="card" class:gone>
  <div class="head">
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="5" y="11" width="14" height="10" rx="2"></rect><path d="M8 11V8a4 4 0 018 0v3"></path></svg>
    <span>ข้อความลับจาก {from}</span>
  </div>
  {#if gone}
    <p class="burned">อ่านแล้ว ข้อความถูกลบจากทั้งสองเครื่อง</p>
  {:else}
    <p class="body" class:blur={text === null} aria-live="polite">
      {text ?? "ข้อความถูกซ่อนไว้ กดค้างที่ปุ่มเพื่ออ่าน"}
    </p>
    <div class="ctl">
      <button
        class="hold"
        aria-label="กดค้างเพื่ออ่านข้อความลับ (เหลือ {Math.ceil(left / 1000)} วินาที)"
        onpointerdown={show}
        onpointerup={hide}
        onpointerleave={hide}
        onpointercancel={hide}
        onkeydown={key}
        onkeyup={keyUp}
        onblur={hide}
      >
        <svg viewBox="0 0 88 88" aria-hidden="true">
          <circle cx="44" cy="44" r="40" fill="none" stroke="#3A2E12" stroke-width="4"></circle>
          <circle cx="44" cy="44" r="40" fill="none" stroke="#F5B84A" stroke-width="4" stroke-linecap="round"
            stroke-dasharray="{(C * left) / READ_MS} {C}" transform="rotate(-90 44 44)"></circle>
        </svg>
        <svg class="hand" width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="#F5B84A" stroke-width="1.8" aria-hidden="true"><path d="M8 13V5.5a1.5 1.5 0 013 0V12"></path><path d="M11 11.5V4a1.5 1.5 0 013 0v7.5"></path><path d="M14 11.5V6a1.5 1.5 0 013 0v8c0 4-2.5 7-6.5 7-3 0-4.5-1.5-6-4l-2-3.5a1.5 1.5 0 012.5-1.5L8 14"></path></svg>
      </button>
      <div class="hint">
        <strong>{text !== null ? `กำลังแสดง · เหลือ ${Math.ceil(left / 1000)} วินาที` : "กดค้างเพื่ออ่าน"}</strong>
        <span>ลบจากทั้งสองเครื่องหลังอ่านครบ 10 วินาที ผู้ส่งจะเห็นว่าคุณเปิดอ่านแล้ว</span>
        {#if !protectedScreen}
          <span class="warn">ระบบนี้กันการแคปหน้าจอไม่ได้</span>
        {/if}
      </div>
    </div>
    {#if error}<p class="err">{error}</p>{/if}
  {/if}
</div>

<style>
  .card {
    align-self: flex-start;
    width: min(420px, 100%);
    padding: 14px 16px;
    border-radius: 14px;
    background: var(--card);
    border: 1px solid var(--warn);
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .card.gone {
    border-color: var(--line2);
  }
  .head {
    display: flex;
    gap: 8px;
    align-items: center;
    color: var(--warn);
    font-size: 13px;
    font-weight: 600;
  }
  .body {
    margin: 0;
    line-height: 1.7;
    user-select: none;
    transition: filter 0.15s;
  }
  .body.blur {
    filter: blur(7px);
  }
  .burned {
    margin: 0;
    color: var(--muted);
    font-size: 13px;
  }
  .ctl {
    display: flex;
    gap: 14px;
    align-items: center;
  }
  .hold {
    position: relative;
    width: 88px;
    height: 88px;
    flex: none;
    border-radius: 50%;
    border: 0;
    background: #1a1407;
    padding: 0;
    touch-action: none;
  }
  .hold svg:first-child {
    position: absolute;
    inset: 0;
  }
  .hand {
    position: relative;
  }
  .hint {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12px;
    color: var(--muted);
    line-height: 1.5;
  }
  .hint strong {
    color: var(--warn);
    font-size: 13px;
  }
  .warn {
    color: #ff8a7d;
  }
</style>

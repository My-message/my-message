<script lang="ts">
  import { call, why, type Me } from "../api";
  import { pickPhoto } from "../pick";
  import { TONES } from "../util";
  import KeyprintView from "./Keyprint.svelte";

  let { me, done }: { me: Me; done: (me: Me) => void } = $props();

  let name = $state("");
  let department = $state("");
  let tone = $state(0);
  let photoPath = $state<string | null>(null);
  let preview = $state<string | null>(null);
  let error = $state("");
  let photoError = $state("");
  let busy = $state(false);
  // Queued messages only go out while the app runs, so offer this up front.
  let autostart = $state(true);
  let nameInput: HTMLInputElement | undefined = $state();

  async function choose() {
    photoError = "";
    const p = await pickPhoto();
    if (!p) return;
    try {
      preview = await call<string>("preview_photo", { path: p });
      photoPath = p;
    } catch (e) {
      photoError = why(e);
    }
  }

  async function start(e: SubmitEvent) {
    e.preventDefault();
    error = "";
    if (!name.trim()) {
      error = "ต้องใส่ชื่อก่อนเริ่มใช้งาน คนในวงจะเห็นชื่อนี้";
      nameInput?.focus();
      return;
    }
    busy = true;
    try {
      const saved = await call<Me>("save_profile", {
        name,
        department,
        tone,
        photoPath,
        removePhoto: false,
      });
      // Never blocks the first run: the settings switch shows what the OS
      // really has, and the person can retry there.
      if (autostart) await call("set_autostart", { on: true }).catch(() => {});
      done(saved);
    } catch (e) {
      error = why(e);
    } finally {
      busy = false;
    }
  }

  const fp = $derived(me.fingerprint.split(" "));
</script>

<div class="screen">
  <form class="left" onsubmit={start} novalidate>
    <ol class="steps" aria-label="ขั้นตอน">
      <li class="done">1 สร้างกุญแจ</li>
      <li class="now" aria-current="step">2 ตั้งชื่อ</li>
      <li>3 พร้อมใช้</li>
    </ol>
    <h1>ตัวตนของคุณ<br />สร้างบนเครื่องนี้เท่านั้น</h1>
    <p class="muted">
      ไม่มีบัญชี ไม่มี server กุญแจส่วนตัวถูกเก็บใน keychain ของระบบ และไม่เคยออกจากเครื่องนี้
    </p>

    <div class="who">
      <div class="photo-col">
        <div class="photo">
          <div class="slot">
            {#if preview}
              <img src={preview} alt="รูปโปรไฟล์ที่เลือก" />
            {:else}
              <span>รูปโปรไฟล์</span>
            {/if}
          </div>
          <span class="corner"><KeyprintView kp={me.keyprint} {tone} size={34} /></span>
        </div>
        <button type="button" class="btn small" onclick={choose}>
          {preview ? "เปลี่ยนรูป" : "เลือกรูป"}
        </button>
        {#if preview}
          <button type="button" class="btn small" onclick={() => ((preview = null), (photoPath = null))}>
            ไม่ใช้รูป
          </button>
        {/if}
      </div>
      <div class="fields">
        <label class="label" for="nm">ชื่อที่คนในวงจะเห็น</label>
        <input
          id="nm"
          class="field"
          bind:this={nameInput}
          bind:value={name}
          oninput={() => (error = "")}
          maxlength="64"
          autocomplete="name"
          aria-invalid={error ? "true" : undefined}
          aria-describedby={error ? "nm-err" : undefined}
        />
        <label class="label" for="dp">แผนก (ไม่บังคับ)</label>
        <input id="dp" class="field" bind:value={department} maxlength="64" />
      </div>
    </div>
    {#if photoError}<p class="err" role="alert">{photoError}</p>{/if}
    <p class="muted small">รูปจะถูกครอปเป็นสี่เหลี่ยม ย่อเหลือ 256 พิกเซล และลบข้อมูลตำแหน่ง (GPS) ก่อนส่ง</p>

    <fieldset class="tones">
      <legend class="label">โทนสีของ Keyprint</legend>
      <div class="row">
        {#each TONES as t, i (t.label)}
          <button
            type="button"
            aria-label={t.label}
            aria-pressed={tone === i}
            style="background:{t.a};outline-color:{tone === i ? 'var(--text)' : 'transparent'}"
            onclick={() => (tone = i)}
          ></button>
        {/each}
      </div>
    </fieldset>

    <label class="auto">
      <input type="checkbox" bind:checked={autostart} aria-describedby="auto-desc" />
      <span class="col2">
        <span>เปิด my-message เองเมื่อเข้าสู่ระบบ</span>
        <span id="auto-desc" class="muted small">แอปจะอยู่ใน tray ข้อความที่รอส่งจะถูกส่งเมื่อแอปเปิดอยู่เท่านั้น ปิดได้ในหน้าตั้งค่า</span>
      </span>
    </label>

    {#if error}<p id="nm-err" class="err" role="alert">{error}</p>{/if}
    <button class="btn primary go" type="submit" disabled={busy}>
      {busy ? "กำลังบันทึก…" : "เริ่มใช้งาน"}
    </button>
  </form>

  <section class="right" aria-label="Keyprint ของคุณ">
    <div class="ring" style="--tone:{TONES[tone].a}">
      <KeyprintView kp={me.keyprint} {tone} size={196} label="Keyprint ลายประจำกุญแจของคุณ" />
    </div>
    <span class="kicker">KEYPRINT ของคุณ</span>
    <span class="mono fp">{fp.slice(0, 4).join(" ")}<br />{fp.slice(4).join(" ")}</span>
    <p class="muted small center">
      ลายนี้สร้างจากกุญแจของคุณ ใครเปลี่ยนชื่อมาปลอมได้ แต่ลอกลายนี้ไม่ได้ เพื่อนจะเห็นลายเดียวกันทุกครั้ง
    </p>
  </section>
</div>

<style>
  .screen {
    min-height: 100vh;
    display: flex;
    flex-wrap: wrap;
  }
  .left {
    flex: 1 1 420px;
    min-width: 0;
    padding: 40px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .steps {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    gap: 8px;
    font-size: 12px;
    color: var(--muted);
  }
  .steps li {
    padding: 2px 10px;
    border-radius: 99px;
    border: 1px solid var(--line3);
  }
  .steps .done {
    background: var(--accent);
    color: var(--bg);
    font-weight: 600;
    border-color: var(--accent);
  }
  .steps .now {
    border-color: var(--accent);
    color: var(--accent);
  }
  h1 {
    margin: 0;
    font-size: 28px;
    font-weight: 600;
    line-height: 1.35;
  }
  p {
    margin: 0;
    line-height: 1.6;
  }
  .small {
    font-size: 12px;
  }
  .center {
    text-align: center;
    max-width: 320px;
  }
  .who {
    display: flex;
    gap: 20px;
    align-items: flex-start;
  }
  .photo-col {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
  }
  .photo {
    position: relative;
    width: 104px;
    height: 104px;
  }
  .slot {
    width: 104px;
    height: 104px;
    border-radius: 50%;
    overflow: hidden;
    background: var(--card);
    border: 2px dashed var(--line3);
    display: grid;
    place-items: center;
    color: var(--muted);
    font-size: 12px;
  }
  .slot img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .corner {
    position: absolute;
    right: -2px;
    bottom: -2px;
  }
  .fields {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .fields input + .label {
    margin-top: 8px;
  }
  .tones {
    border: 0;
    padding: 0;
    margin: 0;
  }
  .tones .row {
    display: flex;
    gap: 8px;
    margin-top: 8px;
  }
  .tones button {
    width: 44px;
    height: 44px;
    border-radius: 12px;
    border: 0;
    outline: 2px solid transparent;
    outline-offset: 2px;
  }
  .auto {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    cursor: pointer;
  }
  .auto input {
    margin-top: 3px;
    accent-color: var(--accent);
  }
  .col2 {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .go {
    margin-top: auto;
    height: 48px;
    font-size: 15px;
  }
  .right {
    flex: 1 1 380px;
    min-width: 0;
    padding: 48px;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 16px;
    background: var(--panel);
    border-left: 1px solid var(--line);
  }
  .ring {
    width: 300px;
    height: 300px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    border: 2px dashed color-mix(in srgb, var(--tone) 60%, transparent);
    box-shadow: inset 0 0 0 26px var(--panel), inset 0 0 0 27px var(--line);
  }
  .kicker {
    font-size: 12px;
    letter-spacing: 0.08em;
    color: var(--muted);
  }
  .fp {
    font-size: 13px;
    color: var(--soft);
    text-align: center;
    line-height: 1.6;
  }
</style>

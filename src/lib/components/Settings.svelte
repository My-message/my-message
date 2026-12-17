<script lang="ts">
  import { untrack } from "svelte";
  import { call, why, type Me, type Settings } from "../api";
  import { pickFolder, pickPhoto, pickSavePath } from "../pick";
  import { TONES } from "../util";
  import Avatar from "./Avatar.svelte";

  let {
    me,
    version,
    saved,
    close,
  }: { me: Me; version: string; saved: (me: Me) => void; close: () => void } = $props();

  const SECTIONS = ["บัญชีของฉัน", "ความปลอดภัยและเครือข่าย", "การแจ้งเตือน", "เกี่ยวกับ"];
  let section = $state(0);
  let s = $state<Settings | null>(null);
  let msg = $state("");
  let error = $state("");

  // Identity edit: the form starts from the saved profile.
  const start = untrack(() => ({ ...me }));
  let name = $state(start.name);
  let department = $state(start.department);
  let tone = $state(start.tone);
  let photoPath = $state<string | null>(null);
  let removePhoto = $state(false);
  let preview = $state<string | null>(start.avatar);

  // PIN, backup, subnet
  let pin = $state("");
  let backupPw = $state("");
  let target = $state("");

  // Launch at login lives in the OS, not in our settings: the person can
  // turn it off there, so read it every time.
  let autostart = $state<boolean | null>(null);

  async function load() {
    try {
      s = await call<Settings>("settings");
    } catch (e) {
      error = why(e);
    }
    try {
      autostart = await call<boolean>("autostart_state");
    } catch (e) {
      autostart = null;
      error = why(e);
    }
  }
  $effect(() => {
    load();
  });

  async function run(f: () => Promise<unknown>, ok: string) {
    msg = "";
    error = "";
    try {
      await f();
      msg = ok;
      await load();
    } catch (e) {
      error = why(e);
    }
  }

  async function choosePhoto() {
    const p = await pickPhoto();
    if (!p) return;
    await run(async () => {
      preview = await call<string>("preview_photo", { path: p });
      photoPath = p;
      removePhoto = false;
    }, "เลือกรูปแล้ว กด บันทึก เพื่อใช้");
  }

  const saveProfile = () =>
    run(async () => {
      const m = await call<Me>("save_profile", { name, department, tone, photoPath, removePhoto });
      photoPath = null;
      saved(m);
    }, "บันทึกโปรไฟล์แล้ว คนในวงจะเห็นภายในไม่กี่วินาที");

  const flag = (key: keyof Settings, on: boolean) =>
    run(() => call("set_flag", { key, on }), "บันทึกแล้ว มีผลทันที");

  async function setAutostart(on: boolean) {
    await run(
      () => call<boolean>("set_autostart", { on }),
      on ? "เปิดแล้ว my-message จะเปิดเองและอยู่ใน tray เมื่อเข้าสู่ระบบ" : "ปิดแล้ว",
    );
    // A refusal leaves the switch where the OS says it is.
    if (error) await load();
  }

  const TOGGLES: { key: keyof Settings; label: string; desc: string }[] = [
    { key: "avatars_verified_only", label: "แสดงรูปเฉพาะคนที่ยืนยันแล้ว", desc: "คนที่ยังไม่ยืนยันจะแสดงเป็นตัวอักษรย่อแทนรูป" },
    { key: "auto_accept_verified", label: "รับไฟล์จากคนที่ยืนยันแล้วอัตโนมัติ", desc: "ไฟล์จากคนที่ยังไม่ยืนยันจะรอให้คุณกดรับเสมอ" },
    { key: "hidden", label: "ซ่อนตัวจากเรดาร์", desc: "คนที่ยืนยันแล้วยังส่งหาคุณได้" },
    { key: "share_typing", label: "บอกคนอื่นเมื่อฉันกำลังพิมพ์", desc: "ถ้าปิด คนอื่นจะไม่เห็น \"กำลังพิมพ์…\" ของคุณ แต่คุณยังเห็นของเขา" },
    { key: "lock_idle", label: "ล็อกแอปเมื่อไม่ใช้ 10 นาที", desc: "ปลดล็อกด้วย PIN ต้องตั้ง PIN ก่อน" },
  ];
</script>

<div class="set">
  <nav aria-label="หมวดการตั้งค่า">
    <h1>ตั้งค่า</h1>
    {#each SECTIONS as label, i (label)}
      <button class:on={section === i} aria-current={section === i ? "page" : undefined} onclick={() => (section = i)}>
        {label}
      </button>
    {/each}
    <button class="closebtn" onclick={close}>ปิด</button>
  </nav>

  <div class="body">
    <h2>{SECTIONS[section]}</h2>
    <div class="status" aria-live="polite">
      {#if msg}<p class="ok">{msg}</p>{/if}
      {#if error}<p class="err" role="alert">{error}</p>{/if}
    </div>

    {#if section === 0}
      <div class="card idcard">
        <Avatar name={name || me.name} avatar={removePhoto ? null : preview} kp={me.keyprint} {tone} size={88} corner />
        <div class="grow col">
          <span class="mono fp">{me.fingerprint}</span>
          <div class="btns">
            <button class="btn small" onclick={choosePhoto}>เปลี่ยนรูป</button>
            {#if preview && !removePhoto}
              <button class="btn small" onclick={() => ((removePhoto = true), (photoPath = null))}>ลบรูป</button>
            {/if}
          </div>
        </div>
      </div>
      <div class="card col">
        <label class="label" for="s-nm">ชื่อที่คนในวงจะเห็น</label>
        <input id="s-nm" class="field" bind:value={name} maxlength="64" />
        <label class="label" for="s-dp">แผนก</label>
        <input id="s-dp" class="field" bind:value={department} maxlength="64" />
        <span class="label">โทนสีของ Keyprint</span>
        <div class="btns">
          {#each TONES as t, i (t.label)}
            <button class="tone" aria-label={t.label} aria-pressed={tone === i} style="background:{t.a};outline-color:{tone === i ? 'var(--text)' : 'transparent'}" onclick={() => (tone = i)}></button>
          {/each}
        </div>
        <button class="btn primary" onclick={saveProfile} disabled={!name.trim()}>บันทึก</button>
      </div>
      <div class="card col">
        <span class="title">สำรองกุญแจ</span>
        <p class="muted small">บันทึกกุญแจเป็นไฟล์ที่เข้ารหัสด้วยรหัสผ่าน ใช้ย้ายไปเครื่องใหม่โดยที่เพื่อนไม่เห็นว่ากุญแจเปลี่ยน เก็บไฟล์และรหัสผ่านไว้คนละที่</p>
        <label class="label" for="bk">รหัสผ่านของไฟล์สำรอง (อย่างน้อย 8 ตัวอักษร)</label>
        <input id="bk" class="field" type="password" bind:value={backupPw} autocomplete="new-password" />
        <button class="btn" disabled={backupPw.length < 8} onclick={() => run(async () => {
          const path = await pickSavePath("my-message-key.backup");
          if (!path) throw "ยกเลิก";
          await call("export_backup", { path, password: backupPw });
          backupPw = "";
        }, "บันทึกไฟล์สำรองแล้ว")}>บันทึกไฟล์สำรอง</button>
      </div>
    {:else if section === 1 && s}
      <div class="card toggles">
        <div class="tg">
          <div class="grow col2">
            <span class="tl" id="tl-auto">เปิด my-message เองเมื่อเข้าสู่ระบบ</span>
            <span class="muted small" id="td-auto">แอปจะอยู่ใน tray ข้อความรอส่งจะถูกส่งเมื่อแอปเปิดอยู่เท่านั้น</span>
          </div>
          <button role="switch" aria-checked={autostart === true} aria-labelledby="tl-auto" aria-describedby="td-auto" class="sw" class:on={autostart === true}
            disabled={autostart === null} onclick={() => setAutostart(!autostart)}><span></span></button>
        </div>
        {#each TOGGLES as t (t.key)}
          {@const on = Boolean(s[t.key])}
          <div class="tg">
            <div class="grow col2">
              <span class="tl" id="tl-{t.key}">{t.label}</span>
              <span class="muted small" id="td-{t.key}">{t.desc}</span>
            </div>
            <button
              role="switch"
              aria-checked={on}
              aria-labelledby="tl-{t.key}"
              aria-describedby="td-{t.key}"
              class="sw"
              class:on
              disabled={t.key === "lock_idle" && !s.has_pin && !on}
              onclick={() => flag(t.key, !on)}
            ><span></span></button>
          </div>
        {/each}
        <div class="tg">
          <div class="grow col2">
            <span class="tl" id="tl-ret">ลบประวัติแชทอัตโนมัติหลัง 30 วัน</span>
            <span class="muted small">ลบเฉพาะบนเครื่องนี้</span>
          </div>
          <button role="switch" aria-checked={s.retention_days !== null} aria-labelledby="tl-ret" class="sw" class:on={s.retention_days !== null}
            onclick={() => run(() => call("set_retention", { days: s!.retention_days === null ? 30 : null }), "บันทึกแล้ว มีผลทันที")}><span></span></button>
        </div>
      </div>

      <div class="card col">
        <span class="title">PIN สำหรับล็อกแอป</span>
        <p class="muted small">{s.has_pin ? "ตั้ง PIN ไว้แล้ว ใส่ใหม่เพื่อเปลี่ยน" : "ยังไม่ได้ตั้ง PIN"} · ใช้ตัวเลข 4-32 หลัก เมื่อล็อกอยู่ การแจ้งเตือนจะไม่แสดงเนื้อหา</p>
        <label class="label" for="pin">PIN ใหม่</label>
        <input id="pin" class="field" type="password" inputmode="numeric" bind:value={pin} autocomplete="new-password" />
        <div class="btns">
          <button class="btn" disabled={pin.length < 4} onclick={() => run(async () => { await call("set_pin", { pin }); pin = ""; }, "ตั้ง PIN แล้ว")}>ตั้ง PIN</button>
          {#if s.has_pin}
            <button class="btn" onclick={() => run(() => call("set_pin", { pin: null }), "ลบ PIN แล้ว")}>ลบ PIN</button>
          {/if}
        </div>
      </div>

      <div class="card col">
        <span class="title">การ์ดเครือข่ายที่ใช้</span>
        <div role="radiogroup" aria-label="การ์ดเครือข่าย" class="col">
          {#each [{ name: null, addrs: ["ทุกการ์ด"] }, ...s.interfaces] as n (n.name ?? "*")}
            {@const on = s.interface === n.name}
            <button role="radio" aria-checked={on} class="nic" class:on onclick={() => run(() => call("set_interface", { name: n.name }), "เปลี่ยนการ์ดเครือข่ายแล้ว")}>
              <span class="radio" aria-hidden="true"></span>
              <span class="grow">{n.name ?? "อัตโนมัติ"}</span>
              <span class="mono small">{n.addrs.join(", ")}</span>
            </button>
          {/each}
        </div>
        <span class="title">วง LAN อื่นที่เพิ่มเอง</span>
        <ul class="chips" aria-label="subnet ที่เพิ่มเอง">
          {#each s.targets as t (t)}
            <li class="chip mono">{t}
              <button class="x" aria-label="ลบ {t}" onclick={() => run(() => call("set_target", { target: t, add: false }), `ลบ ${t} แล้ว`)}>×</button>
            </li>
          {:else}
            <li class="muted small">ยังไม่มี ใช้เมื่อเครือข่ายบล็อก mDNS หรือคนอยู่คนละ subnet</li>
          {/each}
        </ul>
        <form class="btns" onsubmit={(e) => { e.preventDefault(); run(async () => { await call("set_target", { target, add: true }); target = ""; }, "เพิ่มแล้ว กำลังค้นหาใน subnet นี้"); }}>
          <label for="sub" class="sr">เพิ่ม IP หรือ subnet</label>
          <input id="sub" class="field grow" placeholder="เช่น 10.20.5.0/24" bind:value={target} />
          <button class="btn" disabled={!target.trim()}>เพิ่ม</button>
        </form>
      </div>

      <div class="card col">
        <span class="title">โฟลเดอร์รับไฟล์</span>
        <span class="mono small">{s.download_dir}</span>
        <button class="btn" onclick={() => run(async () => {
          const d = await pickFolder();
          if (d) await call("set_download_dir", { dir: d });
        }, "เปลี่ยนโฟลเดอร์แล้ว")}>เปลี่ยนโฟลเดอร์</button>
      </div>
    {:else if section === 2 && s}
      <div class="card toggles">
        <div class="tg">
          <div class="grow col2">
            <span class="tl" id="tl-n">แจ้งเตือนข้อความใหม่ คำขอส่งไฟล์ และคนใหม่ในวง</span>
            <span class="muted small">ไม่เด้งเมื่อระบบอยู่ในโหมดห้ามรบกวน แต่ยังนับข้อความที่ยังไม่อ่าน · ตอบด่วนได้ด้วย Ctrl+Shift+Space</span>
          </div>
          <button role="switch" aria-checked={s.notifications} aria-labelledby="tl-n" class="sw" class:on={s.notifications} onclick={() => flag("notifications", !s!.notifications)}><span></span></button>
        </div>
      </div>
    {:else if section === 3}
      <div class="card col">
        <span>my-message {version}</span>
        <span class="muted small">แชทและส่งไฟล์ในวง LAN แบบเข้ารหัสต้นทางถึงปลายทาง ไม่มี server ไม่ต้องใช้อินเทอร์เน็ต</span>
        <span class="muted small">port {me.port} (TCP และ UDP) · การค้นหาใช้ mDNS</span>
        {#if s && !s.capture_protection}
          <span class="err">ระบบนี้กันการแคปหน้าจอตอนเปิดข้อความลับไม่ได้</span>
        {/if}
      </div>
    {/if}
  </div>
</div>

<style>
  .set {
    display: flex;
    min-height: 560px;
  }
  nav {
    flex: 0 0 210px;
    padding: 28px 14px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    border-right: 1px solid var(--line);
    background: var(--panel);
  }
  nav h1 {
    font-size: 16px;
    margin: 0 12px 12px;
  }
  nav button {
    min-height: 44px;
    padding: 0 12px;
    border: 0;
    border-radius: 10px;
    background: transparent;
    color: var(--muted);
    text-align: left;
  }
  nav button.on {
    background: var(--raised);
    color: var(--text);
  }
  .closebtn {
    margin-top: auto;
    border: 1px solid var(--line3) !important;
  }
  .body {
    flex: 1;
    min-width: 0;
    padding: 28px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  h2 {
    margin: 0;
    font-size: 22px;
  }
  .status p {
    margin: 0;
  }
  .ok {
    color: var(--accent);
  }
  .card {
    padding: 18px;
    border-radius: 14px;
    background: var(--card);
    border: 1px solid var(--line);
  }
  .idcard {
    display: flex;
    gap: 18px;
    align-items: center;
  }
  .col {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .col2 {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .fp {
    font-size: 12px;
    color: var(--muted);
    line-height: 1.5;
  }
  .btns {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
  }
  .title {
    font-weight: 600;
  }
  .small {
    font-size: 12px;
  }
  p.small {
    margin: 0;
    line-height: 1.6;
  }
  .tone {
    width: 36px;
    height: 36px;
    border-radius: 10px;
    border: 0;
    outline: 2px solid transparent;
    outline-offset: 2px;
  }
  .toggles {
    padding: 4px 18px;
  }
  .tg {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 12px 0;
    border-bottom: 1px solid var(--line);
  }
  .tg:last-child {
    border-bottom: 0;
  }
  .tl {
    font-weight: 500;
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
  .nic {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 48px;
    padding: 0 12px;
    border-radius: 10px;
    border: 1px solid var(--line3);
    background: var(--panel);
    text-align: left;
  }
  .nic.on {
    border-color: var(--accent);
  }
  .radio {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    border: 2px solid var(--line3);
  }
  .nic.on .radio {
    border-color: var(--accent);
    background: var(--accent);
  }
  .chips {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .chip {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 2px 4px 2px 10px;
    border-radius: 99px;
    background: var(--raised);
    font-size: 12px;
  }
  .x {
    width: 28px;
    height: 28px;
    border: 0;
    border-radius: 50%;
    background: transparent;
    color: var(--muted);
  }
</style>

<script lang="ts">
  import { check, type Update } from "@tauri-apps/plugin-updater";
  import { relaunch } from "@tauri-apps/plugin-process";
  import { inTauri, why } from "../api";

  /** Transfers still running: installing restarts the app and cuts them. */
  let { busy = 0 }: { busy?: number } = $props();

  const EVERY = 6 * 60 * 60 * 1000;

  let update = $state<Update | null>(null);
  let hidden = $state(false);
  let phase = $state<"idle" | "downloading" | "installing" | "error">("idle");
  let got = $state(0);
  let total = $state(0);
  let error = $state("");

  async function look() {
    if (phase !== "idle" && phase !== "error") return;
    try {
      const u = await check();
      if (u && u.version !== update?.version) hidden = false;
      update = u;
    } catch {
      // Offline or GitHub unreachable: try again at the next check.
    }
  }

  $effect(() => {
    if (!inTauri) return;
    look();
    const t = setInterval(look, EVERY);
    return () => clearInterval(t);
  });

  async function install() {
    if (!update) return;
    if (busy && !confirm(`ยังส่งไฟล์ค้างอยู่ ${busy} รายการ แอปจะเปิดใหม่และการส่งจะหยุด อัปเดตเลยไหม?`)) return;
    phase = "downloading";
    got = 0;
    total = 0;
    try {
      await update.downloadAndInstall((e) => {
        if (e.event === "Started") total = e.data.contentLength ?? 0;
        else if (e.event === "Progress") got += e.data.chunkLength;
        else if (e.event === "Finished") phase = "installing";
      });
      // Windows closes the app itself to run the installer; elsewhere restart.
      await relaunch();
    } catch (e) {
      phase = "error";
      error = why(e);
    }
  }

  const pct = $derived(total ? Math.min(100, Math.round((got / total) * 100)) : 0);
</script>

{#if update && !hidden}
  <div class="bar" role="status">
    {#if phase === "downloading"}
      <span>กำลังโหลดเวอร์ชัน {update.version}… {total ? `${pct}%` : ""}</span>
      <progress max="100" value={pct}></progress>
    {:else if phase === "installing"}
      <span>กำลังติดตั้ง แอปจะเปิดใหม่เอง…</span>
    {:else}
      <span>
        {#if phase === "error"}
          <b>อัปเดตไม่สำเร็จ:</b> {error}
        {:else}
          มีเวอร์ชันใหม่ <b>{update.version}</b> (ตอนนี้ {update.currentVersion})
        {/if}
      </span>
      <button class="btn small primary" onclick={install}>{phase === "error" ? "ลองอีกครั้ง" : "อัปเดตเลย"}</button>
      <button class="btn small" onclick={() => (hidden = true)}>ไว้ทีหลัง</button>
    {/if}
  </div>
{/if}

<style>
  .bar {
    position: fixed;
    left: 16px;
    bottom: 16px;
    z-index: 40;
    display: flex;
    align-items: center;
    gap: 10px;
    max-width: min(560px, calc(100vw - 32px));
    padding: 10px 12px 10px 14px;
    border: 1px solid var(--accent);
    border-radius: 12px;
    background: var(--panel);
    box-shadow: 0 8px 24px rgb(0 0 0 / 0.35);
    font-size: 13px;
  }
  .bar span {
    flex: 1;
  }
  progress {
    width: 120px;
    accent-color: var(--accent);
  }
</style>

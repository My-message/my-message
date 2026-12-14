<script lang="ts">
  import { call, on, why, type Boot, type Me } from "$lib/api";
  import App from "$lib/components/App.svelte";
  import Dock from "$lib/components/Dock.svelte";
  import Lock from "$lib/components/Lock.svelte";
  import Onboarding from "$lib/components/Onboarding.svelte";
  import Quick from "$lib/components/Quick.svelte";

  const view = new URLSearchParams(location.search).get("view");
  let boot = $state<Boot | null>(null);
  let me = $state<Me | null>(null);

  async function load() {
    // The core may still be starting; retry briefly before giving up.
    for (let i = 0; ; i++) {
      try {
        boot = await call<Boot>("boot_state");
        me = boot.me ?? null;
        return;
      } catch (e) {
        if (i >= 20) {
          boot = { error: why(e) };
          return;
        }
        await new Promise((r) => setTimeout(r, 250));
      }
    }
  }
  $effect(() => {
    if (view) return;
    load();
    const off = on<boolean>("locked", load);
    return () => void off.then((f) => f());
  });
</script>

{#if view === "quick"}
  <Quick />
{:else if view === "dock"}
  <Dock />
{:else if !boot}
  <p class="muted" style="padding:24px">กำลังเปิด…</p>
{:else if boot.error}
  <main style="padding:40px;max-width:640px">
    <h1>เปิด my-message ไม่ได้</h1>
    <p class="err" role="alert">{boot.error}</p>
  </main>
{:else if boot.locked}
  <Lock unlocked={load} />
{:else if me && !boot.onboarded}
  <Onboarding {me} done={(m) => ((me = m), load())} />
{:else if me}
  <App bind:me version={boot.version ?? ""} lock={load} />
{/if}

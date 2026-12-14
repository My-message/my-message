<script lang="ts">
  import { call, why } from "../api";

  let { unlocked }: { unlocked: () => void } = $props();
  let pin = $state("");
  let error = $state("");
  let busy = $state(false);
  let input: HTMLInputElement | undefined = $state();
  $effect(() => input?.focus());

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    busy = true;
    error = "";
    try {
      await call("unlock", { pin });
      pin = "";
      unlocked();
    } catch (e) {
      error = why(e);
      pin = "";
      input?.focus();
    } finally {
      busy = false;
    }
  }
</script>

<main class="lock">
  <form onsubmit={submit}>
    <svg width="40" height="40" viewBox="0 0 24 24" fill="none" stroke="#3DD6B5" stroke-width="1.6" aria-hidden="true"><rect x="5" y="11" width="14" height="10" rx="2"></rect><path d="M8 11V8a4 4 0 018 0v3"></path></svg>
    <h1>my-message ล็อกอยู่</h1>
    <p class="muted">ใส่ PIN เพื่อปลดล็อก ระหว่างล็อกยังรับข้อความได้ แต่จะไม่แสดงเนื้อหา</p>
    <label for="pin" class="sr">PIN</label>
    <input
      id="pin"
      bind:this={input}
      class="field"
      type="password"
      inputmode="numeric"
      autocomplete="current-password"
      bind:value={pin}
      aria-invalid={error ? "true" : undefined}
      aria-describedby={error ? "pin-err" : undefined}
    />
    {#if error}<p id="pin-err" class="err" role="alert">{error}</p>{/if}
    <button class="btn primary" disabled={busy || pin.length < 4}>ปลดล็อก</button>
  </form>
</main>

<style>
  .lock {
    min-height: 100vh;
    display: grid;
    place-items: center;
    padding: 24px;
  }
  form {
    width: min(360px, 100%);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 14px;
    text-align: center;
  }
  h1 {
    margin: 0;
    font-size: 20px;
  }
  p {
    margin: 0;
    line-height: 1.6;
    font-size: 13px;
  }
  input {
    text-align: center;
    font-size: 20px;
    letter-spacing: 0.3em;
  }
  .btn {
    width: 100%;
    height: 44px;
  }
</style>

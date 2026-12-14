<script lang="ts">
  import type { Keyprint, TrustState } from "../api";
  import { initials, personColor } from "../util";
  import KeyprintView from "./Keyprint.svelte";

  let {
    name,
    avatar,
    kp,
    state = "verified",
    size = 36,
    corner = false,
    tone,
  }: {
    name: string;
    avatar: string | null;
    kp: Keyprint;
    state?: TrustState;
    size?: number;
    /** Show the Keyprint at the bottom-right corner. */
    corner?: boolean;
    tone?: number;
  } = $props();

  // Grey ring: not verified yet. Red: key changed. No ring when verified.
  const ring = $derived(
    state === "key_changed" ? "var(--danger)" : state === "verified" ? "transparent" : "#7d8794",
  );
</script>

<span class="wrap" style="width:{size}px;height:{size}px">
  <span
    class="face"
    style="background:{personColor(kp)};font-size:{Math.round(size / 3)}px;box-shadow:0 0 0 2px {ring}"
  >
    {#if avatar}
      <img src={avatar} alt="" />
    {:else}
      <span aria-hidden="true">{initials(name)}</span>
    {/if}
  </span>
  {#if corner}
    <span class="corner">
      <KeyprintView {kp} {tone} size={Math.max(18, Math.round(size * 0.46))} label="Keyprint ของ {name}" />
    </span>
  {/if}
</span>

<style>
  .wrap {
    position: relative;
    flex: none;
    display: inline-block;
  }
  .face {
    position: absolute;
    inset: 0;
    border-radius: 50%;
    color: var(--bg);
    display: grid;
    place-items: center;
    font-weight: 600;
    overflow: hidden;
  }
  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .corner {
    position: absolute;
    right: -6px;
    bottom: -6px;
  }
</style>

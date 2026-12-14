<script lang="ts">
  import type { Keyprint } from "../api";
  import { kpColors } from "../util";

  let {
    kp,
    size = 40,
    tone,
    label,
  }: { kp: Keyprint; size?: number; tone?: number; label?: string } = $props();
  const colors = $derived(kpColors(kp, tone));
  const gap = $derived(size >= 120 ? 4 : 1);
  const pad = $derived(Math.max(3, Math.round(size / 10)));
</script>

<div
  class="kp"
  role={label ? "img" : undefined}
  aria-label={label}
  aria-hidden={label ? undefined : "true"}
  style="width:{size}px;height:{size}px;gap:{gap}px;padding:{pad}px;border-radius:{Math.round(size / 4)}px"
>
  {#each kp.cells as on, i (i)}
    <span style="background:{on ? colors.on : colors.off};border-radius:{size >= 120 ? 5 : 1}px"></span>
  {/each}
</div>

<style>
  .kp {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    grid-template-rows: repeat(7, minmax(0, 1fr));
    background: var(--bg);
    border: 1px solid var(--line2);
    flex: none;
  }
</style>

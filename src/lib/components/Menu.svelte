<script lang="ts" module>
  export interface Item {
    label: string;
    run: () => void;
    checked?: boolean;
  }
</script>

<script lang="ts">
  // A small menu under the button that opened it. Esc or a click outside
  // closes it and gives focus back to that button.
  import { onMount, tick } from "svelte";

  let { label, items, close, align = "left" }: { label: string; items: Item[]; close: () => void; align?: "left" | "right" } = $props();
  let el: HTMLDivElement;
  let opener: HTMLElement | null = null;

  onMount(() => {
    opener = document.activeElement as HTMLElement | null;
    tick().then(() => el.querySelector<HTMLElement>("button")?.focus());
    const outside = (e: PointerEvent) => {
      if (!el.contains(e.target as Node) && !opener?.contains(e.target as Node)) close();
    };
    document.addEventListener("pointerdown", outside, true);
    return () => document.removeEventListener("pointerdown", outside, true);
  });

  function done(back = true) {
    close();
    if (back) opener?.focus();
  }

  function key(e: KeyboardEvent) {
    const all = [...el.querySelectorAll<HTMLElement>("button")];
    const i = all.indexOf(document.activeElement as HTMLElement);
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      done();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      all[(i + (e.key === "ArrowDown" ? 1 : all.length - 1)) % all.length]?.focus();
    }
  }
</script>

<div class="menu {align}" role="menu" aria-label={label} tabindex="-1" bind:this={el} onkeydown={key}>
  {#each items as it (it.label)}
    {#if it.checked === undefined}
      <button type="button" role="menuitem" onclick={() => { done(); it.run(); }}>{it.label}</button>
    {:else}
      <button type="button" role="menuitemradio" aria-checked={it.checked} onclick={() => { done(); it.run(); }}>{it.label}</button>
    {/if}
  {/each}
</div>

<style>
  .menu {
    position: absolute;
    top: calc(100% + 6px);
    z-index: 30;
    display: flex;
    flex-direction: column;
    min-width: 220px;
    padding: 4px;
    border: 1px solid var(--line3);
    border-radius: 10px;
    background: var(--raised);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.4);
  }
  .left {
    left: 0;
  }
  .right {
    right: 0;
  }
  button {
    padding: 8px 10px;
    border: 0;
    border-radius: 6px;
    background: none;
    color: var(--text);
    font-size: 13px;
    text-align: left;
    white-space: nowrap;
  }
  button:hover,
  button:focus-visible {
    background: var(--card);
    outline: none;
  }
  [aria-checked="true"]::after {
    content: " ✓";
    color: var(--accent);
  }
</style>

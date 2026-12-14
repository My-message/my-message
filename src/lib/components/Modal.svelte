<script lang="ts">
  // Native <dialog>: focus stays inside, Esc closes, focus returns after.
  import type { Snippet } from "svelte";

  let {
    label,
    close,
    width = "560px",
    top = false,
    children,
  }: { label: string; close: () => void; width?: string; top?: boolean; children: Snippet } = $props();

  let el: HTMLDialogElement | undefined = $state();
  $effect(() => {
    el?.showModal();
    return () => el?.close();
  });
</script>

<dialog
  bind:this={el}
  aria-label={label}
  class:top
  style="--w:{width}"
  oncancel={(e) => {
    e.preventDefault();
    close();
  }}
  onclick={(e) => {
    if (e.target === el) close();
  }}
>
  <div class="inner">
    {@render children()}
  </div>
</dialog>

<style>
  dialog {
    width: min(var(--w), 94vw);
    max-height: 88vh;
    padding: 0;
    border: 1px solid var(--line3);
    border-radius: 14px;
    background: var(--bg);
    color: var(--text);
    overflow: auto;
  }
  dialog.top {
    margin-top: 12vh;
  }
  dialog::backdrop {
    background: rgba(5, 7, 10, 0.7);
  }
  .inner {
    display: contents;
  }
</style>

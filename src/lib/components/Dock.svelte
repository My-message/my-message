<script lang="ts">
  // Floating mode: a slim always-on-top strip of the people online, with
  // their photos; click one to open the chat in the main window.
  import { call, on, type Contact } from "../api";
  import Avatar from "./Avatar.svelte";

  let contacts = $state<Contact[]>([]);
  let locked = $state(false);

  async function load() {
    const b = await call<any>("boot_state");
    locked = !!b.locked;
    contacts = locked ? [] : (await call<Contact[]>("contacts")).filter((c) => c.presence !== "offline");
  }
  $effect(() => {
    load();
    const offs = [on("core", load), on("presence", load), on("locked", load)];
    return () => offs.forEach((o) => o.then((f) => f()));
  });
</script>

<main class="dock" data-tauri-drag-region aria-label="โหมดลอยตัว">
  <span class="grip" data-tauri-drag-region aria-hidden="true">⋮⋮</span>
  {#if locked}
    <span class="muted small">ล็อก</span>
  {:else}
    {#each contacts.slice(0, 6) as c (c.id)}
      <button class="p" aria-label="แชทกับ {c.name}{c.unread ? ` ยังไม่อ่าน ${c.unread}` : ''}" title={c.name} onclick={() => call("open_chat", { contact: c.id })}>
        <Avatar name={c.name} avatar={c.avatar} kp={c.keyprint} state={c.state} size={40} />
        {#if c.unread}<span class="badge" aria-hidden="true">{c.unread}</span>{/if}
      </button>
    {/each}
  {/if}
  <button class="close" aria-label="ปิดโหมดลอยตัว" onclick={() => call("show_window", { label: "dock", show: false })}>×</button>
</main>

<style>
  .dock {
    height: 100vh;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    padding: 8px 0;
    background: var(--card);
    border: 1px solid var(--line3);
    border-radius: 38px;
  }
  .grip {
    color: var(--muted);
    font-size: 10px;
    cursor: move;
  }
  .p {
    position: relative;
    padding: 0;
    border: 0;
    background: none;
    line-height: 0;
    border-radius: 50%;
  }
  .badge {
    position: absolute;
    top: -4px;
    right: -6px;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    border-radius: 99px;
    background: var(--danger);
    color: #1a0b0c;
    font-size: 11px;
    font-weight: 600;
    line-height: 18px;
  }
  .close {
    margin-top: auto;
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: 50%;
    background: transparent;
    color: var(--muted);
    font-size: 18px;
  }
  .small {
    font-size: 11px;
  }
</style>

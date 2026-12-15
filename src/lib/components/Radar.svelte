<script lang="ts">
  import type { Contact } from "../api";
  import { radarSpot, STATE } from "../util";
  import Avatar from "./Avatar.svelte";

  let {
    contacts,
    selected,
    dropTarget = null,
    pick,
    picked = [],
    picking = false,
    toggle = () => {},
  }: {
    contacts: Contact[];
    selected: number | null;
    /** Contact a file is being dragged over. */
    dropTarget?: number | null;
    pick: (id: number) => void;
    picked?: number[];
    picking?: boolean;
    toggle?: (id: number) => void;
  } = $props();

  function click(e: MouseEvent, id: number) {
    if (picking || e.ctrlKey || e.metaKey) toggle(id);
    else pick(id);
  }

  // Offline people are not on the radar: it shows who is in range now.
  const visible = $derived(contacts.filter((c) => c.presence !== "offline"));
</script>

<div class="radar" role="group" aria-label="เรดาร์คนในวง LAN">
  <svg viewBox="0 0 200 200" aria-hidden="true">
    <circle cx="100" cy="100" r="96" fill="#0F141B" stroke="#1E2530"></circle>
    <circle cx="100" cy="100" r="66" fill="none" stroke="#1E2530"></circle>
    <circle cx="100" cy="100" r="36" fill="none" stroke="#1E2530"></circle>
    <path class="sweep" d="M100 100 L100 4 A96 96 0 0 1 183 52 Z" fill="#3DD6B5" opacity=".08"></path>
    <circle cx="100" cy="100" r="5" fill="#3DD6B5"></circle>
  </svg>
  {#each visible as c, i (c.id)}
    {@const p = radarSpot(c, i, visible.length)}
    <button
      class="dot"
      class:sel={c.id === selected}
      class:drop={c.id === dropTarget}
      class:picked={picked.includes(c.id)}
      data-drop-contact={c.id}
      style="left:{p.x}%;top:{p.y}%"
      aria-label="{picking ? "เลือก" : "แชทกับ"} {c.name} · {STATE[c.state].short}{c.unread ? ` · ยังไม่อ่าน ${c.unread}` : ''}{c.pending ? ` · รอส่ง ${c.pending}` : ''}"
      aria-pressed={picking ? picked.includes(c.id) : c.id === selected}
      onclick={(e) => click(e, c.id)}
    >
      <Avatar name={c.name} avatar={c.avatar} kp={c.keyprint} state={c.state} size={38} />
      {#if c.unread}<span class="badge" aria-hidden="true">{c.unread}</span>{/if}
      {#if c.pending}<span class="waiting" aria-hidden="true">{c.pending}</span>{/if}
      {#if c.id === dropTarget}<span class="tip">ปล่อยเพื่อส่งให้ {c.name}</span>{/if}
    </button>
  {/each}
  {#if visible.length === 0}
    <p class="empty">ยังไม่เห็นใครในวง LAN<br />ถ้าเครือข่ายบล็อก mDNS ให้เพิ่ม subnet ในหน้าตั้งค่า</p>
  {/if}
</div>

<style>
  .radar {
    position: relative;
    width: 100%;
    aspect-ratio: 1 / 1;
    max-width: 260px;
    align-self: center;
  }
  svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
  .sweep {
    transform-origin: 100px 100px;
    animation: spin 6s linear infinite;
  }
  @media (prefers-reduced-motion: reduce) {
    .sweep {
      animation: none;
    }
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .dot {
    position: absolute;
    transform: translate(-50%, -50%);
    padding: 0;
    border: 2px solid transparent;
    border-radius: 50%;
    background: none;
    line-height: 0;
  }
  .dot.sel {
    border-color: var(--text);
  }
  .dot.picked {
    border-color: var(--accent);
    box-shadow: 0 0 0 4px rgba(61, 214, 181, 0.35);
  }
  .dot.drop {
    border-color: var(--accent);
    box-shadow: 0 0 0 8px rgba(61, 214, 181, 0.18);
  }
  .waiting {
    position: absolute;
    bottom: -6px;
    right: -8px;
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 99px;
    background: var(--warn);
    color: #1a1305;
    font-size: 11px;
    font-weight: 600;
    line-height: 18px;
    text-align: center;
  }
  .badge {
    position: absolute;
    top: -6px;
    right: -8px;
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 99px;
    background: var(--danger);
    color: #1a0b0c;
    font-size: 11px;
    font-weight: 600;
    line-height: 18px;
  }
  .tip {
    position: absolute;
    bottom: 46px;
    left: 50%;
    transform: translateX(-50%);
    white-space: nowrap;
    padding: 4px 10px;
    border-radius: 99px;
    background: var(--accent);
    color: var(--bg);
    font-size: 12px;
    font-weight: 600;
    line-height: 1.4;
  }
  .empty {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    text-align: center;
    margin: 0;
    padding: 30px;
    font-size: 12px;
    color: var(--muted);
    line-height: 1.6;
  }
</style>

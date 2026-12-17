<script lang="ts">
  import type { Contact } from "../api";
  import { PRESENCE, STATE } from "../util";
  import { isQuiet } from "../quiet";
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
    dropTarget?: number | null;
    pick: (id: number) => void;
    /** People chosen for a message to several people. */
    picked?: number[];
    /** Choosing people: a click toggles instead of opening the chat. */
    picking?: boolean;
    toggle?: (id: number) => void;
  } = $props();

  function click(e: MouseEvent, id: number) {
    if (picking || e.ctrlKey || e.metaKey) toggle(id);
    else pick(id);
  }
</script>

<ul class="list" aria-label="รายชื่อ">
  {#each contacts as c (c.id)}
    <li>
      <button
        class="row"
        class:sel={c.id === selected}
        class:drop={c.id === dropTarget}
        class:picked={picked.includes(c.id)}
        data-drop-contact={c.id}
        aria-current={!picking && c.id === selected ? "true" : undefined}
        aria-pressed={picking ? picked.includes(c.id) : undefined}
        onclick={(e) => click(e, c.id)}
      >
        {#if picking}
          <span class="check" aria-hidden="true">{picked.includes(c.id) ? "✓" : ""}</span>
        {/if}
        <Avatar name={c.name} avatar={c.avatar} kp={c.keyprint} state={c.state} size={36} />
        <span class="text">
          <span class="name">{c.name}{#if isQuiet(c.muted_until, Date.now())}<span class="muted-icon" title="ปิดเสียงอยู่"> 🔕<span class="sr"> ปิดเสียงอยู่</span></span>{/if}</span>
          <span class="sub">
            {c.department ? `${c.department} · ` : ""}<span
              class="pres {c.presence}"
              aria-hidden="true"
            ></span>{PRESENCE[c.presence]}
          </span>
        </span>
        {#if c.pending}
          <span class="pending" title="รอส่ง {c.pending} รายการ"
            ><svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" aria-hidden="true"><circle cx="12" cy="12" r="9"></circle><path d="M12 7v5l3 2"></path></svg
            >{c.pending}<span class="sr"> รายการรอส่ง</span></span
          >
        {/if}
        {#if c.unread}
          <span class="unread">{c.unread}<span class="sr"> ข้อความยังไม่อ่าน</span></span>
        {/if}
        <span class="badge" style="--c:{STATE[c.state].color}">
          {#if c.state === "verified"}✓ {:else if c.state === "key_changed"}! {/if}{STATE[c.state].short}
        </span>
      </button>
      {#if c.collision !== null}
        <p class="warn" role="note">ชื่อซ้ำกับคนที่ยืนยันแล้ว ระวังคนปลอมตัว</p>
      {/if}
    </li>
  {/each}
</ul>

<style>
  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .row {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 52px;
    padding: 6px 10px;
    border: 1px solid transparent;
    border-radius: 10px;
    background: transparent;
    text-align: left;
  }
  .row:hover {
    background: #151b24;
  }
  .row.sel {
    background: var(--raised);
  }
  .row.drop {
    border-color: var(--accent);
  }
  .row.picked {
    background: rgba(61, 214, 181, 0.12);
    border-color: rgba(61, 214, 181, 0.45);
  }
  .check {
    width: 18px;
    height: 18px;
    flex: none;
    border-radius: 5px;
    border: 1.5px solid var(--soft);
    display: grid;
    place-items: center;
    font-size: 12px;
    font-weight: 700;
    color: var(--bg);
  }
  .picked .check {
    background: var(--accent);
    border-color: var(--accent);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .name {
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sub {
    font-size: 12px;
    color: var(--muted);
  }
  .pres {
    display: inline-block;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    margin-right: 4px;
    vertical-align: 1px;
    background: #5b6574;
  }
  .pres.online {
    background: var(--accent);
  }
  .pres.away {
    background: var(--warn);
  }
  .pending {
    height: 20px;
    padding: 0 6px;
    border-radius: 99px;
    border: 1px solid var(--warn);
    color: var(--warn);
    font-size: 11px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    gap: 3px;
  }
  .unread {
    min-width: 20px;
    height: 20px;
    padding: 0 6px;
    border-radius: 99px;
    background: var(--danger);
    color: #1a0b0c;
    font-size: 11px;
    font-weight: 600;
    display: grid;
    place-items: center;
  }
  .badge {
    flex: none;
    font-size: 11px;
    padding: 2px 8px;
    border-radius: 99px;
    border: 1px solid var(--c);
    color: var(--c);
  }
  .warn {
    margin: 2px 10px 6px 58px;
    font-size: 12px;
    color: #ff8a7d;
  }
</style>

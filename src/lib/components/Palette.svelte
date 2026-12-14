<script lang="ts">
  import type { Contact } from "../api";
  import { matches } from "../util";
  import Avatar from "./Avatar.svelte";

  export interface Command {
    label: string;
    run: () => void;
  }

  let {
    contacts,
    commands,
    pick,
    close,
  }: {
    contacts: Contact[];
    commands: Command[];
    pick: (id: number) => void;
    close: () => void;
  } = $props();

  let q = $state("");
  let active = $state(0);
  let input: HTMLInputElement | undefined = $state();

  type Item = { kind: "contact"; c: Contact } | { kind: "command"; cmd: Command };
  const items = $derived.by((): Item[] => {
    if (q.startsWith(">")) {
      const needle = q.slice(1).trim();
      return commands
        .filter((c) => c.label.includes(needle))
        .map((cmd) => ({ kind: "command", cmd }));
    }
    const people: Item[] = contacts.filter((c) => matches(c, q)).map((c) => ({ kind: "contact", c }));
    const cmds: Item[] = q.trim()
      ? commands.filter((c) => c.label.includes(q.trim())).map((cmd) => ({ kind: "command", cmd }))
      : [];
    return [...people, ...cmds];
  });

  $effect(() => {
    void q;
    active = 0;
  });
  $effect(() => input?.focus());

  function choose(i: Item) {
    close();
    if (i.kind === "contact") pick(i.c.id);
    else i.cmd.run();
  }

  function key(e: KeyboardEvent) {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      active = Math.min(items.length - 1, active + 1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      active = Math.max(0, active - 1);
    } else if (e.key === "Enter" && items[active]) {
      e.preventDefault();
      choose(items[active]);
    }
  }
</script>

<div class="p">
  <label for="q" class="sr">ค้นหาคนหรือคำสั่ง</label>
  <input
    id="q"
    bind:this={input}
    bind:value={q}
    onkeydown={key}
    placeholder="พิมพ์ชื่อคน หรือ > สำหรับคำสั่ง"
    role="combobox"
    aria-expanded="true"
    aria-controls="palette-list"
    aria-activedescendant={items.length ? `pi-${active}` : undefined}
    autocomplete="off"
  />
  <ul id="palette-list" role="listbox" aria-label="ผลการค้นหา">
    {#each items as it, i (i)}
      <li
        id="pi-{i}"
        role="option"
        aria-selected={i === active}
        class:active={i === active}
        onclick={() => choose(it)}
        onmousemove={() => (active = i)}
        onkeydown={() => {}}
      >
        {#if it.kind === "contact"}
          <Avatar name={it.c.name} avatar={it.c.avatar} kp={it.c.keyprint} state={it.c.state} size={28} />
          <span class="grow">{it.c.name}</span>
          <span class="muted">{it.c.department}</span>
        {:else}
          <span class="cmd" aria-hidden="true">&gt;</span>
          <span class="grow">{it.cmd.label}</span>
        {/if}
      </li>
    {:else}
      <li class="none">ไม่พบ</li>
    {/each}
  </ul>
  <div class="hint">↑↓ เลือก · Enter เปิด · Esc ปิด · พิมพ์ &gt; เพื่อดูคำสั่ง เช่น ส่งไฟล์, เปลี่ยนสถานะ, แสดงลายนิ้วมือของฉัน</div>
</div>

<style>
  .p {
    background: var(--card);
  }
  input {
    width: 100%;
    height: 52px;
    padding: 0 18px;
    border: 0;
    border-bottom: 1px solid var(--line2);
    background: transparent;
    font-size: 16px;
  }
  input:focus-visible {
    outline: none;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: 50vh;
    overflow: auto;
  }
  li {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 44px;
    padding: 0 10px;
    border-radius: 8px;
    cursor: pointer;
  }
  li.active {
    background: var(--raised);
    box-shadow: inset 2px 0 0 var(--accent);
  }
  .grow {
    flex: 1;
  }
  .muted {
    font-size: 12px;
  }
  .cmd {
    width: 28px;
    text-align: center;
    color: var(--accent);
    font-family: var(--mono);
  }
  .none {
    color: var(--muted);
    cursor: default;
  }
  .hint {
    padding: 8px 18px 12px;
    font-size: 12px;
    color: var(--muted);
  }
</style>

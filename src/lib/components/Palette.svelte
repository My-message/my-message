<script lang="ts">
  import { call, type Contact, type SearchHit } from "../api";
  import { matches, searchQuery, time } from "../util";
  import Avatar from "./Avatar.svelte";

  export interface Command {
    label: string;
    run: () => void;
  }

  let {
    contacts,
    commands,
    pick,
    openMessage,
    close,
  }: {
    contacts: Contact[];
    commands: Command[];
    pick: (id: number) => void;
    /** Open the chat with `contact` at message `id` (a search hit). */
    openMessage: (contact: number, id: string) => void;
    close: () => void;
  } = $props();

  let q = $state("");
  let active = $state(0);
  let input: HTMLInputElement | undefined = $state();

  // Messages found in every chat, searched a moment after typing stops.
  // Answers to an older query are dropped when they arrive late.
  let hits = $state<SearchHit[]>([]);
  let searching = $state(false);
  let searchError = $state("");
  let generation = 0;
  $effect(() => {
    const term = q.startsWith(">") ? null : searchQuery(q);
    const mine = ++generation;
    searchError = "";
    if (!term) {
      hits = [];
      searching = false;
      return;
    }
    searching = true;
    const t = setTimeout(() => {
      call<SearchHit[]>("search_messages", { query: term })
        .then((h) => {
          if (mine === generation) hits = h;
        })
        .catch((e) => {
          if (mine !== generation) return;
          hits = [];
          searchError = `ค้นข้อความไม่ได้: ${e}`;
        })
        .finally(() => {
          if (mine === generation) searching = false;
        });
    }, 150);
    return () => clearTimeout(t);
  });

  type Item =
    | { kind: "contact"; c: Contact }
    | { kind: "command"; cmd: Command }
    | { kind: "message"; h: SearchHit; c: Contact };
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
    const found: Item[] = hits.flatMap((h) => {
      const c = contacts.find((c) => c.id === h.contact);
      return c ? [{ kind: "message" as const, h, c }] : [];
    });
    return [...people, ...cmds, ...found];
  });

  $effect(() => {
    void q;
    active = 0;
  });
  $effect(() => input?.focus());

  function choose(i: Item) {
    close();
    if (i.kind === "contact") pick(i.c.id);
    else if (i.kind === "message") openMessage(i.c.id, i.h.id);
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
  <label for="q" class="sr">ค้นหาคน ข้อความ หรือคำสั่ง</label>
  <input
    id="q"
    bind:this={input}
    bind:value={q}
    onkeydown={key}
    placeholder="พิมพ์ชื่อคน ข้อความที่จะหา หรือ > สำหรับคำสั่ง"
    role="combobox"
    aria-expanded="true"
    aria-controls="palette-list"
    aria-activedescendant={items.length ? `pi-${active}` : undefined}
    autocomplete="off"
  />
  <ul id="palette-list" role="listbox" aria-label="ผลการค้นหา">
    {#each items as it, i (i)}
      {#if it.kind === "message" && items[i - 1]?.kind !== "message"}
        <li role="presentation" class="sect">ข้อความ</li>
      {/if}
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
        {:else if it.kind === "message"}
          {@const h = it.h}
          <Avatar name={it.c.name} avatar={it.c.avatar} kp={it.c.keyprint} state={it.c.state} size={28} />
          <span class="grow hit">
            <span class="who">{it.c.name}</span>
            <span class="snip"
              >{h.outgoing ? "คุณ: " : ""}{h.snippet.slice(0, h.match_start)}<mark
                >{h.snippet.slice(h.match_start, h.match_start + h.match_len)}</mark
              >{h.snippet.slice(h.match_start + h.match_len)}</span
            >
          </span>
          <span class="muted">{time(h.created_at)}</span>
        {:else}
          <span class="cmd" aria-hidden="true">&gt;</span>
          <span class="grow">{it.cmd.label}</span>
        {/if}
      </li>
    {:else}
      {#if !searching && !searchError}<li class="none">ไม่พบ</li>{/if}
    {/each}
    {#if searching && !hits.length}
      <li class="none" role="presentation">กำลังค้นข้อความ…</li>
    {:else if searchError}
      <li class="none" role="presentation">{searchError}</li>
    {/if}
  </ul>
  <div class="hint">↑↓ เลือก · Enter เปิด · Esc ปิด · พิมพ์ 2 ตัวขึ้นไปเพื่อค้นข้อความในทุกแชท · พิมพ์ &gt; เพื่อดูคำสั่ง เช่น ส่งไฟล์, เปลี่ยนสถานะ</div>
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
  .sect {
    min-height: 28px;
    padding: 8px 10px 2px;
    font-size: 12px;
    font-weight: 600;
    color: var(--muted);
    cursor: default;
  }
  .hit {
    display: flex;
    flex-direction: column;
    min-width: 0;
    padding: 4px 0;
  }
  .who {
    font-size: 12px;
    color: var(--muted);
  }
  .snip {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .hint {
    padding: 8px 18px 12px;
    font-size: 12px;
    color: var(--muted);
  }
</style>

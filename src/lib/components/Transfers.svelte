<script lang="ts">
  import { call, why, type Contact, type Transfer } from "../api";
  import { size } from "../util";
  import Avatar from "./Avatar.svelte";

  let {
    transfers,
    contacts,
    verify,
    close,
  }: {
    transfers: Transfer[];
    contacts: Contact[];
    verify: (id: number) => void;
    close: () => void;
  } = $props();

  let error = $state("");
  const who = (id: number) => contacts.find((c) => c.id === id);
  const offers = $derived(transfers.filter((t) => !t.outgoing && t.status === "offered"));
  const rest = $derived(transfers.filter((t) => !(!t.outgoing && t.status === "offered")));

  async function act(id: string, action: string) {
    error = "";
    try {
      await call("transfer_action", { id, action });
    } catch (e) {
      error = why(e);
    }
  }

  async function cancelWaiting(id: string) {
    error = "";
    try {
      await call("cancel_outbox_file", { id });
    } catch (e) {
      error = why(e);
    }
  }

  const REASON: Record<string, string> = {
    declined: "ถูกปฏิเสธ",
    busy: "อีกฝ่ายมีคำขอค้างเยอะ",
    bad_name: "ชื่อไฟล์ไม่ถูกต้อง",
    hash: "ไฟล์ไม่ตรงกับต้นทาง",
    disk: "อ่านหรือเขียนไฟล์ไม่ได้",
    protocol: "ข้อมูลผิดรูปแบบ",
    timeout: "การเชื่อมต่อไม่กลับมาใน 10 นาที",
  };

  function line(t: Transfer) {
    const pct = t.total ? Math.floor((t.done / t.total) * 100) : 100;
    const dir = t.outgoing ? "ส่ง" : "รับ";
    switch (t.status) {
      case "queued":
        return { text: "รอส่ง · จะส่งเมื่ออีกฝ่ายออนไลน์", color: "#F5B84A", pct: 0 };
      case "source_gone":
        return { text: "ส่งไม่ได้ · ไฟล์ต้นทางหายหรือถูกแก้ไข", color: "#FF8A7D", pct: 0 };
      case "expired":
        return { text: "ส่งไม่สำเร็จ · รอเกิน 7 วัน", color: "#FF8A7D", pct: 0 };
      case "offered":
        return { text: t.outgoing ? "รออีกฝ่ายกดรับ" : "รอคุณกดรับ", color: "#F5B84A", pct };
      case "active":
        return { text: `กำลัง${dir} ${pct}%`, color: t.outgoing ? "#3DD6B5" : "#7FB8FF", pct };
      case "paused":
        return { text: "หยุดชั่วคราว", color: "#9AA4B2", pct };
      case "done":
        return { text: "เสร็จแล้ว · hash ตรง", color: "#8FE3A1", pct: 100 };
      case "rejected":
        return { text: REASON[t.reason ?? ""] ?? "ถูกปฏิเสธ", color: "#FF8A7D", pct };
      case "failed":
        return { text: `ล้มเหลว · ${REASON[t.reason ?? ""] ?? ""}`, color: "#FF8A7D", pct };
      default:
        return { text: "ยกเลิกแล้ว", color: "#9AA4B2", pct };
    }
  }
</script>

<div class="tc">
  <div class="top">
    <h1>ศูนย์ส่งไฟล์</h1>
    <span class="muted">ส่งตรงถึงกันในวง LAN · เข้ารหัสตลอดทาง</span>
    <button class="btn small close" onclick={close} aria-label="ปิดศูนย์ส่งไฟล์">ปิด</button>
  </div>
  <p class="muted tip">ลากไฟล์จากเครื่องไปปล่อยบนคนในเรดาร์ หรือในห้องแชท เพื่อส่งได้ทันที</p>

  {#each offers as t (t.id)}
    {@const c = who(t.contact)}
    <div class="offer" role="group" aria-label="คำขอส่งไฟล์จาก {c?.name}">
      <div class="row">
        {#if c}<Avatar name={c.name} avatar={c.avatar} kp={c.keyprint} state={c.state} size={32} />{/if}
        <span class="what"><b>{c?.name ?? "ไม่ทราบชื่อ"}</b> ต้องการส่ง <b>{t.name}</b>
          {t.files > 1 ? `(${t.files} ไฟล์, ${size(t.total)})` : `(${size(t.total)})`}</span>
      </div>
      {#if c && c.state !== "verified"}
        <span class="note">ยังไม่ได้ยืนยันตัวตนกับคนนี้ ไฟล์จะไม่ถูกรับจนกว่าคุณจะกดรับ</span>
      {/if}
      <div class="row">
        <button class="btn warn" onclick={() => act(t.id, "accept")}>รับไฟล์</button>
        <button class="btn ghost" onclick={() => act(t.id, "reject")}>ปฏิเสธ</button>
        {#if c && c.state !== "verified"}
          <button class="btn link" onclick={() => verify(c.id)}>ยืนยันตัวตนก่อน</button>
        {/if}
      </div>
    </div>
  {/each}

  {#if error}<p class="err" role="alert">{error}</p>{/if}

  <ul class="items" aria-label="รายการส่งและรับไฟล์">
    {#each rest as t (t.id)}
      {@const l = line(t)}
      {@const c = who(t.contact)}
      <li class="item">
        <div class="row">
          <span class="dot" style="background:{l.color}" aria-hidden="true"></span>
          <span class="name">{t.name}{t.files > 1 ? ` (โฟลเดอร์ ${t.files} ไฟล์)` : ""}</span>
          <span class="muted small">{t.outgoing ? "ถึง" : "จาก"} {c?.name ?? "?"}</span>
        </div>
        <div
          class="bar"
          role="progressbar"
          aria-label="ความคืบหน้า {t.name}"
          aria-valuenow={l.pct}
          aria-valuemin="0"
          aria-valuemax="100"
        >
          <div style="width:{l.pct}%;background:{l.color}"></div>
        </div>
        <div class="row mono small">
          <span class="grow">{t.status === "done" || t.outbox ? size(t.total) : `${size(t.done)} / ${size(t.total)}`}</span>
          {#if t.status === "active"}<span>{t.rate ? `${size(t.rate)}/s` : "…"}</span>{/if}
          <span style="color:{l.color}">{l.text}</span>
        </div>
        {#if t.outbox}
          <div class="row">
            <button class="btn small" aria-label="{t.status === 'queued' ? 'ยกเลิก' : 'ลบ'} {t.name} ออกจากรายการรอส่ง" onclick={() => cancelWaiting(t.id)}
              >{t.status === "queued" ? "ยกเลิก" : "ลบออก"}</button
            >
          </div>
        {:else if t.status === "active" || t.status === "paused" || (t.outgoing && t.status === "offered")}
          <div class="row">
            {#if t.status === "active"}
              <button class="btn small" onclick={() => act(t.id, "pause")}>หยุดชั่วคราว</button>
            {:else if t.status === "paused"}
              <button class="btn small" onclick={() => act(t.id, "resume")}>ส่งต่อ</button>
            {/if}
            <button class="btn small" onclick={() => act(t.id, "cancel")}>ยกเลิก</button>
          </div>
        {/if}
      </li>
    {:else}
      <li class="muted small">ยังไม่มีการส่งไฟล์</li>
    {/each}
  </ul>
</div>

<style>
  .tc {
    padding: 28px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .top {
    display: flex;
    align-items: baseline;
    gap: 12px;
    flex-wrap: wrap;
  }
  h1 {
    margin: 0;
    font-size: 20px;
    font-weight: 600;
  }
  .close {
    margin-left: auto;
  }
  .tip {
    margin: 0;
    font-size: 12px;
  }
  .offer {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px 16px;
    border-radius: 12px;
    border: 1px solid var(--warn);
    background: #221b0e;
  }
  .what {
    flex: 1;
    line-height: 1.5;
  }
  .note {
    font-size: 12px;
    color: #e8cf9a;
  }
  .ghost {
    border-color: #5a4a2a;
    color: #e8cf9a;
  }
  .link {
    border: 0;
    color: var(--warn);
  }
  .items {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .item {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 16px;
    border-radius: 12px;
    background: var(--card);
    border: 1px solid var(--line);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
  }
  .name {
    flex: 1;
    min-width: 0;
    font-weight: 500;
    overflow-wrap: anywhere;
  }
  .bar {
    height: 4px;
    border-radius: 99px;
    background: var(--line2);
    overflow: hidden;
  }
  .bar div {
    height: 100%;
  }
  .small {
    font-size: 12px;
    color: var(--muted);
  }
  .grow {
    flex: 1;
  }
</style>

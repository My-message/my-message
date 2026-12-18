// Calls into the Rust shell. Outside Tauri (a plain browser, for design
// checks) a small in-memory mock answers instead, so every screen can be
// previewed and tested without the backend.

import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen } from "@tauri-apps/api/event";
import { mock } from "./mock";

export type TrustState = "new" | "unverified" | "verified" | "key_changed";
export type Presence = "online" | "away" | "offline";

export interface Keyprint {
  cells: boolean[];
  hue: number;
}

export interface Contact {
  id: number;
  name: string;
  department: string;
  state: TrustState;
  presence: Presence;
  fingerprint: string;
  keyprint: Keyprint;
  avatar: string | null;
  collision: number | null;
  pending_fingerprint: string | null;
  old_fingerprint: string | null;
  host: string | null;
  unread: number;
  /** Notifications from this person are off until then (ms), or for good. */
  muted_until?: number | "forever" | null;
  /** Messages and file offers waiting to be sent to this person. */
  pending: number;
  last_at: number;
  composer: "enabled" | "offline" | "key_changed";
}

/** One hit from `search_messages`: the part of the message around the match. */
export interface SearchHit {
  id: string;
  contact: number;
  outgoing: boolean;
  created_at: number;
  snippet: string;
  /** Where the match is in `snippet`, in UTF-16 units (JavaScript indexes). */
  match_start: number;
  match_len: number;
}

export interface Message {
  id: string;
  contact: number;
  outgoing: boolean;
  body: string;
  created_at: number;
  status: "queued" | "sent" | "delivered" | "read" | "failed";
  /** UI only: a burn-after-read secret (body is never filled). */
  secret?: boolean;
  /** Sent by the away auto-reply (ours or theirs). */
  auto?: boolean;
  /** The message this one answers: `mine` when we wrote that one, `text`
   * its start as the reply carried it (shown once the original is gone). */
  reply?: { id: string; mine: boolean; text: string } | null;
  /** Reactions under the message: ours and the contact's (one each). */
  reactions?: { mine: string | null; theirs: string | null } | null;
  /** Pinned on this device: when (ms). */
  pinned_at?: number | null;
  /** Edited after it was sent (shown as "แก้ไขแล้ว"). */
  edited?: boolean;
  /** Taken back by its writer: the body is empty. */
  unsent?: boolean;
  /** Ours: our edit or unsend is waiting, or the other app is too old. */
  change?: "pending" | "refused" | null;
  /** Ours, sent: edit and unsend show until this time (ms). */
  editable_until?: number | null;
}

/** Away and its auto-reply (`away_state`, `set_away`, the `away` event). */
export interface AwayState {
  away: boolean;
  reply_on: boolean;
  message: string;
  default_message: string;
  /** Longest message, in characters. */
  max: number;
}

export interface Me {
  name: string;
  department: string;
  fingerprint: string;
  keyprint: Keyprint;
  tone: number;
  avatar: string | null;
  port: number;
}

export interface Transfer {
  id: string;
  contact: number;
  outgoing: boolean;
  name: string;
  files: number;
  total: number;
  done: number;
  status:
    | "offered"
    | "active"
    | "paused"
    | "done"
    | "rejected"
    | "failed"
    | "cancelled"
    // Outbox only: waiting for an offline person, or given up.
    | "queued"
    | "source_gone"
    | "expired"
    // History only: it had not finished when the app last closed.
    | "interrupted";
  reason?: string | null;
  rate?: number;
  /** A file offer still in the outbox (not yet sent to the person). */
  outbox?: boolean;
  /** `chat_files` only: when it started (ms since epoch). */
  created_at?: number;
  /** `chat_files` only: one image file, complete, shown as a thumbnail. */
  image?: boolean;
}

export interface Settings {
  auto_accept_verified: boolean;
  avatars_verified_only: boolean;
  hidden: boolean;
  notifications: boolean;
  lock_idle: boolean;
  /** Tell others when we type (on by default). */
  share_typing: boolean;
  has_pin: boolean;
  retention_days: number | null;
  download_dir: string;
  interface: string | null;
  interfaces: { name: string; addrs: string[] }[];
  targets: string[];
  capture_protection: boolean;
}

export interface Boot {
  error?: string;
  onboarded?: boolean;
  locked?: boolean;
  me?: Me | null;
  version?: string;
}

export const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  return inTauri ? tauriInvoke<T>(cmd, args) : mock.invoke<T>(cmd, args ?? {});
}

export function on<T>(event: string, f: (payload: T) => void): Promise<() => void> {
  return inTauri ? tauriListen<T>(event, (e) => f(e.payload)) : mock.listen(event, f);
}

/** Text the error came with (commands reject with a string). */
export function why(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
}

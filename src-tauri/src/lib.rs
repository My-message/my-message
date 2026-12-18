//! Desktop shell: commands for the Svelte UI, events from the core, tray,
//! quick-reply shortcut and notifications.

mod core;
mod pasted;
mod pins;
mod quiet;
mod search;

use crate::core::{Core, DEFAULT_AWAY_MESSAGE, MAX_AWAY_MESSAGE, keys, lock};
use app_core::applock;
use app_core::db::{
    Direction, MessageId, MessageStatus, OutboxFile, OutboxStatus, StoredMessage, TransferRecord,
};
use app_core::discovery::{Presence, PresenceEvent, list_interfaces};
use app_core::identity::PublicId;
use app_core::messaging::{Composer, PhotoChange, TransferInfo, UiEvent};
use app_core::transfer::{FailReason, RejectReason, TransferId, TransferStatus};
use app_core::trust::{Contact, ContactId, TrustState};
use base64::Engine;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, WindowEvent};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt as _;

/// What every command gets: the running core, or why it could not start.
type Shared = Result<Arc<Core>, String>;
type Res<T> = Result<T, String>;

fn core(s: &State<'_, Shared>) -> Res<Arc<Core>> {
    s.inner().clone()
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

// ----- conversions -----------------------------------------------------------

fn data_url(webp: &[u8]) -> String {
    format!(
        "data:image/webp;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(webp)
    )
}

fn keyprint(key: &PublicId) -> Value {
    let k = key.keyprint();
    let cells: Vec<bool> = k.cells.iter().flatten().copied().collect();
    json!({ "cells": cells, "hue": k.hue })
}

fn state_name(s: &TrustState) -> &'static str {
    match s {
        TrustState::New => "new",
        TrustState::Unverified => "unverified",
        TrustState::Verified => "verified",
        TrustState::KeyChanged(_) => "key_changed",
    }
}

fn presence_name(p: Presence) -> &'static str {
    match p {
        Presence::Online => "online",
        Presence::Away => "away",
        Presence::Offline => "offline",
    }
}

fn status_name(s: MessageStatus) -> &'static str {
    match s {
        MessageStatus::Sent => "sent",
        MessageStatus::Delivered => "delivered",
        MessageStatus::Read => "read",
        MessageStatus::Failed => "failed",
        MessageStatus::Queued => "queued",
    }
}

fn message(m: &StoredMessage) -> Value {
    json!({
        "id": m.id.to_ulid_string(),
        "contact": m.contact.0,
        "outgoing": m.direction == Direction::Outgoing,
        "body": m.body,
        "created_at": m.created_at,
        "status": status_name(m.status),
        "auto": m.auto,
        "reply": m.reply.as_ref().map(|q| json!({
            "id": q.id.to_ulid_string(),
            "mine": q.mine,
            "text": q.text,
        })),
        "edited": m.edit.edited_at.is_some() && !m.edit.unsent,
        "unsent": m.edit.unsent,
        "change": match m.edit.change {
            app_core::db::Change::None => Value::Null,
            app_core::db::Change::Pending => json!("pending"),
            app_core::db::Change::Refused => json!("refused"),
        },
        // Ours, sent: edit and unsend show until then.
        "editable_until": (m.direction == Direction::Outgoing && !m.auto && !m.edit.unsent)
            .then(|| m.created_at + app_core::messaging::EDIT_WINDOW_MS),
    })
}

fn transfer_status(s: TransferStatus) -> Value {
    let (name, reason) = match s {
        TransferStatus::Offered => ("offered", None),
        TransferStatus::Active => ("active", None),
        TransferStatus::Paused => ("paused", None),
        TransferStatus::Done => ("done", None),
        TransferStatus::Cancelled => ("cancelled", None),
        TransferStatus::Rejected(r) => (
            "rejected",
            Some(match r {
                RejectReason::Declined => "declined",
                RejectReason::Busy => "busy",
                RejectReason::BadName => "bad_name",
                RejectReason::Other => "other",
            }),
        ),
        TransferStatus::Failed(r) => (
            "failed",
            Some(match r {
                FailReason::HashMismatch => "hash",
                FailReason::Disk => "disk",
                FailReason::Protocol => "protocol",
                FailReason::TimedOut => "timeout",
            }),
        ),
    };
    json!({ "status": name, "reason": reason })
}

fn transfer(t: &TransferInfo) -> Value {
    let mut v = json!({
        "id": t.id.to_hex(),
        "contact": t.contact.0,
        "outgoing": t.outgoing,
        "name": t.name,
        "files": t.files,
        "total": t.total,
        "done": t.done,
    });
    if let (Value::Object(o), Value::Object(s)) = (&mut v, transfer_status(t.status)) {
        o.extend(s);
    }
    v
}

fn transfer_id(hex: &str) -> Res<TransferId> {
    let mut id = [0u8; 16];
    if hex.len() != 32 {
        return Err("bad transfer id".into());
    }
    for (i, b) in id.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(err)?;
    }
    Ok(TransferId(id))
}

fn message_id(s: &str) -> Res<MessageId> {
    MessageId::from_ulid_string(s).ok_or_else(|| "bad message id".into())
}

fn contact_json(c: &Core, ct: &Contact, summary: Option<(u32, i64)>) -> Value {
    let profile = c.messenger.profile(ct.id);
    let verified = ct.state == TrustState::Verified;
    let show_photo = verified || !c.flag(keys::AVATARS_VERIFIED_ONLY, false);
    let avatar = show_photo
        .then(|| c.messenger.avatar_path(ct.id))
        .flatten()
        .and_then(|p| std::fs::read(p).ok())
        .map(|b| data_url(&b));
    let (pending, old) = match &ct.state {
        TrustState::KeyChanged(kc) => (
            Some(kc.new_key.fingerprint()),
            Some(kc.old_key.fingerprint()),
        ),
        _ => (None, None),
    };
    let (unread, last_at) = summary.unwrap_or((0, 0));
    json!({
        "id": ct.id.0,
        "name": ct.name,
        "department": profile.as_ref().map(|p| p.department.clone()).unwrap_or_default(),
        "state": state_name(&ct.state),
        "presence": presence_name(c.presence(&ct.key)),
        "fingerprint": ct.key.fingerprint(),
        "keyprint": keyprint(&ct.key),
        "avatar": avatar,
        "collision": c.messenger.name_collision(ct.id).map(|i| i.0),
        "pending_fingerprint": pending,
        "old_fingerprint": old,
        "host": c.address(&ct.key).map(|a| a.ip().to_string()),
        "unread": unread,
        "last_at": last_at,
        "muted_until": c.quiet(&quiet::mute_key(ct.id.0)).json(),
        "pending": c.messenger.pending(ct.id),
        "composer": match c.messenger.composer(ct.id) {
            Composer::Enabled => "enabled",
            Composer::Offline => "offline",
            Composer::KeyChanged => "key_changed",
        },
    })
}

fn me_json(c: &Core) -> Value {
    let p = c.messenger.my_profile().profile;
    json!({
        "name": p.name,
        "department": p.department,
        "fingerprint": c.me.fingerprint(),
        "keyprint": keyprint(&c.me),
        "tone": c.setting(keys::TONE).and_then(|t| t.parse::<u8>().ok()).unwrap_or(0),
        "avatar": c.messenger.my_avatar_webp().map(|b| data_url(&b)),
        "port": c.port,
    })
}

// ----- boot and profile -------------------------------------------------------

#[tauri::command]
fn boot_state(s: State<'_, Shared>) -> Value {
    match s.inner() {
        Err(e) => json!({ "error": e }),
        Ok(c) => json!({
            "onboarded": c.onboarded(),
            "locked": c.is_locked(),
            "me": if c.is_locked() { Value::Null } else { me_json(c) },
            "version": app_core::version(),
        }),
    }
}

#[tauri::command]
fn core_info() -> Value {
    json!({ "version": app_core::version(), "protocol": app_core::PROTOCOL_VERSION })
}

/// Read a photo the user picked, refusing huge files before reading them.
fn read_photo(path: &str) -> Res<Vec<u8>> {
    let len = std::fs::metadata(path).map_err(err)?.len();
    if len > app_core::profile::avatar::MAX_SOURCE_BYTES as u64 {
        return Err("รูปใหญ่เกินไป".into());
    }
    std::fs::read(path).map_err(err)
}

/// What the photo will look like once cropped, shrunk and stripped of
/// metadata: exactly what peers will get.
#[tauri::command]
async fn preview_photo(path: String) -> Res<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = read_photo(&path)?;
        let a =
            app_core::profile::normalize_avatar(&bytes).map_err(|e| format!("ใช้รูปนี้ไม่ได้: {e}"))?;
        Ok(data_url(&a.webp))
    })
    .await
    .map_err(err)?
}

/// First run and later profile edits. `photo_path` sets a new photo,
/// `remove_photo` removes it; neither keeps the current one.
#[tauri::command]
async fn save_profile(
    app: AppHandle,
    name: String,
    department: String,
    tone: u8,
    photo_path: Option<String>,
    remove_photo: bool,
) -> Res<Value> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    let name = app_core::discovery::announce::clean_name(&name);
    if name.is_empty() {
        return Err("ต้องใส่ชื่อ".into());
    }
    let department = app_core::discovery::announce::clean_name(&department);
    let c2 = c.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = photo_path.as_deref().map(read_photo).transpose()?;
        let change = match &bytes {
            Some(b) => PhotoChange::New(b),
            None if remove_photo => PhotoChange::Remove,
            None => PhotoChange::Keep,
        };
        c2.messenger
            .update_my_profile(&name, &department, change)
            .map_err(|e| format!("บันทึกโปรไฟล์ไม่ได้: {e}"))?;
        c2.messenger
            .set_setting(keys::TONE, Some(&tone.min(4).to_string()))
            .map_err(err)?;
        c2.save_profile()
    })
    .await
    .map_err(err)??;
    if c.dir.get().is_some() {
        c.announce();
    } else {
        start_discovery(&app, &c)?;
    }
    Ok(me_json(&c))
}

fn start_discovery(app: &AppHandle, c: &Arc<Core>) -> Res<()> {
    let app = app.clone();
    let c2 = c.clone();
    c.start_discovery(move |e, new_contact| {
        let _ = app.emit("presence", ());
        if new_contact && let PresenceEvent::Up { announcement, .. } = e {
            notify(
                &app,
                &c2,
                None,
                "มีคนใหม่ในวง",
                &format!("{} เข้ามาในวง LAN", announcement.name),
            );
        }
    })
}

// ----- contacts and chat ----------------------------------------------------------

#[tauri::command]
fn contacts(s: State<'_, Shared>) -> Res<Vec<Value>> {
    let c = core(&s)?;
    c.unlocked()?;
    let summaries = c.messenger.chat_summaries().map_err(err)?;
    let mut out: Vec<(i64, Value)> = c
        .messenger
        .contacts()
        .iter()
        .map(|ct| {
            let sm = summaries
                .iter()
                .find(|(id, ..)| *id == ct.id)
                .map(|(_, u, t)| (*u, *t));
            (sm.map_or(0, |s| s.1), contact_json(&c, ct, sm))
        })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.0));
    Ok(out.into_iter().map(|(_, v)| v).collect())
}

#[tauri::command]
fn conversation(s: State<'_, Shared>, contact: u64) -> Res<Vec<Value>> {
    let c = core(&s)?;
    c.unlocked()?;
    let contact = ContactId(contact);
    let mut reactions = c.messenger.reactions(contact).map_err(err)?;
    let pins = pins::parse(c.setting(&pins::key(contact.0)).as_deref());
    Ok(c.messenger
        .conversation(contact)
        .map_err(err)?
        .iter()
        .map(|m| {
            let mut v = message(m);
            if let Some(r) = reactions.remove(&m.id) {
                v["reactions"] = json!({ "mine": r.mine, "theirs": r.theirs });
            }
            // An unsent message keeps no pin: it has nothing to show.
            if !m.edit.unsent
                && let Some(at) = pins.get(&m.id.to_ulid_string())
            {
                v["pinned_at"] = json!(at);
            }
            v
        })
        .collect())
}

/// Pin (`on`) or unpin a message on this device. Returns when it was
/// pinned, or null.
#[tauri::command]
fn pin_message(s: State<'_, Shared>, id: String, on: bool) -> Res<Value> {
    let c = core(&s)?;
    c.unlocked()?;
    let m = c
        .messenger
        .message(message_id(&id)?)
        .map_err(err)?
        .ok_or("ไม่พบข้อความ")?;
    if on && m.edit.unsent {
        return Err("ปักหมุดข้อความที่ยกเลิกการส่งแล้วไม่ได้".into());
    }
    let key = pins::key(m.contact.0);
    // Pins of messages that are gone no longer count against the limit.
    let shown: HashSet<String> = c
        .messenger
        .conversation(m.contact)
        .map_err(err)?
        .iter()
        .filter(|x| !x.edit.unsent)
        .map(|x| x.id.to_ulid_string())
        .collect();
    let now_pins = pins::live(pins::parse(c.setting(&key).as_deref()), |p| {
        shown.contains(p)
    });
    let ulid = m.id.to_ulid_string();
    let p = pins::set(now_pins, &ulid, on, now_ms())?;
    c.messenger
        .set_setting(&key, Some(&pins::encode(&p)))
        .map_err(err)?;
    Ok(p.get(&ulid).map_or(Value::Null, |at| json!(at)))
}

fn edit_error(e: app_core::messaging::SendError) -> String {
    use app_core::messaging::SendError as E;
    match e {
        E::TooLate => "แก้ไขได้ภายใน 15 นาทีหลังส่งเท่านั้น".into(),
        E::NotEditable => "แก้ไขข้อความนี้ไม่ได้".into(),
        E::UnknownMessage => "ไม่พบข้อความ".into(),
        E::EditsUnsupported => "แอปของอีกฝ่ายยังไม่รองรับการแก้ไข".into(),
        E::EmptyEdit => "ข้อความว่าง ถ้าจะลบให้ใช้ ยกเลิกการส่ง".into(),
        other => send_error(other),
    }
}

/// Change the text of one of our messages.
#[tauri::command]
async fn edit_message(app: AppHandle, id: String, body: String) -> Res<Value> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    let id = message_id(&id)?;
    tauri::async_runtime::spawn_blocking(move || {
        c.messenger
            .edit_message(id, &body)
            .map(|m| message(&m))
            .map_err(edit_error)
    })
    .await
    .map_err(err)?
}

/// Take back one of our sent messages on both sides.
#[tauri::command]
async fn unsend_message(app: AppHandle, id: String) -> Res<Value> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    let id = message_id(&id)?;
    tauri::async_runtime::spawn_blocking(move || {
        c.messenger
            .unsend_message(id)
            .map(|m| message(&m))
            .map_err(edit_error)
    })
    .await
    .map_err(err)?
}

/// We are typing to `contact`, or stopped. Best effort: never an error.
#[tauri::command]
async fn typing(app: AppHandle, contact: u64, typing: bool) -> Res<()> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    tauri::async_runtime::spawn_blocking(move || c.messenger.set_typing(ContactId(contact), typing))
        .await
        .map_err(err)
}

/// React to a message with one of the offered emoji; none takes ours back.
#[tauri::command]
async fn react(app: AppHandle, id: String, emoji: Option<String>) -> Res<()> {
    use app_core::messaging::SendError as E;
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    let id = message_id(&id)?;
    tauri::async_runtime::spawn_blocking(move || {
        c.messenger
            .react(id, emoji.as_deref())
            .map(|_| ())
            .map_err(|e| match e {
                E::UnknownMessage => "ไม่พบข้อความ".into(),
                E::ReactionsUnsupported => "แอปของอีกฝ่ายยังไม่รองรับปฏิกิริยา".into(),
                E::BadReaction => "ใช้ได้เฉพาะอีโมจิที่มีให้เลือก".into(),
                other => send_error(other),
            })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn send_text(
    app: AppHandle,
    contact: u64,
    body: String,
    reply_to: Option<String>,
) -> Res<Value> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    let reply_to = reply_to.as_deref().map(message_id).transpose()?;
    tauri::async_runtime::spawn_blocking(move || {
        let to = ContactId(contact);
        match reply_to {
            Some(id) => c.messenger.send_reply(to, &body, id),
            None => c.messenger.send_text(to, &body),
        }
        .map(|m| message(&m))
        .map_err(send_error)
    })
    .await
    .map_err(err)?
}

/// Send the same text to several people: one result per person.
#[tauri::command]
async fn send_text_many(app: AppHandle, contacts: Vec<u64>, body: String) -> Res<Vec<Value>> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    tauri::async_runtime::spawn_blocking(move || {
        let ids: Vec<ContactId> = contacts.into_iter().map(ContactId).collect();
        let res = c
            .messenger
            .send_text_to_many(&ids, &body)
            .map_err(send_error)?;
        Ok(res
            .into_iter()
            .map(|(id, r)| match r {
                Ok(m) => json!({ "contact": id.0, "ok": true, "message": message(&m),
                    "waiting": c.messenger.composer(id) != Composer::Enabled }),
                Err(e) => json!({ "contact": id.0, "ok": false, "error": send_error(e) }),
            })
            .collect())
    })
    .await
    .map_err(err)?
}

fn send_error(e: app_core::messaging::SendError) -> String {
    use app_core::messaging::SendError as E;
    match e {
        E::Offline => "อีกฝ่ายออฟไลน์อยู่ ข้อความลับส่งได้เฉพาะตอนอีกฝ่ายออนไลน์".into(),
        E::QueueFull => "มีข้อความรอส่งหาคนนี้มากเกินไป รอให้อีกฝ่ายกลับมาก่อน".into(),
        E::NotQueued => "ข้อความนี้ไม่ได้รอส่งแล้ว".into(),
        E::TooManyRecipients => {
            format!("ส่งได้ครั้งละไม่เกิน {} คน", app_core::messaging::MAX_RECIPIENTS)
        }
        E::UnknownContact => "ไม่พบคนนี้ในรายชื่อ".into(),
        E::UnknownMessage => "ไม่พบข้อความที่จะตอบ".into(),
        E::KeyChanged => "กุญแจของคนนี้เปลี่ยน ต้องตัดสินใจก่อนส่ง".into(),
        E::TooLong => "ข้อความยาวเกินไป".into(),
        E::SecretUnsupported => "แอปของอีกฝ่ายยังไม่รองรับข้อความลับ".into(),
        E::Unsupported => "แอปของอีกฝ่ายยังไม่รองรับการส่งไฟล์".into(),
        other => other.to_string(),
    }
}

#[tauri::command]
fn cancel_message(s: State<'_, Shared>, id: String) -> Res<()> {
    let c = core(&s)?;
    c.unlocked()?;
    c.messenger
        .cancel_message(message_id(&id)?)
        .map(|_| ())
        .map_err(send_error)
}

#[tauri::command]
fn retry_message(s: State<'_, Shared>, id: String) -> Res<Value> {
    let c = core(&s)?;
    c.unlocked()?;
    c.messenger
        .retry_message(message_id(&id)?)
        .map(|m| message(&m))
        .map_err(send_error)
}

#[tauri::command]
async fn mark_read(app: AppHandle, contact: u64) -> Res<()> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    tauri::async_runtime::spawn_blocking(move || {
        c.messenger.mark_read(ContactId(contact)).map(|_| ())
    })
    .await
    .map_err(err)?
    .map_err(send_error)
}

// ----- verification ------------------------------------------------------------

#[tauri::command]
fn verify_info(s: State<'_, Shared>, contact: u64) -> Res<Value> {
    let c = core(&s)?;
    c.unlocked()?;
    let id = ContactId(contact);
    let ct = c.messenger.contact(id).ok_or("no such contact")?;
    Ok(json!({
        "contact": contact_json(&c, &ct, None),
        "code": c.messenger.verification_code(id),
        "my_fingerprint": c.me.fingerprint(),
    }))
}

#[tauri::command]
fn mark_verified(s: State<'_, Shared>, contact: u64) -> Res<()> {
    let c = core(&s)?;
    c.unlocked()?;
    c.messenger
        .mark_verified(ContactId(contact))
        .map_err(|_| "ยืนยันไม่ได้ในสถานะนี้".to_string())?;
    c.apply_settings();
    Ok(())
}

#[tauri::command]
fn accept_new_key(s: State<'_, Shared>, contact: u64) -> Res<()> {
    let c = core(&s)?;
    c.unlocked()?;
    c.messenger
        .accept_new_key(ContactId(contact))
        .map_err(send_error)
}

// ----- files ---------------------------------------------------------------------

#[tauri::command]
async fn send_files(app: AppHandle, contact: u64, paths: Vec<String>) -> Res<String> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    if paths.is_empty() {
        return Err("ไม่มีไฟล์".into());
    }
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    tauri::async_runtime::spawn_blocking(move || {
        c.messenger
            .send_files(ContactId(contact), &paths)
            .map(|id| id.to_hex())
            .map_err(send_error)
    })
    .await
    .map_err(err)?
}

/// An image pasted into the chat with `contact`: kept as a PNG in the app's
/// data folder and sent like any file (queued while they are offline).
/// `stamp` is the sender's local time, `YYYY-MM-DD HH.MM.SS`.
#[tauri::command]
async fn send_pasted_image(
    app: AppHandle,
    contact: u64,
    data: String,
    stamp: String,
) -> Res<String> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    if !pasted::valid_stamp(&stamp) {
        return Err("bad stamp".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let png = pasted::to_png(&data)?;
        let dir = pasted::dir(&c.data_dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("บันทึกภาพไม่ได้: {e}"))?;
        let path = pasted::free_path(&dir, &stamp);
        std::fs::write(&path, png).map_err(|e| format!("บันทึกภาพไม่ได้: {e}"))?;
        match c
            .messenger
            .send_files(ContactId(contact), std::slice::from_ref(&path))
        {
            Ok(id) => Ok(id.to_hex()),
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                Err(send_error(e))
            }
        }
    })
    .await
    .map_err(err)?
}

/// Everything sent to or received from one person, for their chat: live
/// transfers, the history of earlier ones, and offers still waiting.
#[tauri::command]
fn chat_files(s: State<'_, Shared>, contact: u64) -> Res<Vec<Value>> {
    let c = core(&s)?;
    c.unlocked()?;
    let history = c.messenger.transfer_history().map_err(err)?;
    Ok(chat_file_list(
        ContactId(contact),
        &history,
        &c.messenger.transfers(),
        &c.messenger.outbox(),
        now_ms(),
    ))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// One list, oldest first, each id once. A live transfer has the newest
/// status; the history adds the time and anything from before a restart.
fn chat_file_list(
    who: ContactId,
    history: &[TransferRecord],
    live: &[TransferInfo],
    outbox: &[OutboxFile],
    now: i64,
) -> Vec<Value> {
    let live: HashMap<[u8; 16], &TransferInfo> = live
        .iter()
        .filter(|t| t.contact == who)
        .map(|t| (t.id.0, t))
        .collect();
    let mut seen = HashSet::new();
    let mut out: Vec<(i64, Value)> = Vec::new();
    for r in history.iter().filter(|r| r.contact == who) {
        seen.insert(r.id);
        let v = match live.get(&r.id) {
            Some(t) => transfer(t),
            None => json!({
                "id": TransferId(r.id).to_hex(),
                "contact": who.0,
                "outgoing": r.outgoing,
                "name": r.name,
                "files": null,
                "total": r.size,
                "done": r.done_bytes,
                "status": history_status(r.status),
                "reason": null,
            }),
        };
        out.push((r.created_at, v));
    }
    for (id, t) in &live {
        if !seen.contains(id) {
            out.push((now, transfer(t)));
        }
    }
    for f in outbox.iter().filter(|f| f.contact == who) {
        out.push((f.created_at, outbox_file(f)));
    }
    out.sort_by_key(|(at, _)| *at);
    out.into_iter()
        .map(|(at, mut v)| {
            let image = v["status"] == "done"
                && v["files"].as_u64().is_none_or(|n| n == 1)
                && v["name"].as_str().is_some_and(pasted::looks_like_image);
            v["created_at"] = json!(at);
            v["image"] = json!(image);
            v
        })
        .collect()
}

/// Status of a transfer known only from the history. One that had not
/// finished stopped when the app last closed.
fn history_status(code: u8) -> &'static str {
    match code {
        3 => "done",
        4 => "rejected",
        5 => "failed",
        6 => "cancelled",
        _ => "interrupted",
    }
}

/// Where the history says a transfer's file is (the source for one we
/// sent, the received copy otherwise).
fn transfer_path(c: &Core, id: &str) -> Res<PathBuf> {
    path_in(&c.messenger.transfer_history().map_err(err)?, id)
}

fn path_in(history: &[TransferRecord], id: &str) -> Res<PathBuf> {
    let id = transfer_id(id)?.0;
    history
        .iter()
        .find(|r| r.id == id)
        .ok_or_else(|| "ไม่พบไฟล์นี้".to_string())?
        .local_path
        .clone()
        .map(PathBuf::from)
        .ok_or_else(|| "ไม่พบไฟล์".to_string())
}

/// Where a file in the chat is, if it can be forwarded: it finished
/// sending or arriving and is still there.
fn forwardable(history: &[TransferRecord], id: &str) -> Res<PathBuf> {
    let tid = transfer_id(id)?.0;
    let done = history
        .iter()
        .find(|r| r.id == tid)
        .is_some_and(|r| history_status(r.status) == "done");
    if !done {
        return Err("ส่งต่อได้เฉพาะไฟล์ที่ส่งหรือรับเสร็จแล้ว".into());
    }
    match path_in(history, id) {
        Ok(p) if p.exists() => Ok(p),
        Ok(_) | Err(_) => Err("ไม่พบไฟล์ อาจถูกย้ายหรือลบไปแล้ว".into()),
    }
}

/// Send a file from a chat on to other people, from where it is on this
/// device: one result per person, as `send_files_many` gives.
#[tauri::command]
async fn forward_file(app: AppHandle, id: String, contacts: Vec<u64>) -> Res<Vec<Value>> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    let path = forwardable(&c.messenger.transfer_history().map_err(err)?, &id)?;
    send_files_many(app, contacts, vec![path.to_string_lossy().into_owned()]).await
}

/// Stored messages containing `query`, newest first: from everyone (at most
/// 50) or from one person (at most 1,000). Each hit carries the part of the
/// message around the match and where the match is in it, in UTF-16 units.
#[tauri::command]
async fn search_messages(app: AppHandle, query: String, contact: Option<u64>) -> Res<Vec<Value>> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    let Some(q) = search::query(&query).map(str::to_owned) else {
        return Ok(Vec::new());
    };
    let limit = if contact.is_some() { 1000 } else { 50 };
    // A search reads the whole table: keep it off the main thread.
    tauri::async_runtime::spawn_blocking(move || {
        let hits = c
            .messenger
            .search(&q, contact.map(ContactId), limit)
            .map_err(err)?;
        Ok(hits
            .iter()
            .filter_map(|m| {
                let s = search::snippet(&m.body, &q)?;
                Some(json!({
                    "id": m.id.to_ulid_string(),
                    "contact": m.contact.0,
                    "outgoing": m.direction == Direction::Outgoing,
                    "created_at": m.created_at,
                    "snippet": s.text,
                    "match_start": s.start,
                    "match_len": s.len,
                }))
            })
            .collect())
    })
    .await
    .map_err(err)?
}

/// A small picture of an image in the chat, or `null` when the file is gone.
/// Only files in the transfer history can be read this way.
#[tauri::command]
async fn image_thumb(app: AppHandle, id: String) -> Res<Option<String>> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    let path = match transfer_path(&c, &id) {
        Ok(p) => p,
        Err(e) if e == "ไม่พบไฟล์" => return Ok(None),
        Err(e) => return Err(e),
    };
    tauri::async_runtime::spawn_blocking(move || Ok(pasted::thumbnail(&path).map(|w| data_url(&w))))
        .await
        .map_err(err)?
}

/// Open an image from the chat with the system's viewer. Images only:
/// anything else someone sent could be a program.
#[tauri::command]
fn open_file(app: AppHandle, id: String) -> Res<()> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    let path = transfer_path(&c, &id)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
    if !name.as_deref().is_some_and(pasted::looks_like_image) {
        return Err("เปิดได้เฉพาะไฟล์ภาพ".into());
    }
    if !path.is_file() {
        return Err("ไม่พบไฟล์".into());
    }
    app.opener()
        .open_path(path.display().to_string(), None::<&str>)
        .map_err(|e| format!("เปิดไฟล์ไม่ได้: {e}"))
}

/// Delete history past the retention setting, and pasted images as old,
/// except those still waiting to be sent. At start, hourly and when the
/// setting changes.
fn purge_history(c: &Core) {
    let _ = c.messenger.purge_expired();
    if let Ok(Some(cutoff)) = c.messenger.retention_cutoff() {
        let keep: HashSet<PathBuf> = c
            .messenger
            .outbox()
            .into_iter()
            .filter(|f| f.status == OutboxStatus::Waiting)
            .flat_map(|f| f.picked.into_iter().map(PathBuf::from))
            .collect();
        pasted::purge(&pasted::dir(&c.data_dir), cutoff, &keep);
    }
}

/// Offer the same files to several people: one result per person.
#[tauri::command]
async fn send_files_many(
    app: AppHandle,
    contacts: Vec<u64>,
    paths: Vec<String>,
) -> Res<Vec<Value>> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    if paths.is_empty() {
        return Err("ไม่มีไฟล์".into());
    }
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    tauri::async_runtime::spawn_blocking(move || {
        let ids: Vec<ContactId> = contacts.into_iter().map(ContactId).collect();
        let res = c
            .messenger
            .send_files_to_many(&ids, &paths)
            .map_err(send_error)?;
        let outbox: Vec<[u8; 16]> = c.messenger.outbox().iter().map(|f| f.id).collect();
        Ok(res
            .into_iter()
            .map(|(id, r)| match r {
                Ok(t) => json!({ "contact": id.0, "ok": true, "id": t.to_hex(),
                    "waiting": outbox.contains(&t.0) }),
                Err(e) => json!({ "contact": id.0, "ok": false, "error": send_error(e) }),
            })
            .collect())
    })
    .await
    .map_err(err)?
}

#[tauri::command]
fn transfers(s: State<'_, Shared>) -> Res<Vec<Value>> {
    let c = core(&s)?;
    c.unlocked()?;
    // Waiting file offers first (newest first), then real transfers.
    let mut out: Vec<Value> = c.messenger.outbox().iter().rev().map(outbox_file).collect();
    let mut v = c.messenger.transfers();
    v.reverse();
    out.extend(v.iter().map(transfer));
    Ok(out)
}

/// A file offer waiting for an offline contact, shaped like a transfer.
fn outbox_file(f: &app_core::db::OutboxFile) -> Value {
    let name = f
        .picked
        .first()
        .and_then(|p| std::path::Path::new(p).file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    json!({
        "id": TransferId(f.id).to_hex(),
        "contact": f.contact.0,
        "outgoing": true,
        "name": name,
        "files": f.files.len(),
        "total": f.files.iter().map(|s| s.size).sum::<u64>(),
        "done": 0,
        "status": match f.status {
            OutboxStatus::Waiting => "queued",
            OutboxStatus::SourceGone => "source_gone",
            OutboxStatus::Expired => "expired",
        },
        "outbox": true,
    })
}

#[tauri::command]
fn cancel_outbox_file(s: State<'_, Shared>, id: String) -> Res<()> {
    let c = core(&s)?;
    c.unlocked()?;
    c.messenger
        .cancel_outbox_file(transfer_id(&id)?.0)
        .map_err(send_error)
}

#[tauri::command]
async fn transfer_action(app: AppHandle, id: String, action: String) -> Res<()> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    let id = transfer_id(&id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let m = &c.messenger;
        match action.as_str() {
            "accept" => m.accept_transfer(id, &c.download_dir()),
            "reject" => m.reject_transfer(id),
            "pause" => m.pause_transfer(id),
            "resume" => m.resume_transfer(id),
            "cancel" => m.cancel_transfer(id),
            _ => return Err("unknown action".to_string()),
        }
        .map_err(send_error)
    })
    .await
    .map_err(err)?
}

// ----- secrets -------------------------------------------------------------------

#[tauri::command]
async fn send_secret(app: AppHandle, contact: u64, body: String) -> Res<String> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    tauri::async_runtime::spawn_blocking(move || {
        c.messenger
            .send_secret(ContactId(contact), &body)
            .map(|id| id.to_ulid_string())
            .map_err(send_error)
    })
    .await
    .map_err(err)?
}

/// Show a secret while the user holds the button. Turns on screen-capture
/// protection where the OS allows it.
#[tauri::command]
fn reveal_secret(s: State<'_, Shared>, window: WebviewWindow, id: String) -> Res<Value> {
    let c = core(&s)?;
    c.unlocked()?;
    let protected = set_capture_protection(window, true).unwrap_or(false);
    let text = c.messenger.reveal_secret(message_id(&id)?);
    Ok(json!({ "text": text.map(|t| t.as_str().to_owned()), "protected": protected }))
}

#[tauri::command]
fn hide_secret(s: State<'_, Shared>, window: WebviewWindow, id: String) -> Res<()> {
    let c = core(&s)?;
    c.messenger.hide_secret(message_id(&id)?);
    let _ = set_capture_protection(window, false);
    Ok(())
}

/// Block screen capture of the window while a secret message is shown
/// (Windows `SetWindowDisplayAffinity`, macOS `sharingType = none`).
/// Returns `false` where the OS cannot do it (Linux), so the UI shows the
/// warning the spec asks for.
#[tauri::command]
fn set_capture_protection(window: WebviewWindow, enabled: bool) -> Res<bool> {
    if !app_core::messaging::capture_protection_supported() {
        return Ok(false);
    }
    window.set_content_protected(enabled).map_err(err)?;
    Ok(true)
}

// ----- settings, network, lock ---------------------------------------------------

#[tauri::command]
fn settings(s: State<'_, Shared>) -> Res<Value> {
    let c = core(&s)?;
    c.unlocked()?;
    let d = c.dir.get();
    Ok(json!({
        "auto_accept_verified": c.flag(keys::AUTO_ACCEPT, false),
        "avatars_verified_only": c.flag(keys::AVATARS_VERIFIED_ONLY, false),
        "hidden": c.flag(keys::HIDDEN, false),
        "notifications": c.flag(keys::NOTIFY, true),
        "lock_idle": c.flag(keys::LOCK_IDLE, false),
        "share_typing": c.flag(keys::SHARE_TYPING, true),
        "has_pin": c.setting(keys::PIN).is_some(),
        "retention_days": c.messenger.retention_days().map_err(err)?,
        "download_dir": c.download_dir().display().to_string(),
        "interface": c.setting(keys::INTERFACE),
        "interfaces": list_interfaces().unwrap_or_default().iter().map(|i| json!({
            "name": i.name,
            "addrs": i.addrs.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "targets": d.map(|d| d.targets().iter().map(|t| t.to_string()).collect::<Vec<_>>())
            .unwrap_or_default(),
        "capture_protection": app_core::messaging::capture_protection_supported(),
    }))
}

#[tauri::command]
fn set_flag(s: State<'_, Shared>, key: String, on: bool) -> Res<()> {
    let c = core(&s)?;
    c.unlocked()?;
    let k = match key.as_str() {
        "auto_accept_verified" => keys::AUTO_ACCEPT,
        "avatars_verified_only" => keys::AVATARS_VERIFIED_ONLY,
        "hidden" => keys::HIDDEN,
        "notifications" => keys::NOTIFY,
        "lock_idle" => keys::LOCK_IDLE,
        "share_typing" => keys::SHARE_TYPING,
        _ => return Err("unknown setting".into()),
    };
    c.messenger
        .set_setting(k, Some(if on { "1" } else { "0" }))
        .map_err(err)?;
    c.apply_settings();
    Ok(())
}

// ----- do not disturb and mutes ---------------------------------------------

/// The tray's "ห้ามรบกวน" item, ticked while do not disturb is on.
struct DndMenu(CheckMenuItem<tauri::Wry>);

fn dnd_json(c: &Core) -> Value {
    let q = c.quiet(quiet::DND);
    json!({ "until": match q { quiet::Quiet::Until(t) => json!(t), _ => Value::Null },
        "forever": q == quiet::Quiet::Forever })
}

/// After do not disturb changed (or was looked at): tick the tray, tell
/// every window.
fn dnd_changed(app: &AppHandle, c: &Core) -> Value {
    if let Some(m) = app.try_state::<DndMenu>() {
        let _ = m.0.set_checked(c.quiet(quiet::DND).is_on());
    }
    let v = dnd_json(c);
    let _ = app.emit("dnd", v.clone());
    v
}

/// Do not disturb as it stands now. Also puts the tray tick right once a
/// timed one has ended.
#[tauri::command]
fn dnd_state(app: AppHandle) -> Res<Value> {
    let c = core(&app.state::<Shared>())?;
    if let Some(m) = app.try_state::<DndMenu>() {
        let _ = m.0.set_checked(c.quiet(quiet::DND).is_on());
    }
    Ok(dnd_json(&c))
}

/// Do not disturb until `until` (ms), for good (`forever`), or off.
#[tauri::command]
fn set_dnd(app: AppHandle, until: Option<i64>, forever: bool) -> Res<Value> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    let v = quiet::Quiet::request(until, forever, now_ms())?;
    c.messenger
        .set_setting(quiet::DND, v.as_deref())
        .map_err(err)?;
    Ok(dnd_changed(&app, &c))
}

/// Mute `contact` until `until` (ms), for good (`forever`), or unmute.
/// Returns the new `muted_until`.
#[tauri::command]
fn set_mute(app: AppHandle, contact: u64, until: Option<i64>, forever: bool) -> Res<Value> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    c.messenger
        .contact(ContactId(contact))
        .ok_or("ไม่พบคนนี้ในรายชื่อ")?;
    let v = quiet::Quiet::request(until, forever, now_ms())?;
    let key = quiet::mute_key(contact);
    c.messenger.set_setting(&key, v.as_deref()).map_err(err)?;
    let _ = app.emit("presence", ());
    Ok(c.quiet(&key).json())
}

/// The tray item: do not disturb until turned off, or off. Works while the
/// app is locked, since it shows nothing.
fn toggle_dnd(app: &AppHandle) {
    let Ok(c) = core(&app.state::<Shared>()) else {
        return;
    };
    let on = !c.quiet(quiet::DND).is_on();
    if c.messenger
        .set_setting(quiet::DND, on.then_some("forever"))
        .is_ok()
    {
        dnd_changed(app, &c);
    }
}

// ----- away ------------------------------------------------------------------

/// The tray's "ไม่อยู่" item, kept to tick it when away changes elsewhere.
struct AwayMenu(CheckMenuItem<tauri::Wry>);

fn away_json(c: &Core) -> Value {
    let (away, reply_on, message) = c.away();
    json!({ "away": away, "reply_on": reply_on, "message": message,
        "default_message": DEFAULT_AWAY_MESSAGE, "max": MAX_AWAY_MESSAGE })
}

/// The auto-reply as it will be sent, or why it cannot be.
fn away_message(text: &str) -> Res<String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("ใส่ข้อความตอบกลับก่อน".into());
    }
    if t.chars().count() > MAX_AWAY_MESSAGE {
        return Err(format!("ข้อความตอบกลับยาวได้ไม่เกิน {MAX_AWAY_MESSAGE} ตัวอักษร"));
    }
    Ok(t.to_owned())
}

/// After away changed: put it to work, tick the tray, tell every window.
fn away_changed(app: &AppHandle, c: &Core) {
    c.apply_away();
    if let Some(m) = app.try_state::<AwayMenu>() {
        let _ = m.0.set_checked(c.away().0);
    }
    let _ = app.emit("away", away_json(c));
}

#[tauri::command]
fn away_state(s: State<'_, Shared>) -> Res<Value> {
    let c = core(&s)?;
    c.unlocked()?;
    Ok(away_json(&c))
}

/// Set away (or back) and the auto-reply. The message is checked only when
/// the auto-reply is on; with it off the stored message is kept as it was.
#[tauri::command]
fn set_away(app: AppHandle, away: bool, reply_on: bool, message: String) -> Res<Value> {
    let c = core(&app.state::<Shared>())?;
    c.unlocked()?;
    let message = if reply_on {
        Some(away_message(&message)?)
    } else {
        None
    };
    let flag = |on: bool| Some(if on { "1" } else { "0" });
    let m = &c.messenger;
    if let Some(text) = &message {
        m.set_setting(keys::AWAY_MESSAGE, Some(text)).map_err(err)?;
    }
    m.set_setting(keys::AWAY_REPLY, flag(reply_on))
        .map_err(err)?;
    m.set_setting(keys::AWAY, flag(away)).map_err(err)?;
    away_changed(&app, &c);
    Ok(away_json(&c))
}

/// The tray item: away or back, keeping the stored auto-reply. Works while
/// the app is locked, since it shows nothing.
fn toggle_away(app: &AppHandle) {
    let Ok(c) = core(&app.state::<Shared>()) else {
        return;
    };
    let away = !c.away().0;
    if c.messenger
        .set_setting(keys::AWAY, Some(if away { "1" } else { "0" }))
        .is_ok()
    {
        away_changed(app, &c);
    }
}

/// The argument the OS passes when it starts the app at login.
const AUTOSTART_ARG: &str = "--autostart";

/// Whether the OS starts the app at login. Read from the OS every time: the
/// person can turn it off outside the app (Task Manager › Startup).
#[tauri::command]
fn autostart_state(app: AppHandle) -> Res<bool> {
    app.autolaunch()
        .is_enabled()
        .map_err(|e| format!("อ่านสถานะการเปิดเองไม่ได้: {e}"))
}

/// Turns launch at login on or off and returns the state the OS now reports.
#[tauri::command]
fn set_autostart(app: AppHandle, on: bool) -> Res<bool> {
    core(&app.state::<Shared>())?.unlocked()?;
    let m = app.autolaunch();
    let done = if on { m.enable() } else { m.disable() };
    done.map_err(|e| format!("ตั้งค่าการเปิดเองไม่ได้: {e}"))?;
    autostart_state(app.clone())
}

#[tauri::command]
fn set_retention(s: State<'_, Shared>, days: Option<u32>) -> Res<()> {
    let c = core(&s)?;
    c.unlocked()?;
    c.messenger.set_retention_days(days).map_err(err)?;
    purge_history(&c);
    Ok(())
}

#[tauri::command]
fn set_download_dir(s: State<'_, Shared>, dir: String) -> Res<()> {
    let c = core(&s)?;
    c.unlocked()?;
    if !PathBuf::from(&dir).is_dir() {
        return Err("ไม่พบโฟลเดอร์นี้".into());
    }
    c.messenger
        .set_setting(keys::DOWNLOAD_DIR, Some(&dir))
        .map_err(err)?;
    c.apply_settings();
    Ok(())
}

#[tauri::command]
fn set_interface(s: State<'_, Shared>, name: Option<String>) -> Res<()> {
    let c = core(&s)?;
    c.unlocked()?;
    c.messenger
        .set_setting(keys::INTERFACE, name.as_deref())
        .map_err(err)?;
    if let Some(d) = c.dir.get() {
        d.set_interface(name).map_err(err)?;
    }
    Ok(())
}

#[tauri::command]
fn set_target(s: State<'_, Shared>, target: String, add: bool) -> Res<()> {
    let c = core(&s)?;
    c.unlocked()?;
    let d = c.dir.get().ok_or("ยังไม่ได้เริ่มค้นหาคนในวง")?;
    let t: app_core::discovery::Target = target.trim().parse().map_err(|e| match e {
        app_core::discovery::TargetError::TooLarge { max } => {
            format!("subnet ใหญ่เกินไป ใหญ่สุดคือ /{max}")
        }
        _ => "ต้องเป็น IPv4 หรือ subnet เช่น 10.20.5.0/24".to_string(),
    })?;
    if add {
        d.add_target(&t.to_string()).map_err(err)?;
        d.probe_now();
    } else {
        d.remove_target(&t);
    }
    let list: Vec<String> = d.targets().iter().map(|t| t.to_string()).collect();
    c.messenger
        .set_setting(keys::TARGETS, Some(&list.join(",")))
        .map_err(err)
}

#[tauri::command]
fn set_pin(s: State<'_, Shared>, pin: Option<String>) -> Res<()> {
    let c = core(&s)?;
    c.unlocked()?;
    let stored = match pin {
        Some(p) => Some(applock::hash_pin(&p).map_err(|_| "PIN ต้องเป็นตัวเลข 4-32 หลัก")?),
        None => None,
    };
    c.messenger
        .set_setting(keys::PIN, stored.as_deref())
        .map_err(err)
}

#[tauri::command]
fn lock_now(app: AppHandle) -> Res<bool> {
    let c = core(&app.state::<Shared>())?;
    if c.setting(keys::PIN).is_none() {
        return Ok(false);
    }
    c.locked.store(true, Ordering::SeqCst);
    let _ = app.emit("locked", true);
    Ok(true)
}

#[tauri::command]
fn unlock(app: AppHandle, pin: String) -> Res<()> {
    let c = core(&app.state::<Shared>())?;
    let Some(stored) = c.setting(keys::PIN) else {
        c.locked.store(false, Ordering::SeqCst);
        return Ok(());
    };
    lock(&c.attempts)
        .try_unlock(&pin, &stored, Instant::now())
        .map_err(|e| match e {
            applock::LockError::Wait(s) => format!("ใส่ผิดหลายครั้ง รออีก {s} วินาที"),
            applock::LockError::Wrong => "PIN ไม่ถูกต้อง".into(),
            other => other.to_string(),
        })?;
    c.locked.store(false, Ordering::SeqCst);
    let _ = app.emit("locked", false);
    Ok(())
}

#[tauri::command]
fn export_backup(s: State<'_, Shared>, path: String, password: String) -> Res<()> {
    let c = core(&s)?;
    c.unlocked()?;
    if password.chars().count() < 8 {
        return Err("รหัสผ่านต้องยาวอย่างน้อย 8 ตัวอักษร".into());
    }
    let (id, _) = app_core::identity::load_or_create(&app_core::identity::KeychainStore::default())
        .map_err(err)?;
    let blob = id.export_backup(&password).map_err(err)?;
    std::fs::write(path, blob).map_err(err)
}

// ----- windows: quick reply and dock ----------------------------------------------

#[tauri::command]
fn quick_target(s: State<'_, Shared>) -> Res<Value> {
    let c = core(&s)?;
    if c.is_locked() {
        return Ok(json!({ "locked": true }));
    }
    let Some(id) = *lock(&c.last_sender) else {
        return Ok(Value::Null);
    };
    let ct = c.messenger.contact(id).ok_or("no such contact")?;
    let last = c
        .messenger
        .conversation(id)
        .map_err(err)?
        .into_iter()
        .rev()
        .find(|m| m.direction == Direction::Incoming);
    Ok(json!({
        "contact": contact_json(&c, &ct, None),
        "last": last.as_ref().map(message),
    }))
}

#[tauri::command]
fn show_window(app: AppHandle, label: String, show: bool) -> Res<()> {
    let w = app.get_webview_window(&label).ok_or("no such window")?;
    if show {
        w.show().map_err(err)?;
        let _ = w.unminimize();
        w.set_focus().map_err(err)?;
    } else {
        w.hide().map_err(err)?;
    }
    Ok(())
}

/// Open the main window on a chat (from the dock or a notification).
#[tauri::command]
fn open_chat(app: AppHandle, contact: u64) -> Res<()> {
    show_window(app.clone(), "main".into(), true)?;
    app.emit_to("main", "open-chat", contact).map_err(err)
}

fn toggle_quick(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("quick") {
        if w.is_visible().unwrap_or(false) {
            let _ = w.hide();
        } else {
            let _ = w.center();
            let _ = w.show();
            let _ = w.set_focus();
            let _ = app.emit_to("quick", "quick-open", ());
        }
    }
}

// ----- events and notifications -----------------------------------------------------

/// Show a system notification about `from` (or about nobody in particular),
/// unless notifications are off, do not disturb is on or `from` is muted.
fn notify(app: &AppHandle, c: &Core, from: Option<ContactId>, title: &str, body: &str) {
    if !c.flag(keys::NOTIFY, true) {
        return;
    }
    let mute = from.map_or(quiet::Quiet::Off, |id| c.quiet(&quiet::mute_key(id.0)));
    if !quiet::should_notify(c.quiet(quiet::DND), mute) {
        return;
    }
    // A focused window already shows the message, unless it is locked: then
    // it shows only the PIN screen and the banner is the only sign.
    let main_focused = app
        .get_webview_window("main")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false);
    if main_focused && !c.is_locked() {
        return;
    }
    // While locked, say only that something arrived.
    let (title, body) = if c.is_locked() {
        ("my-message", "มีข้อความใหม่")
    } else {
        (title, body)
    };
    // The OS drops banners while Do Not Disturb / Focus is on; the unread
    // counts still go up because they come from the database.
    let mut b = app.notification().builder().title(title).body(body);
    if let Some(icon) = notify_icon(app) {
        b = b.icon(icon);
    }
    let _ = b.show();
}

/// Linux banners look the icon up by the app's name in the icon theme. An
/// AppImage installs no theme icon, so the banner showed a "missing" sign;
/// give it a file path instead (the spec allows that), written once to the
/// cache directory. Other systems take the icon from the app bundle.
#[cfg(target_os = "linux")]
fn notify_icon(app: &AppHandle) -> Option<String> {
    static PATH: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let dir = app.path().app_cache_dir().ok()?;
        std::fs::create_dir_all(&dir).ok()?;
        let file = dir.join("notify-icon.png");
        std::fs::write(&file, include_bytes!("../icons/128x128@2x.png")).ok()?;
        Some(file.to_string_lossy().into_owned())
    })
    .clone()
}

#[cfg(not(target_os = "linux"))]
fn notify_icon(_app: &AppHandle) -> Option<String> {
    None
}

fn forward_events(app: AppHandle, c: Arc<Core>) {
    let Some(rx) = c.take_events() else { return };
    std::thread::spawn(move || {
        while let Ok(e) = rx.recv() {
            let name = |id: ContactId| {
                c.messenger
                    .contact(id)
                    .map(|ct| ct.name)
                    .unwrap_or_default()
            };
            let payload = match &e {
                UiEvent::Message(m) => {
                    *lock(&c.last_sender) = Some(m.contact);
                    notify(
                        &app,
                        &c,
                        Some(m.contact),
                        &name(m.contact),
                        &format!("{}\n(Ctrl+Shift+Space เพื่อตอบ)", m.body),
                    );
                    json!({ "kind": "message", "message": message(m) })
                }
                // Ours: into the chat like a message we sent, no notification.
                UiEvent::AutoReplied(m) => json!({ "kind": "message", "message": message(m) }),
                // Replaced in the chat, never notified.
                UiEvent::MessageChanged(m) => json!({ "kind": "changed", "message": message(m) }),
                // Live only: never notified or stored.
                UiEvent::Typing { contact, typing } => {
                    json!({ "kind": "typing", "contact": contact.0, "typing": typing })
                }
                // Never notified, and never counted as unread.
                UiEvent::Reaction {
                    contact,
                    id,
                    mine,
                    emoji,
                } => json!({ "kind": "reaction", "contact": contact.0,
                    "id": id.to_ulid_string(), "mine": mine, "emoji": emoji }),
                UiEvent::Status {
                    contact,
                    id,
                    status,
                } => json!({ "kind": "status", "contact": contact.0,
                    "id": id.to_ulid_string(), "status": status_name(*status) }),
                UiEvent::SecretReceived {
                    contact,
                    id,
                    created_at,
                } => {
                    notify(
                        &app,
                        &c,
                        Some(*contact),
                        &name(*contact),
                        "ส่งข้อความลับมา กดค้างเพื่ออ่านในแอป",
                    );
                    json!({ "kind": "secret", "contact": contact.0,
                        "id": id.to_ulid_string(), "created_at": created_at })
                }
                UiEvent::SecretOpened { contact, id } | UiEvent::SecretBurned { contact, id } => {
                    json!({ "kind": "secret_gone", "contact": contact.0, "id": id.to_ulid_string() })
                }
                UiEvent::TransferOffered(t) => {
                    notify(
                        &app,
                        &c,
                        Some(t.contact),
                        &name(t.contact),
                        &format!("ต้องการส่ง {} ({} ไฟล์)", t.name, t.files),
                    );
                    json!({ "kind": "transfers" })
                }
                UiEvent::TransferProgress {
                    id,
                    done,
                    total,
                    bytes_per_sec,
                } => json!({ "kind": "progress", "id": id.to_hex(), "done": done,
                    "total": total, "rate": bytes_per_sec }),
                UiEvent::TransferRefusedName { contact, path } => json!({
                    "kind": "bad_name", "contact": contact.0, "path": path }),
                UiEvent::TransferReceived { .. }
                | UiEvent::Transfer { .. }
                | UiEvent::TransferResumed { .. } => json!({ "kind": "transfers" }),
                UiEvent::OutboxChanged(contact) => {
                    json!({ "kind": "outbox", "contact": contact.0 })
                }
                UiEvent::Composer { .. }
                | UiEvent::ContactChanged(_)
                | UiEvent::ProfileChanged(_)
                | UiEvent::AvatarReady { .. }
                | UiEvent::AvatarRejected { .. } => json!({ "kind": "contacts" }),
            };
            // Content never reaches a locked window.
            if c.is_locked() {
                let _ = app.emit("core", json!({ "kind": "contacts" }));
            } else {
                let _ = app.emit("core", payload);
            }
        }
    });
}

/// Quit from the tray. Waiting messages and files are only sent while the
/// app runs, so ask first when there are any. (Closing the window only hides
/// it to the tray and keeps sending, so it never asks.)
fn quit_app(app: &AppHandle) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    let waiting = app
        .try_state::<Shared>()
        .and_then(|s| core(&s).ok())
        .map_or(0, |c| c.messenger.pending_total());
    if waiting == 0 {
        app.exit(0);
        return;
    }
    let handle = app.clone();
    let mut text = format!(
        "ยังมี {waiting} รายการรอส่ง ถ้าออกจากแอปตอนนี้ จะถูกส่งเมื่อเปิดแอปครั้งถัดไปและอีกฝ่ายออนไลน์\n\nปิดหน้าต่างแทนได้ แอปจะอยู่ใน tray และส่งต่อให้เอง"
    );
    if !app.autolaunch().is_enabled().unwrap_or(true) {
        text.push_str("\n\nเปิด \"เปิด my-message เองเมื่อเข้าสู่ระบบ\" ในหน้าตั้งค่า เพื่อให้ส่งต่อหลังเปิดเครื่อง");
    }
    app.dialog()
        .message(text)
        .title("ออกจาก my-message?")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "ออกจากแอป".into(),
            "ยกเลิก".into(),
        ))
        .show(move |yes| {
            if yes {
                handle.exit(0);
            }
        });
}

fn tray(app: &tauri::App) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "เปิด my-message", true, None::<&str>)?;
    let dock = MenuItem::with_id(app, "dock", "โหมดลอยตัว", true, None::<&str>)?;
    let quick = MenuItem::with_id(
        app,
        "quick",
        "ตอบด่วน (Ctrl+Shift+Space)",
        true,
        None::<&str>,
    )?;
    let away_now = core(&app.state::<Shared>()).is_ok_and(|c| c.away().0);
    let away = CheckMenuItem::with_id(app, "away", "ไม่อยู่", true, away_now, None::<&str>)?;
    let dnd_now = core(&app.state::<Shared>()).is_ok_and(|c| c.quiet(quiet::DND).is_on());
    let dnd = CheckMenuItem::with_id(app, "dnd", "ห้ามรบกวน", true, dnd_now, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "ออกจากแอป", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &dock, &quick, &away, &dnd, &quit])?;
    app.manage(AwayMenu(away));
    app.manage(DndMenu(dnd));
    let mut b = TrayIconBuilder::with_id("main")
        .tooltip("my-message")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id.as_ref() {
            "show" => {
                let _ = show_window(app.clone(), "main".into(), true);
            }
            "dock" => {
                let _ = show_window(app.clone(), "dock".into(), true);
            }
            "quick" => toggle_quick(app),
            "away" => toggle_away(app),
            "dnd" => toggle_dnd(app),
            "quit" => quit_app(app),
            _ => {}
        })
        .on_tray_icon_event(|t, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                let _ = show_window(t.app_handle().clone(), "main".into(), true);
            }
        });
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone());
    }
    b.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let quick_key = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Space);
    tauri::Builder::default()
        // Must come first. Two copies would share one identity and one
        // database but bind different ports: peers would then talk to one
        // copy while the person looks at the other (messages and file offers
        // seem to vanish, presence disagrees). A second launch just brings
        // the running copy to the front.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            let _ = show_window(app.clone(), "main".into(), true);
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg(AUTOSTART_ARG)
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, sc, e| {
                    if *sc == quick_key && e.state() == ShortcutState::Pressed {
                        toggle_quick(app);
                    }
                })
                .build(),
        )
        .setup(move |app| {
            let data_dir = app.path().app_data_dir()?;
            let shared: Shared = Core::boot(data_dir);
            // Started by the OS at login: stay in the tray. Not before the
            // profile exists, since the app cannot do anything until then.
            let hidden = std::env::args().any(|a| a == AUTOSTART_ARG)
                && shared.as_ref().is_ok_and(|c| c.onboarded());
            // Rewrite the entry so it follows the app if its file moved (an
            // AppImage, for one). Only when the person has it on.
            let auto = app.autolaunch();
            if auto.is_enabled().unwrap_or(false)
                && let Err(e) = auto.enable()
            {
                eprintln!("autostart: {e}");
            }
            if let Ok(c) = &shared {
                forward_events(app.handle().clone(), c.clone());
                let c2 = c.clone();
                std::thread::spawn(move || {
                    loop {
                        purge_history(&c2);
                        std::thread::sleep(std::time::Duration::from_secs(3600));
                    }
                });
                if c.onboarded()
                    && let Err(e) = start_discovery(app.handle(), c)
                {
                    eprintln!("{e}");
                }
            }
            app.manage(shared);
            // Windows are created only now, so the page can never call a
            // command before the core's state is managed.
            for mut w in app.config().app.windows.clone() {
                if hidden && w.label == "main" {
                    w.visible = false;
                }
                tauri::WebviewWindowBuilder::from_config(app.handle(), &w)?.build()?;
            }
            tray(app)?;
            // Another program may own the shortcut; the tray menu still works.
            if let Err(e) = app.global_shortcut().register(quick_key) {
                eprintln!("shortcut: {e}");
            }
            Ok(())
        })
        .on_window_event(|w, e| {
            // Closing the main window keeps the app running in the tray.
            if let WindowEvent::CloseRequested { api, .. } = e {
                let _ = w.hide();
                api.prevent_close();
            }
        })
        .invoke_handler(tauri::generate_handler![
            core_info,
            boot_state,
            preview_photo,
            save_profile,
            contacts,
            conversation,
            send_text,
            react,
            typing,
            edit_message,
            unsend_message,
            dnd_state,
            set_dnd,
            set_mute,
            forward_file,
            pin_message,
            send_text_many,
            send_files_many,
            send_pasted_image,
            chat_files,
            image_thumb,
            search_messages,
            away_state,
            set_away,
            open_file,
            cancel_message,
            retry_message,
            cancel_outbox_file,
            mark_read,
            verify_info,
            mark_verified,
            accept_new_key,
            send_files,
            transfers,
            transfer_action,
            send_secret,
            reveal_secret,
            hide_secret,
            set_capture_protection,
            settings,
            set_flag,
            set_retention,
            autostart_state,
            set_autostart,
            set_download_dir,
            set_interface,
            set_target,
            set_pin,
            lock_now,
            unlock,
            export_backup,
            quick_target,
            show_window,
            open_chat,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_away_message_must_say_something_and_not_too_much() {
        assert_eq!(away_message("  ประชุมอยู่  ").unwrap(), "ประชุมอยู่");
        assert!(away_message("   ").is_err());
        assert!(away_message(&"ก".repeat(MAX_AWAY_MESSAGE)).is_ok());
        // Characters, not bytes: 500 Thai letters are 1,500 bytes.
        assert!(away_message(&"ก".repeat(MAX_AWAY_MESSAGE + 1)).is_err());
    }

    const WHO: ContactId = ContactId(7);

    fn rec(id: u8, name: &str, status: u8, at: i64) -> TransferRecord {
        TransferRecord {
            id: [id; 16],
            contact: WHO,
            outgoing: true,
            name: name.into(),
            size: 10,
            manifest_hash: [0; 32],
            done_bytes: 10,
            status,
            local_path: None,
            created_at: at,
            updated_at: at,
        }
    }

    fn live(id: u8, name: &str, files: usize, status: TransferStatus) -> TransferInfo {
        TransferInfo {
            id: TransferId([id; 16]),
            contact: WHO,
            outgoing: false,
            name: name.into(),
            files,
            total: 10,
            done: 4,
            status,
        }
    }

    #[test]
    fn chat_files_are_merged_once_each_and_in_time_order() {
        let mut someone_else = rec(9, "theirs.png", 3, 50);
        someone_else.contact = ContactId(8);
        let history = [
            rec(1, "old.png", 3, 100),
            rec(2, "now.zip", 1, 300),
            someone_else,
        ];
        // id 2 is live: its status wins over the history row.
        let live = [
            live(2, "now.zip", 1, TransferStatus::Paused),
            live(3, "fresh.jpg", 1, TransferStatus::Done),
        ];
        let outbox = [OutboxFile {
            id: [4; 16],
            contact: WHO,
            picked: vec!["C:/p/waiting.png".into()],
            files: vec![],
            created_at: 200,
            status: OutboxStatus::Waiting,
        }];
        let v = chat_file_list(WHO, &history, &live, &outbox, 1000);
        let names: Vec<_> = v.iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["old.png", "waiting.png", "now.zip", "fresh.jpg"]);
        assert_eq!(v[2]["status"], "paused");
        assert_eq!(v[2]["done"], 4);
        assert_eq!(v[0]["image"], true);
        assert_eq!(v[1]["image"], false, "not sent yet");
        assert_eq!(v[3]["image"], true);
        assert_eq!(v[3]["created_at"], 1000);
    }

    #[test]
    fn unfinished_history_shows_as_interrupted_and_folders_are_not_images() {
        let history = [rec(1, "a.png", 1, 1), rec(2, "b.png", 6, 2)];
        let live = [live(5, "shots.png", 3, TransferStatus::Done)];
        let v = chat_file_list(WHO, &history, &live, &[], 9);
        assert_eq!(v[0]["status"], "interrupted");
        assert_eq!(v[1]["status"], "cancelled");
        assert_eq!(v[2]["image"], false, "three files, not one image");
    }

    #[test]
    fn only_finished_files_that_are_still_there_can_be_forwarded() {
        let dir = std::env::temp_dir().join(format!("mm-forward-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let here = dir.join("สรุปประชุม.pdf");
        std::fs::write(&here, b"pdf").unwrap();
        let at = |n: u8, status: u8, path: Option<&PathBuf>| TransferRecord {
            local_path: path.map(|p| p.to_string_lossy().into_owned()),
            ..rec(n, "f", status, 1)
        };
        let gone = dir.join("ลบแล้ว.pdf");
        let history = [
            at(1, 3, Some(&here)),
            at(2, 1, Some(&here)),
            at(3, 3, None),
            at(4, 3, Some(&gone)),
            at(5, 5, Some(&here)),
        ];
        let id = |n: u8| format!("{n:02x}").repeat(16);
        assert_eq!(forwardable(&history, &id(1)).unwrap(), here);
        let not_done = "ส่งต่อได้เฉพาะไฟล์ที่ส่งหรือรับเสร็จแล้ว";
        let missing = "ไม่พบไฟล์ อาจถูกย้ายหรือลบไปแล้ว";
        assert_eq!(forwardable(&history, &id(2)).unwrap_err(), not_done);
        assert_eq!(forwardable(&history, &id(5)).unwrap_err(), not_done);
        assert_eq!(forwardable(&history, &id(9)).unwrap_err(), not_done);
        assert_eq!(forwardable(&history, &id(3)).unwrap_err(), missing);
        assert_eq!(forwardable(&history, &id(4)).unwrap_err(), missing);
        assert!(forwardable(&history, "../x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_files_in_the_history_can_be_looked_up() {
        let mut with_path = rec(1, "a.png", 3, 1);
        with_path.local_path = Some("C:/x/a.png".into());
        let history = [with_path, rec(2, "b.png", 3, 2)];
        assert_eq!(
            path_in(&history, &"01".repeat(16)).unwrap(),
            PathBuf::from("C:/x/a.png")
        );
        // Known but no path (sent before paths were kept): "not found", so
        // the thumbnail is just missing.
        assert_eq!(path_in(&history, &"02".repeat(16)).unwrap_err(), "ไม่พบไฟล์");
        assert_eq!(path_in(&history, &"03".repeat(16)).unwrap_err(), "ไม่พบไฟล์นี้");
        assert!(path_in(&history, "../../etc/passwd").is_err());
    }

    #[test]
    fn transfer_ids_must_be_well_formed() {
        assert!(transfer_id("zz").is_err());
        assert!(transfer_id(&"g".repeat(32)).is_err());
        assert_eq!(transfer_id(&"01".repeat(16)).unwrap().0, [1; 16]);
    }
}

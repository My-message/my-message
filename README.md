# my-message

Chat and file sharing on your local network, in the spirit of IP Messenger, but end-to-end encrypted and with real identity verification. No server, no accounts, no internet connection needed. Runs on Windows, macOS and Linux.

> Status: version 0.1.0, in development (change `p2p-direct-messaging`: 34 of 44 tasks done). Tested in real use on several Windows machines and on Linux (XFCE) on the same network. macOS has not been tested on real hardware yet.
>
> The app's interface is in Thai.

## ⬇️ Download

Each link gets the installer for the latest version straight away. No GitHub account needed.

| System | Installer |
| --- | --- |
| **Windows** | [my-message-windows-x64-setup.exe](https://github.com/My-message/my-message/releases/latest/download/my-message-windows-x64-setup.exe) (recommended) · [.msi](https://github.com/My-message/my-message/releases/latest/download/my-message-windows-x64.msi) |
| **macOS** (Apple silicon and Intel) | [my-message-macos.dmg](https://github.com/My-message/my-message/releases/latest/download/my-message-macos.dmg) |
| **Linux** | [.deb](https://github.com/My-message/my-message/releases/latest/download/my-message-linux-amd64.deb) (Ubuntu/Debian) · [.rpm](https://github.com/My-message/my-message/releases/latest/download/my-message-linux-x86_64.rpm) (Fedora) · [.AppImage](https://github.com/My-message/my-message/releases/latest/download/my-message-linux-x86_64.AppImage) (any distro) |

Older versions and release notes are on the [Releases](https://github.com/My-message/my-message/releases) page. Before the first launch, read the [install notes](#install) below.

## Features

- **Finds people on the network by itself** over mDNS, with no setup, shown on a radar with online status. For other subnets, add an IP address or subnet by hand.
- **A per-device identity**: an Ed25519 key created on the device and kept in the system keychain, shown as a Keyprint (a pattern drawn from the key) and a fingerprint.
- **Identity verification** (trust on first use): the key is remembered from the first contact, both sides compare a 6-digit code to verify, and if someone's key changes the app warns and stops sending until you accept it.
- **One-to-one chat** encrypted with Noise (`Noise_XX_25519_ChaChaPoly_BLAKE2s`), with delivered and read receipts.
- **Secret messages**: press and hold to read, deleted after a 10-second countdown, with screen-capture blocking where the system supports it.
- **Send to several people at once**, as in IP Messenger: Ctrl+click people on the radar or in the list (or press "ส่งถึงหลายคน"), then write one message or attach files. Each person gets it as a normal message in their own chat and does not see who else got it; dropping files on one of the chosen people sends them to all of them.
- **Messages and files to people who are offline**: they wait on your device, encrypted, and are sent by themselves in the order you wrote them as soon as the other person is back online. Waiting items can be cancelled, and after 7 days they are marked as failed and can be sent again. There is no server, so your app has to keep running until then (closing the window keeps it in the tray). Secret messages are only sent while the other person is online.
- **Paste screenshots**: press Win+Shift+S (or copy any image), then Ctrl+V in the chat. A preview shows first; press Enter or "ส่งภาพ" to send it as a PNG file.
- **Search history**: type two or more characters in Ctrl+K to find messages in every chat, then pick one to open that chat at the message. Ctrl+F (Cmd+F on macOS) searches the open chat; Enter and Shift+Enter step through the matches. Thai words are found anywhere in a sentence. Only your own device is searched, and secret messages are never stored, so they never show up.
- **Reply to a message**: point at a message (theirs or yours) and choose Reply, or right-click it. The answer shows the message it replies to on both sides; click the quote to jump back to it. Quotes always show this device's copy of the original, and when that is gone (deleted by retention) they show the start the reply carried. Peers on older versions get the answer as an ordinary message.
- **Reactions**: point at a message and choose React to add 👍 ❤️ 😂 😮 😢 or 🙏. Each person has one reaction per message; pick another to change it, or click your own to take it back. Both sides see who reacted, with no notification. A reaction made while the other person is offline is sent when they come back (only the latest one). Peers on older versions cannot receive reactions, and you are told so.
- **Typing indicator**: the chat header shows "typing…" while the person you are talking to types to you. It goes when their message arrives, when they stop for 6 seconds, or when they clear what they typed. It is sent only live, to someone online with a recent version, never while you write a secret, and never stored. Turn it off in Settings to stop telling others; you still see theirs.
- **Pin messages**: point at a message and choose Pin to keep it in a bar under the chat header (up to 10 per chat). Click it to jump to the message, step through pins with the arrow, or unpin from the bar. Pins are on your device only and nobody else sees them. A pin follows edits, and goes when the message is unsent or removed by auto-delete.
- **Forward**: point at a message and choose Forward, or use Forward on a file in the chat that finished sending or arriving, then pick one or more people. The text can be changed first. Each person gets it as an ordinary message or file from you, in their own chat, with nothing saying where it came from; people who are offline get it when they come back. Secret and unsent messages cannot be forwarded, and a file that was moved or deleted is reported instead of sent.
- **Edit and unsend**: point at a message you sent and choose Edit or Unsend, within 15 minutes of sending it. An edit replaces the text on both sides and shows "edited"; unsending leaves only "you unsent this message" on both sides and removes its reactions and any quotes of it. Changes made while the other person is offline are sent when they come back (only the latest state). A message still waiting to be sent can be edited freely and does not show "edited". Peers on older versions keep the original, and you are told so. A notification the other person already saw cannot be taken back.
- **Do not disturb and mute**: from the status button at the top, the tray menu or Ctrl+K, stop all notifications for an hour, until 8 tomorrow morning or until you turn it off; a bar shows until when. To quiet one person, use the bell in their chat header (1 hour, 8 hours or until you turn it back on). Messages still arrive and count as unread, and it ends by itself. Only your device changes: nobody is told.
- **Away and auto-reply**: set yourself away from the status button at the top, the tray menu or Ctrl+K. Others see you as away, and whoever writes to you gets your away message back once (it works with the window hidden in the tray). Auto-replies are labelled in both chats, and an auto-reply is never answered automatically, so two people away cannot reply to each other forever. The state survives a restart.
- **Files in the chat**: every file you send or receive shows in that person's chat with its status, accept and decline buttons, and a thumbnail for images (click it to open the image).
- **Files and folders** sent directly between devices: drop them on a person on the radar or into the chat. Transfers can be paused and resumed and are checked with a hash.
- **Profiles** (name, department, picture) signed with the key.
- **Chat history** kept on the device in an encrypted database (SQLCipher), with optional auto-delete and a PIN app lock.
- **Starts at login**, hidden in the tray, so messages reach you and waiting items go out without you opening the app. Offered on first run (on by default for new installs) and switched in Settings › ความปลอดภัยและเครือข่าย.
- **Desktop features**: Ctrl+K to find people and messages and to run commands, tray icon, a quick-reply window (Ctrl+Shift+Space), a floating dock, notifications and in-app updates.

Not included yet: group chat and mobile apps. Talking to the original IP Messenger is deliberately not supported, because its protocol is not encrypted.

## Install

Download from the table [above](#️-download). On Windows, the `-setup.exe` installs for the current user only and needs no admin rights.

The installers are not code-signed yet, so the first launch shows a warning:

- **Windows:** on the SmartScreen screen, click "More info" and then "Run anyway". When Windows Firewall asks, click **Allow** for private networks.
- **macOS:** if macOS says the app can't be opened, right-click it and choose Open, or run `xattr -dr com.apple.quarantine /Applications/my-message.app`. Then allow Keychain access (Always Allow), Local Network and the firewall.
- **Linux:** a key store (gnome-keyring or KWallet) must be running. On GNOME, install the AppIndicator extension to see the tray icon. A downloaded `.AppImage` is not executable yet: run `chmod +x my-message-linux-x86_64.AppImage` (or tick "Allow this file to run as a program" in its properties) before opening it. If it still won't start, install FUSE: `sudo apt install libfuse2`.

### Starting at login

On first run the app offers to start by itself when you log in (Windows registry `Run` entry, a macOS LaunchAgent, or `~/.config/autostart` on Linux). It then stays in the tray with no window. Turn it on or off in Settings › ความปลอดภัยและเครือข่าย › "เปิด my-message เองเมื่อเข้าสู่ระบบ"; turning it off in Task Manager › Startup apps also works, and Settings shows it. If you move a `.AppImage` file, open it once from the new place so the entry follows it.

### Updates

The app checks for a new version at launch and every 6 hours. When one is out, a bar appears in the bottom-left corner: **อัปเดตเลย** (update now) downloads it, installs it and restarts the app; **ไว้ทีหลัง** (later) hides the bar. Update files are signed, and the app refuses any file whose signature does not match.

This works for every installer in the table above: Windows (`.exe`/`.msi`), macOS and Linux (`.AppImage`, `.deb`, `.rpm`).

### Network

| Used for | Port |
| --- | --- |
| Finding other devices (mDNS) | UDP 5353 |
| Chat and file transfer | TCP/UDP 47800–47819 (the first free port) |

If a firewall is on, open these ports for the local network. If your network blocks mDNS or the other person is on another subnet, open Settings → "วง LAN อื่นที่เพิ่มเอง" (manually added networks) and enter their IP address or subnet.

### Where data is stored

The private key is in the system keychain. Chat history, profile pictures and settings are in:

- Windows: `%APPDATA%\th.internal.mymessage`
- macOS: `~/Library/Application Support/th.internal.mymessage`
- Linux: `~/.local/share/th.internal.mymessage`

Pasted images are kept in the `pasted` folder there, so the chat can still show what you sent. With auto-delete on, they are removed with the rest of the history.

## Development

### Requirements

- Rust (stable, edition 2024) and Node.js 22
- The per-system tools listed in the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)
- **Windows:** Visual Studio Build Tools (C++) and [Strawberry Perl](https://strawberryperl.com/) in `PATH`, because SQLCipher's OpenSSL is compiled from source
- **Linux (Ubuntu 22.04 or later):**
  ```sh
  sudo apt-get install -y libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf libdbus-1-dev pkg-config
  ```

### Commands

```sh
npm ci                  # install the UI dependencies
npm run tauri dev       # run the app in development (Vite on 127.0.0.1:1420)
npm run tauri build     # build installers into target/release/bundle/
```

If PowerShell can't find Perl, add it to `PATH` first: `$env:PATH = "C:\Strawberry\perl\bin;" + $env:PATH`

The first build takes about 10–20 minutes because OpenSSL is compiled. Don't run `tauri build` while `tauri dev` is running: both use the same `target` folder and will wait for each other.

**Try the UI in a browser without the app:** run `npm run dev` and open http://127.0.0.1:1420. The UI then uses mock data from `src/lib/mock.ts`. Add `?mock=fresh` to see the first-run screens, `?view=quick` for the quick-reply window and `?view=dock` for the floating dock.

### Checks before pushing

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
npm run check
npm run test:e2e
```

`npm run test:e2e` runs the UI tests in [tests/e2e](tests/e2e) with Playwright. They drive the page in Chromium against the in-memory mock (the same one `npm run dev` uses outside Tauri), so they need no second device. Run `npx playwright install chromium` once first.

CI ([ci.yml](.github/workflows/ci.yml)) runs these on Linux for every push to `main` and every pull request, but skips commits that only touch docs or specs, to save runner minutes. To check on Windows and macOS too, go to Actions → CI → Run workflow and tick `all_os`.

### Releasing

The [release.yml](.github/workflows/release.yml) workflow builds installers for all three systems. For a test build, go to Actions → Installers → Run workflow and download the files from Artifacts.

To ship a new version that every installed copy picks up:

1. Set `version` in [tauri.conf.json](src-tauri/tauri.conf.json), for example to `0.2.0`, and commit.
2. Push a tag: `git tag v0.2.0 && git push origin v0.2.0`
3. Create a draft release for that tag right away (the Actions token can't create releases here, but it can attach files):
   `gh release create v0.2.0 --draft --verify-tag --title "my-message v0.2.0" --notes "..."`
4. Wait for the workflow. The release then holds the installers, fixed-name copies (`my-message-windows-x64-setup.exe` and so on) and `latest.json`.
5. Publish the release. The download links above now point to the new version, and installed copies show the update bar.

Update files are signed with the repository secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Don't lose this key: without it, every device would have to reinstall by hand once.

## Project layout

```
app-core/        Rust core, independent of Tauri
  discovery/     mDNS, announcements, online status, manually added subnets
  identity/      keys, Keyprint, 6-digit verification code, key storage
  channel/       Noise-encrypted channel
  messaging/     messages, secret messages, file transfer
  transfer/      manifests, receiving files, file name and path checks
  profile/       profiles and pictures
  db.rs          SQLCipher database
  trust.rs       trust on first use and verification state
  applock.rs     PIN app lock
src-tauri/       Tauri app: commands for the UI, windows, tray, shortcuts, notifications, updates
src/             SvelteKit UI (Svelte 5)
  lib/components/  radar, chat, transfer center, Ctrl+K, settings, lock screen, etc.
openspec/        specs and design (OpenSpec)
docs/            security and accessibility reviews
```

Design decisions and their reasons are in [openspec/changes/p2p-direct-messaging/design.md](openspec/changes/p2p-direct-messaging/design.md). Review results are in [docs/security-check.md](docs/security-check.md) and [docs/accessibility-check.md](docs/accessibility-check.md).

## License

MIT — see [LICENSE](LICENSE)

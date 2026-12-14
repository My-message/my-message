# my-message

โปรแกรมแชทและส่งไฟล์ภายในวง LAN แนวเดียวกับ IP Messenger แต่เข้ารหัสแบบ end-to-end และยืนยันตัวตนกันได้จริง ไม่ต้องมี server ไม่ต้องมีบัญชี และไม่ต้องต่ออินเทอร์เน็ต ใช้ได้บน Windows, macOS และ Linux

> สถานะ: เวอร์ชัน 0.1.0 กำลังพัฒนา (change `p2p-direct-messaging` ทำแล้ว 34/44 งาน) ทดสอบใช้งานจริงแล้วบน Windows หลายเครื่องในวงเดียวกัน ส่วน macOS และ Linux ยังไม่ได้ทดสอบบนเครื่องจริง

## ⬇️ ดาวน์โหลด

กดลิงก์แล้วได้ตัวติดตั้งของเวอร์ชันล่าสุดทันที ไม่ต้องมีบัญชี GitHub

| ระบบ | ตัวติดตั้ง |
| --- | --- |
| **Windows** | [my-message-windows-x64-setup.exe](https://github.com/My-message/my-message/releases/latest/download/my-message-windows-x64-setup.exe) (แนะนำ) · [.msi](https://github.com/My-message/my-message/releases/latest/download/my-message-windows-x64.msi) |
| **macOS** (Apple silicon และ Intel) | [my-message-macos.dmg](https://github.com/My-message/my-message/releases/latest/download/my-message-macos.dmg) |
| **Linux** | [.deb](https://github.com/My-message/my-message/releases/latest/download/my-message-linux-amd64.deb) (Ubuntu/Debian) · [.rpm](https://github.com/My-message/my-message/releases/latest/download/my-message-linux-x86_64.rpm) (Fedora) · [.AppImage](https://github.com/My-message/my-message/releases/latest/download/my-message-linux-x86_64.AppImage) (ทุก distro) |

เวอร์ชันเก่าและบันทึกการเปลี่ยนแปลงอยู่ที่หน้า [Releases](https://github.com/My-message/my-message/releases) ก่อนเปิดครั้งแรกอ่าน[คำเตือนตอนติดตั้ง](#ติดตั้ง)ด้านล่างด้วย

## ทำอะไรได้บ้าง

- **หาคนในวงเอง** ผ่าน mDNS ไม่ต้องตั้งค่า แสดงเป็นเรดาร์พร้อมสถานะออนไลน์ ถ้าอยู่คนละ subnet เพิ่ม IP หรือ subnet เองได้
- **ตัวตนประจำเครื่อง** เป็นกุญแจ Ed25519 ที่สร้างบนเครื่องและเก็บใน keychain ของระบบ แสดงเป็น Keyprint (ลายประจำกุญแจ) และลายนิ้วมือ
- **ยืนยันตัวตน** แบบ TOFU: จำกุญแจตั้งแต่ครั้งแรก, เทียบรหัส 6 หลักกับอีกฝ่ายเพื่อยืนยัน และถ้ากุญแจของใครเปลี่ยนจะขึ้นเตือนและหยุดส่งข้อความจนกว่าจะยอมรับ
- **แชทหนึ่งต่อหนึ่ง** เข้ารหัสด้วย Noise (`Noise_XX_25519_ChaChaPoly_BLAKE2s`) มีสถานะส่งถึงและอ่านแล้ว
- **ข้อความลับ** กดค้างเพื่ออ่าน นับถอยหลัง 10 วินาทีแล้วลบ และกันการจับภาพหน้าจอเท่าที่ระบบรองรับ
- **ส่งไฟล์และโฟลเดอร์** ถึงกันโดยตรง ลากไปวางบนคนในเรดาร์หรือในห้องแชทได้ หยุดและส่งต่อได้ และตรวจความถูกต้องด้วย hash
- **โปรไฟล์** ชื่อ แผนก และรูป ที่ถูกเซ็นด้วยกุญแจ
- **ประวัติแชท** เก็บบนเครื่องในฐานข้อมูลที่เข้ารหัส (SQLCipher) ตั้งให้ลบอัตโนมัติได้ และล็อกแอปด้วย PIN ได้
- **หน้าจอ desktop** มี Ctrl+K สำหรับค้นหาคนและสั่งคำสั่ง, tray, หน้าต่างตอบด่วน (Ctrl+Shift+Space), โหมดลอยตัว และการแจ้งเตือน

ยังไม่มี: แชทกลุ่ม, ส่งข้อความหาคนที่ออฟไลน์ และแอปมือถือ ส่วนการคุยกับ IP Messenger ตัวจริงตั้งใจไม่รองรับ เพราะโปรโตคอลเดิมไม่เข้ารหัส

## ติดตั้ง

ดาวน์โหลดจากตาราง[ด้านบน](#️-ดาวน์โหลด) บน Windows ตัว `-setup.exe` ติดตั้งให้เฉพาะผู้ใช้คนนั้น ไม่ต้องใช้สิทธิ์ admin

ตัวติดตั้งยังไม่ได้เซ็นโค้ด จึงจะเจอคำเตือนตอนเปิดครั้งแรก:

- **Windows:** หน้าจอ SmartScreen ให้กด "More info" แล้ว "Run anyway" และเมื่อ Windows Firewall ถาม ให้กด **Allow** สำหรับ Private network
- **macOS:** ถ้าขึ้นว่าเปิดไม่ได้ ให้คลิกขวาที่แอปแล้วเลือก Open หรือรัน `xattr -dr com.apple.quarantine /Applications/my-message.app` แล้วกดอนุญาตเรื่อง Keychain (Always Allow), Local Network และ Firewall
- **Linux:** ต้องมีตัวเก็บกุญแจ (gnome-keyring หรือ KWallet) ทำงานอยู่ บน GNOME ต้องลง extension AppIndicator ถึงจะเห็นไอคอน tray

### อัปเดต

แอปเช็กเวอร์ชันใหม่ตอนเปิดและทุก 6 ชั่วโมง ถ้ามีจะขึ้นแถบ "มีเวอร์ชันใหม่" มุมล่างซ้าย กด **อัปเดตเลย** แล้วแอปจะโหลด ติดตั้ง และเปิดใหม่เอง หรือกด **ไว้ทีหลัง** ก็ได้ ไฟล์อัปเดตถูกเซ็นไว้ แอปจะไม่ยอมติดตั้งไฟล์ที่ลายเซ็นไม่ตรง

ใช้ได้กับ Windows (`.exe`/`.msi`), macOS และ Linux แบบ `.AppImage` ถ้าติดตั้งบน Linux จาก `.deb` หรือ `.rpm` ให้โหลดตัวใหม่จากตารางด้านบนเอง

### เครือข่าย

| ใช้ทำอะไร | Port |
| --- | --- |
| หาเครื่องอื่น (mDNS) | UDP 5353 |
| แชทและส่งไฟล์ | TCP/UDP 47800–47819 (ใช้ port แรกที่ว่าง) |

ถ้าเปิด firewall อยู่ ต้องเปิด port เหล่านี้สำหรับเครือข่ายภายใน ถ้าเครือข่ายบริษัทบล็อก mDNS หรืออยู่คนละ subnet ให้ไปที่ ตั้งค่า → วง LAN อื่นที่เพิ่มเอง แล้วใส่ IP หรือ subnet ของอีกฝั่ง

### ข้อมูลเก็บที่ไหน

กุญแจส่วนตัวอยู่ใน keychain ของระบบ ประวัติแชท รูปโปรไฟล์ และค่าตั้งอยู่ที่:

- Windows: `%APPDATA%\th.internal.mymessage`
- macOS: `~/Library/Application Support/th.internal.mymessage`
- Linux: `~/.local/share/th.internal.mymessage`

## พัฒนา

### ต้องมี

- Rust (stable, edition 2024) และ Node.js 22
- เครื่องมือของแต่ละระบบตาม [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)
- **Windows:** Visual Studio Build Tools (C++) และ [Strawberry Perl](https://strawberryperl.com/) ใน PATH เพราะ OpenSSL ของ SQLCipher ถูกคอมไพล์จาก source
- **Linux (Ubuntu 22.04 ขึ้นไป):**
  ```sh
  sudo apt-get install -y libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf libdbus-1-dev pkg-config
  ```

### คำสั่ง

```sh
npm ci                  # ลง dependency ฝั่งหน้าจอ
npm run tauri dev       # เปิดแอปแบบพัฒนา (Vite ที่ 127.0.0.1:1420)
npm run tauri build     # สร้างตัวติดตั้งใน target/release/bundle/
```

ถ้า PowerShell หา Perl ไม่เจอ ให้เพิ่มเข้า PATH ก่อน: `$env:PATH = "C:\Strawberry\perl\bin;" + $env:PATH`

การ build ครั้งแรกนานราว 10–20 นาที เพราะต้องคอมไพล์ OpenSSL ระหว่าง `tauri dev` อย่ารัน `tauri build` ซ้อน เพราะทั้งสองใช้โฟลเดอร์ `target` เดียวกันและจะรอกันเอง

**ลองหน้าจอในเบราว์เซอร์โดยไม่ต้องเปิดแอป:** รัน `npm run dev` แล้วเปิด http://127.0.0.1:1420 หน้าจอจะใช้ข้อมูลจำลองจาก `src/lib/mock.ts` ใส่ `?mock=fresh` เพื่อดูหน้าเปิดครั้งแรก, `?view=quick` สำหรับหน้าต่างตอบด่วน และ `?view=dock` สำหรับโหมดลอยตัว

### ตรวจก่อน push

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
npm run check
```

CI ([ci.yml](.github/workflows/ci.yml)) รันชุดนี้บน Linux ทุกครั้งที่ push ขึ้น `main` และทุก pull request แต่ข้าม commit ที่แก้แค่เอกสารหรือ spec เพื่อประหยัดนาที runner ถ้าจะตรวจบน Windows และ macOS ด้วย ให้กด Run workflow ในแท็บ Actions → CI แล้วติ๊ก `all_os`

### ออกตัวติดตั้ง

workflow [release.yml](.github/workflows/release.yml) build ตัวติดตั้งทั้ง 3 ระบบ

- กด Run workflow ในแท็บ Actions → Installers แล้วดาวน์โหลดไฟล์จาก Artifacts
ออกเวอร์ชันใหม่ให้ทุกเครื่องได้รับอัปเดต:

1. แก้ `version` ใน [tauri.conf.json](src-tauri/tauri.conf.json) เช่นเป็น `0.2.0` แล้ว commit
2. push tag: `git tag v0.2.0 && git push origin v0.2.0`
3. สร้าง draft release ของ tag นั้นทันที (token ของ Actions สร้าง release เองไม่ได้ แต่แนบไฟล์ได้):
   `gh release create v0.2.0 --draft --verify-tag --title "my-message v0.2.0" --notes "..."`
4. รอ workflow เสร็จ ใน release จะมีตัวติดตั้ง สำเนาชื่อคงที่ (`my-message-windows-x64-setup.exe` ฯลฯ) และ `latest.json`
5. กด Publish release ลิงก์ดาวน์โหลดด้านบนจะชี้ไปเวอร์ชันใหม่ และเครื่องที่ติดตั้งไว้จะเห็นแถบอัปเดต

การเซ็นไฟล์อัปเดตใช้ secret `TAURI_SIGNING_PRIVATE_KEY` และ `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` ของ repo ห้ามทำกุญแจนี้หาย ถ้าหายต้องให้ทุกเครื่องติดตั้งใหม่เองหนึ่งครั้ง

## โครงสร้างโปรเจกต์

```
app-core/        แกนหลักภาษา Rust ไม่ขึ้นกับ Tauri
  discovery/     mDNS, การประกาศตัว, สถานะออนไลน์, subnet ที่เพิ่มเอง
  identity/      กุญแจ, Keyprint, รหัสยืนยัน 6 หลัก, การเก็บกุญแจ
  channel/       ช่องทางเข้ารหัสด้วย Noise
  messaging/     ข้อความ, ข้อความลับ, ส่งไฟล์
  transfer/      manifest, การรับไฟล์, ตรวจชื่อไฟล์และ path
  profile/       โปรไฟล์และรูป
  db.rs          ฐานข้อมูล SQLCipher
  trust.rs       TOFU และสถานะการยืนยัน
  applock.rs     ล็อกแอปด้วย PIN
src-tauri/       ตัวแอป Tauri: คำสั่งที่หน้าจอเรียก, หน้าต่าง, tray, ปุ่มลัด, การแจ้งเตือน
src/             หน้าจอ SvelteKit (Svelte 5)
  lib/components/  เรดาร์, แชท, ศูนย์ส่งไฟล์, Ctrl+K, ตั้งค่า, หน้าล็อก ฯลฯ
openspec/        spec และ design ของงาน (OpenSpec)
docs/            ผลตรวจความปลอดภัยและการเข้าถึง
```

รายละเอียดการออกแบบและเหตุผลอยู่ใน [openspec/changes/p2p-direct-messaging/design.md](openspec/changes/p2p-direct-messaging/design.md) ส่วนผลตรวจอยู่ใน [docs/security-check.md](docs/security-check.md) และ [docs/accessibility-check.md](docs/accessibility-check.md)

## License

MIT — ดู [LICENSE](LICENSE)

# Tasks

## 1. แกนของแอป (src-tauri)

- [x] 1.1 เพิ่ม `tauri-plugin-autostart` ลงทะเบียนด้วย `--autostart` และ `MacosLauncher::LaunchAgent` แล้วเพิ่มคำสั่ง `autostart_state` และ `set_autostart` ที่เรียก plugin จาก Rust และคืน error เป็นข้อความไทย ตรวจด้วย `cargo clippy --workspace --all-targets -D warnings` และเรียก `set_autostart(true)` แล้วเห็นค่าใน `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` บน Windows แล้ว `set_autostart(false)` ค่าหายไป
- [x] 1.2 ใน `.setup()` ถ้ามี `--autostart` และ onboarded แล้ว ให้สร้างหน้าต่าง `main` แบบซ่อน ถ้าตัวเลือกเปิดอยู่ให้เรียก `enable()` ซ้ำเพื่ออัปเดต path ตรวจด้วย build release บน Windows: รัน `my-message.exe --autostart` แล้วไม่มีหน้าต่างขึ้น มีไอคอน tray และเปิดแอปซ้ำแล้วหน้าต่างของตัวเดิมแสดงขึ้น
- [ ] 1.3 บน Linux ใช้ `$APPIMAGE` เป็น path เมื่อรันจาก AppImage ตรวจบนเครื่อง Linux ว่าไฟล์ `~/.config/autostart/my-message.desktop` ชี้ไปที่ไฟล์ AppImage และรายการของ deb ชี้ไปที่ `/usr/bin/my-message`
- [x] 1.4 ให้ dialog "ออกจากแอป" บอกเพิ่มเรื่องตัวเลือกนี้เมื่อยังปิดอยู่ ตรวจในแอปจริงว่ามีของรอส่งแล้วกดออกจากแอป ข้อความแนะนำขึ้นเมื่อปิดอยู่ และไม่ขึ้นเมื่อเปิดอยู่

## 2. หน้าจอ

- [x] 2.1 เพิ่มสวิตช์ "เปิด my-message เองเมื่อเข้าสู่ระบบ" ใน `Settings.svelte` อ่านสถานะจาก `autostart_state` ทุกครั้งที่เปิดหน้าตั้งค่า ถ้าเปลี่ยนไม่สำเร็จให้แสดงเหตุผลและคืนสวิตช์ เพิ่มคำสั่งใน `mock.ts` ตรวจใน mock (`npm run dev`) ว่าสวิตช์เปิดปิดได้ และกรณี error แล้วสวิตช์กลับ
- [x] 2.2 เพิ่ม checkbox ที่เลือกไว้แล้วในขั้นสุดท้ายของ `Onboarding.svelte` พร้อมคำอธิบายว่าข้อความรอส่งจะถูกส่งเมื่อแอปเปิดอยู่ แล้วเรียก `set_autostart` หลังบันทึกโปรไฟล์ ตรวจใน mock ว่าเลือกไว้ให้ก่อน และเอาออกแล้วไม่เรียกเปิด

## 3. เอกสารและตรวจทั้งหมด

- [x] 3.1 อัปเดต README หัวข้อ Features และ Install ว่าแอปเปิดเองตอนเข้าสู่ระบบได้ และปิดได้ในหน้าตั้งค่า ตรวจด้วย `npm run check` และ `cargo test --workspace`

## 4. ตรวจกับเครื่องจริง

- [ ] 4.1 ทดสอบบน Windows, Linux และ macOS (ถ้ามีเครื่อง): เปิดตัวเลือก ออกจากระบบแล้วเข้าใหม่ แอปอยู่ใน tray โดยไม่มีหน้าต่าง ข้อความที่ค้างในคิวถูกส่งเมื่อเห็นอีกฝ่าย และข้อความที่ส่งมามีการแจ้งเตือน ปิดตัวเลือกจาก Task Manager › Startup แล้วหน้าตั้งค่าแสดงว่าปิด บันทึกผลไว้ใน design.md

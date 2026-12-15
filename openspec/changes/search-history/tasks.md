# Tasks

## 1. แกนของแอป (app-core)

- [x] 1.1 เพิ่ม `Database::search_messages(query, contact: Option<ContactId>, limit)` ด้วย `instr(lower(body), lower(?))` เรียงใหม่สุดก่อน และ `Messenger::search` ตรวจด้วยเทสต์ใน `db.rs`: ภาษาไทยกลางประโยค, ไม่สนตัวพิมพ์ละติน, `100%` และ `a_b` ตรงตัว, จำกัดตามคน, เพดานจำนวน, ลำดับใหม่สุดก่อน
- [x] 1.2 เพิ่ม benchmark `#[ignore]` ที่ใส่ 50,000 ข้อความแล้ววัดเวลาค้น ตรวจด้วย `cargo test -p app-core --release -- --ignored search_is_fast` ว่าไม่เกิน 300 ms และบันทึกตัวเลขใน design.md

## 2. คำสั่ง (src-tauri)

- [x] 2.1 เพิ่ม `search_messages(query, contact?)` ที่ trim, ปฏิเสธคำสั้นกว่า 2 หรือยาวเกิน 200 ตัวอักษรด้วยรายการว่าง, ตรวจ `unlocked()`, เพดาน 50 หรือ 1,000 และคืน `snippet`, `match_start`, `match_len` (UTF-16) ตรวจด้วยเทสต์ของฟังก์ชันตัดข้อความว่าไม่ตัดกลางสระไทย ใส่ `…` ถูกที่ และตำแหน่ง UTF-16 ถูกต้องเมื่อมี emoji อยู่ก่อนคำที่ตรงกัน

## 3. หน้าจอ

- [x] 3.1 เพิ่มส่วน "ข้อความ" ใน `Palette.svelte` (debounce 150 ms, ทิ้งผลเก่า, ไฮไลต์ด้วย `<mark>`, ลูกศรเลือกต่อเนื่อง) เพิ่ม `search_messages` ใน `mock.ts` ด้วยกติกาเดียวกัน ตรวจด้วยเทสต์ Playwright ว่าค้นแล้วเจอ, ตัวเดียวไม่ค้น, ไฮไลต์ถูกคำ
- [x] 3.2 เลือกผลแล้วเปิดแชท เลื่อนไปกลางจอ และไฮไลต์ 2.5 วินาที โดยไม่ถูกดึงกลับล่างสุด ตรวจด้วยเทสต์ Playwright ว่าข้อความที่เลือกอยู่ในจอและมี class ไฮไลต์
- [x] 3.3 แถบ Ctrl+F ใน `Chat.svelte` (จำนวน "n/m", "ไม่พบ", Enter และ Shift+Enter, Esc ปิดแล้วโฟกัสกลับช่องพิมพ์, ไฮไลต์คำ) ตรวจด้วยเทสต์ Playwright ครบทุกปุ่ม

## 4. เอกสารและตรวจทั้งหมด

- [x] 4.1 อัปเดต README หัวข้อ Features รัน `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace`, `npm run check`, `npm run test:e2e` แล้ว build บนเครื่องนี้ ทดสอบกับประวัติจริง: ค้นคำไทยและอังกฤษจาก Ctrl+K แล้วกระโดดไปข้อความ และใช้ Ctrl+F ในแชท บันทึกผลไว้ใน design.md

## ADDED Requirements

### Requirement: Edit a sent message
A person SHALL be able to edit the text of their own message (not a secret, an auto-reply or a file) within 15 minutes of writing it, and a queued message at any time. Both sides SHALL show the new text in place of the old, marked "แก้ไขแล้ว", with no notification. The old text SHALL NOT be kept. An empty or too long text SHALL be refused.

#### Scenario: Edited on both sides
- **WHEN** สมชายส่ง "ประชุม 14.00" แล้วกด "แก้ไข" เปลี่ยนเป็น "ประชุม 15.00" กด Enter ภายใน 15 นาที
- **THEN** ทั้งสองเครื่องแสดง "ประชุม 15.00" ที่ตำแหน่งเดิม พร้อมป้าย "แก้ไขแล้ว"
- **AND** ค้นหา "14.00" ไม่เจอข้อความนี้ในทั้งสองเครื่อง และสมหญิงไม่ได้รับการแจ้งเตือน

#### Scenario: Too late
- **WHEN** ข้อความถูกเขียนเกิน 15 นาทีแล้ว
- **THEN** ไม่มีปุ่ม "แก้ไข" และ "ยกเลิกการส่ง" และคำสั่งแก้ไขถูกปฏิเสธ

#### Scenario: Cancelling the edit
- **WHEN** กด "แก้ไข" แล้วกด Esc หรือ ✕ ที่แถบ "กำลังแก้ไขข้อความ"
- **THEN** ข้อความไม่เปลี่ยน และช่องพิมพ์กลับเป็นข้อความที่พิมพ์ค้างไว้ก่อนกดแก้ไข

### Requirement: Unsend a sent message
A person SHALL be able to unsend their own message within 15 minutes of writing it, after confirming. On both sides its text, its reactions and any quote of it in replies SHALL be removed, leaving a line that says who unsent it. An unsent message SHALL NOT count as unread or be found by search, and SHALL NOT notify.

#### Scenario: Unsent on both sides
- **WHEN** สมชายกด "ยกเลิกการส่ง" ที่ข้อความแล้วยืนยัน
- **THEN** เครื่องสมชายแสดง "คุณยกเลิกการส่งข้อความนี้" และเครื่องสมหญิงแสดง "สมชาย ยกเลิกการส่งข้อความนี้" แทนข้อความ
- **AND** ปฏิกิริยาที่ข้อความนั้นหายไป และถ้าสมหญิงยังไม่ได้อ่าน ตัวนับยังไม่อ่านลดลง

#### Scenario: A reply to it no longer shows it
- **WHEN** ข้อความที่ถูกยกเลิกเคยถูกตอบกลับ
- **THEN** กรอบอ้างถึงของคำตอบแสดง "ข้อความเดิมถูกยกเลิกแล้ว" ไม่แสดงเนื้อหาเดิม ในทั้งสองเครื่อง

### Requirement: Changes reach people who are offline or on older apps
An edit or unsend for a contact who is offline SHALL wait and be sent, latest state only, when they come back. A contact online with an app that does not support it SHALL get a refusal at once ("แอปของอีกฝ่ายยังไม่รองรับการแก้ไข") and nothing SHALL change. If a waiting change meets an older app, the change SHALL stay on our side and the message SHALL say the other person still sees the original.

#### Scenario: Offline, latest state only
- **WHEN** สมหญิงออฟไลน์ และสมชายแก้ข้อความสองครั้งแล้วยกเลิกการส่ง
- **THEN** เมื่อสมหญิงกลับมา เครื่องเธอแสดงว่าข้อความถูกยกเลิก โดยไม่เคยแสดงข้อความที่แก้ระหว่างทาง

#### Scenario: Older app online
- **WHEN** อีกฝ่ายออนไลน์ด้วยแอปรุ่นที่ไม่รองรับ แล้วเรากดแก้ไข
- **THEN** ขึ้นว่า "แอปของอีกฝ่ายยังไม่รองรับการแก้ไข" และข้อความไม่เปลี่ยน

### Requirement: Only valid changes are applied
The receiver SHALL apply a change only to a message that its sender wrote to it, made within 15 minutes of writing the message, and newer than the last change it applied. Others SHALL be ignored without breaking the connection.

#### Scenario: A forged or stale change is ignored
- **WHEN** มีการแก้ไขที่อ้างถึงข้อความของเราเอง ข้อความจากแชทอื่น ทำหลัง 15 นาที หรือเก่ากว่าการแก้ไขที่ใช้ไปแล้ว
- **THEN** เครื่องผู้รับข้ามไป ข้อความไม่เปลี่ยน

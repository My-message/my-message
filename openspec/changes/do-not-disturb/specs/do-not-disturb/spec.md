## ADDED Requirements

### Requirement: Mute one person
A person SHALL be able to mute notifications from one contact for 1 hour, 8 hours or until they unmute. While muted, messages, secret messages and file offers from that contact SHALL NOT show a system notification, and SHALL still arrive, count as unread and send receipts as usual. A muted contact SHALL show 🔕 in the list and the chat header.

#### Scenario: Muted for an hour
- **WHEN** สมชายปิดเสียงวิทยา 1 ชั่วโมง แล้ววิทยาส่งข้อความมาตอนสมชายไม่ได้ดูหน้าต่างแอป
- **THEN** ไม่มีการแจ้งเตือนเด้ง แต่ข้อความอยู่ในแชทและตัวนับยังไม่อ่านของวิทยาเพิ่มขึ้น
- **AND** สมหญิงส่งข้อความมาในช่วงเดียวกันแล้วยังแจ้งเตือนตามปกติ

#### Scenario: Unmuted
- **WHEN** สมชายกด 🔕 ที่หัวแชทของวิทยาแล้วเลือก "เปิดการแจ้งเตือน" หรือครบ 1 ชั่วโมง
- **THEN** ข้อความถัดไปจากวิทยาแจ้งเตือนตามปกติ และไอคอน 🔕 หายไป

### Requirement: Do not disturb for the whole app
A person SHALL be able to turn on do not disturb for 1 hour, until 08:00 the next morning or until they turn it off, from the status button, the tray menu or Ctrl+K. While it is on, no system notification SHALL be shown, and a bar SHALL say until when, with a button to turn it off.

#### Scenario: In a meeting
- **WHEN** สมชายเลือก "ห้ามรบกวน 1 ชั่วโมง" แล้วมีข้อความ คำขอส่งไฟล์ และคนใหม่เข้าวง
- **THEN** ไม่มีการแจ้งเตือนเด้งเลย แต่ข้อความและคำขอเข้ามาและนับตามปกติ
- **AND** แถบด้านบนบอกว่า "ห้ามรบกวนถึง" เวลาที่จะหมด

#### Scenario: From the tray
- **WHEN** สมชายกด "ห้ามรบกวน" ในเมนูถาด
- **THEN** ห้ามรบกวนเปิดจนกว่าจะปิดเอง รายการในเมนูถาดมีเครื่องหมายถูก และกดอีกครั้งเพื่อปิด

#### Scenario: Ends by itself
- **WHEN** ห้ามรบกวนที่ตั้งไว้ถึงเวลาหมด
- **THEN** การแจ้งเตือนกลับมาโดยไม่ต้องทำอะไร และแถบหายไป แม้แอปเปิดค้างไว้หรือเปิดใหม่ระหว่างนั้น

### Requirement: Nobody else is told
Muting and do not disturb SHALL change only this device. Nothing SHALL be sent to other people, and their app SHALL behave the same as before.

#### Scenario: The other side cannot tell
- **WHEN** สมชายปิดเสียงวิทยาหรือห้ามรบกวน
- **THEN** วิทยายังเห็นสมชายออนไลน์ ข้อความยังขึ้นส่งถึงและอ่านแล้วตามจริง และไม่มีอะไรบอกวิทยา

### Requirement: Settings survive a restart
The mute of each contact and do not disturb SHALL be kept in the encrypted database and SHALL still apply after the app restarts, until they end.

#### Scenario: Restart while muted
- **WHEN** สมชายปิดเสียงวิทยาจนกว่าจะเปิดเอง แล้วปิดเปิดแอปใหม่
- **THEN** วิทยายังถูกปิดเสียงและมี 🔕 อยู่

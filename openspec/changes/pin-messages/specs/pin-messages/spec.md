## ADDED Requirements

### Requirement: Pin a message
A person SHALL be able to pin and unpin any stored message in a chat, theirs or ours, except an unsent one, up to 10 per chat. Pins SHALL be kept on this device only, in the encrypted database, and SHALL survive a restart. Nothing SHALL be sent to the other person.

#### Scenario: Pinned
- **WHEN** สมชายชี้ที่ข้อความ "Wi-Fi: Office-5G รหัส 2468" ของวิทยาแล้วกด "ปักหมุด"
- **THEN** ข้อความขึ้นในแถบหมุดใต้หัวแชท และปุ่มที่ข้อความเปลี่ยนเป็น "เลิกปักหมุด"
- **AND** ปิดเปิดแอปใหม่แล้วหมุดยังอยู่ และวิทยาไม่เห็นอะไรเปลี่ยน

#### Scenario: Too many
- **WHEN** แชทมีหมุดครบ 10 ข้อความแล้วและสมชายกดปักหมุดอีก
- **THEN** ขึ้นว่า "ปักหมุดได้ไม่เกิน 10 ข้อความต่อแชท เลิกปักหมุดข้อความเก่าก่อน" และไม่มีหมุดเพิ่ม

#### Scenario: Not offered
- **WHEN** ข้อความเป็นข้อความลับหรือถูกยกเลิกการส่งแล้ว
- **THEN** ไม่มีปุ่ม "ปักหมุด"

### Requirement: The pin bar
A chat with pins SHALL show a bar under its header with the newest pin on one line and its place among the pins. Choosing the text SHALL scroll to that message and highlight it; a button SHALL move to the next pin, going round; another SHALL unpin the one shown.

#### Scenario: Going through pins
- **WHEN** แชทมีหมุด 3 ข้อความ
- **THEN** แถบแสดงหมุดล่าสุดพร้อม "1/3" กดลูกศรแล้วแสดงหมุดถัดไปเป็น "2/3" และจาก "3/3" กลับไป "1/3"
- **AND** กดที่ข้อความในแถบแล้วรายการข้อความเลื่อนไปที่ข้อความนั้นและไฮไลต์

#### Scenario: No pins
- **WHEN** แชทไม่มีหมุด
- **THEN** ไม่มีแถบหมุด

### Requirement: Pins follow the message
A pin SHALL show the message as it is now: edited text after an edit. A pin of a message that was unsent or deleted SHALL disappear by itself.

#### Scenario: Edited then unsent
- **WHEN** วิทยาแก้ข้อความที่สมชายปักหมุดไว้ แล้วต่อมายกเลิกการส่ง
- **THEN** แถบหมุดแสดงข้อความที่แก้แล้ว และหลังยกเลิกการส่งหมุดนั้นหายไป

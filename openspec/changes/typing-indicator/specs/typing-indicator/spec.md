## ADDED Requirements

### Requirement: Show when the other person is typing
While the open chat's contact is typing a message to us, the chat header SHALL show "กำลังพิมพ์…" under their name, announced politely to screen readers. It SHALL disappear when their message arrives, when they clear what they typed or leave the chat, when no typing signal has arrived for 6 seconds, or when they go offline. It SHALL NOT be stored, notified or counted as unread.

#### Scenario: Typing shows and the message clears it
- **WHEN** สมหญิง พิมพ์ในแชทกับเราขณะที่เราเปิดแชทเธออยู่
- **THEN** หัวแชทขึ้น "กำลังพิมพ์…" ภายใน 1 วินาที
- **AND** เมื่อข้อความของเธอมาถึง "กำลังพิมพ์…" หายไป

#### Scenario: It goes away by itself
- **WHEN** สมหญิงพิมพ์แล้วหยุดโดยไม่ส่ง และไม่พิมพ์ต่ออีก 6 วินาที
- **THEN** "กำลังพิมพ์…" หายไป

#### Scenario: Clearing the draft or leaving the chat clears it
- **WHEN** สมหญิงลบข้อความที่พิมพ์จนว่าง หรือเปลี่ยนไปแชทอื่น
- **THEN** "กำลังพิมพ์…" ที่เครื่องเราหายไปภายใน 1 วินาที

#### Scenario: Only the open chat shows it
- **WHEN** วิทยาพิมพ์ถึงเรา แต่เราเปิดแชทของสมหญิงอยู่
- **THEN** ไม่มี "กำลังพิมพ์…" ในแชทสมหญิง และไม่มีการแจ้งเตือน
- **AND** เมื่อเปิดแชทวิทยาระหว่างที่เขายังพิมพ์อยู่ จะเห็น "กำลังพิมพ์…"

### Requirement: Typing is sent only live and only to who we write to
The app SHALL send our typing state only to the contact of the open chat, only while that contact is online with an app that supports it, at most once every 3 seconds while typing, and a stop when the draft becomes empty, is sent, or the chat changes. It SHALL NOT be queued for an offline contact, and SHALL NOT be sent while writing a secret message or a message to several people.

#### Scenario: Nothing waits for an offline contact
- **WHEN** เราพิมพ์ในแชทของกมลที่ออฟไลน์อยู่ แล้วกมลกลับมาออนไลน์
- **THEN** กมลไม่เห็น "กำลังพิมพ์…" จนกว่าเราจะพิมพ์ต่อ

#### Scenario: Typing a secret is not announced
- **WHEN** เราเปิดโหมดข้อความลับแล้วพิมพ์
- **THEN** อีกฝ่ายไม่เห็น "กำลังพิมพ์…"

#### Scenario: An older app is left alone
- **WHEN** อีกฝ่ายใช้แอปรุ่นที่ยังไม่รองรับ
- **THEN** ไม่มีสถานะส่งไปหาเขา และไม่มีข้อผิดพลาดขึ้นที่เครื่องเรา

### Requirement: Turning typing off
Settings SHALL offer "บอกคนอื่นเมื่อฉันกำลังพิมพ์", on by default and kept across restarts. When it is off, the app SHALL send no typing state, and still show other people's.

#### Scenario: Switched off
- **WHEN** เราปิดสวิตช์แล้วพิมพ์ในแชทของสมหญิง
- **THEN** สมหญิงไม่เห็น "กำลังพิมพ์…"
- **AND** เมื่อสมหญิงพิมพ์ เรายังเห็น "กำลังพิมพ์…" ของเธอ

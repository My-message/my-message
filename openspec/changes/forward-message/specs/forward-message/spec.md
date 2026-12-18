## ADDED Requirements

### Requirement: Forward a message
A person SHALL be able to forward any message in a chat, theirs or ours, except a secret message or an unsent one, to one or more contacts. The text SHALL be shown and editable before sending, and an empty text SHALL NOT be sent. Each recipient SHALL get it as an ordinary message from the forwarder, in their own chat, with nothing saying where it came from.

#### Scenario: Forwarded to two people
- **WHEN** สมชายกด "ส่งต่อ" ที่ข้อความ "Wi-Fi: Office-5G รหัส 2468" จากวิทยา ติ๊กสมหญิงกับนภา แล้วกด "ส่งต่อ"
- **THEN** ข้อความขึ้นในแชทของสมชายกับสมหญิงและกับนภาเป็นข้อความที่สมชายส่ง
- **AND** สมหญิงและนภาได้รับเป็นข้อความจากสมชาย โดยไม่มีชื่อวิทยา

#### Scenario: Edited before sending
- **WHEN** สมชายแก้ข้อความในหน้าต่างส่งต่อเป็น "รหัส Wi-Fi ชั้น 5: 2468" ก่อนกดส่งต่อ
- **THEN** คนรับได้ข้อความที่แก้แล้ว และข้อความเดิมในแชทกับวิทยาไม่เปลี่ยน

#### Scenario: Not offered
- **WHEN** ข้อความเป็นข้อความลับหรือถูกยกเลิกการส่งแล้ว
- **THEN** ไม่มีปุ่ม "ส่งต่อ"

### Requirement: Forward a file
A person SHALL be able to forward a file in a chat that finished sending or receiving, to one or more contacts. It SHALL be sent from where it is on this device, as if dropped on each person. If the file is no longer there, the person SHALL be told and nothing SHALL be sent.

#### Scenario: A received file forwarded
- **WHEN** สมชายกด "ส่งต่อ" ที่ไฟล์ "สรุปประชุม.pdf" ที่รับจากสมหญิงเสร็จแล้ว แล้วเลือกวิทยา
- **THEN** วิทยาได้รับคำขอส่งไฟล์ "สรุปประชุม.pdf" จากสมชาย และไฟล์ขึ้นในแชทของสมชายกับวิทยา

#### Scenario: The file was moved
- **WHEN** ไฟล์ถูกลบหรือย้ายออกจากที่เดิมแล้วสมชายกดส่งต่อ
- **THEN** หน้าต่างแสดง "ไม่พบไฟล์ อาจถูกย้ายหรือลบไปแล้ว" และไม่มีอะไรถูกส่ง

### Requirement: Choosing people
The forward window SHALL list every contact with a name filter, allow one or more to be chosen up to the multi-send limit, and SHALL NOT allow choosing a contact whose key changed. After sending it SHALL say how many it reached, how many wait for people to come online, and who it could not reach and why, keeping those people chosen so the person can try again.

#### Scenario: Someone offline
- **WHEN** สมชายส่งต่อให้กมลที่ออฟไลน์อยู่
- **THEN** สรุปว่า "ส่งถึง 1 คน · 1 คนรอส่งเมื่อกลับมาออนไลน์" และกมลได้รับเมื่อกลับมา

#### Scenario: Key changed
- **WHEN** กุญแจของปิยะเปลี่ยน
- **THEN** ปิยะติ๊กไม่ได้ในหน้าต่างส่งต่อ และมีคำบอกว่ากุญแจเปลี่ยน

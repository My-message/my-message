import { expect, test, type Page } from "@playwright/test";
import { openChat } from "./helpers";

const list = (page: Page) => page.getByRole("list", { name: "ข้อความ" });
/** The message whose own text is exactly `body`. */
const message = (page: Page, body: string) =>
  list(page)
    .locator("li[data-id]")
    .filter({ has: page.locator(".bubble").getByText(body, { exact: true }) });
const bar = (page: Page) => page.getByRole("group", { name: "กำลังแก้ไขข้อความ" });
const box = (page: Page) => page.locator("#msg");

async function hoverAndClick(page: Page, body: string, button: string) {
  await message(page, body).hover();
  await message(page, body).getByRole("button", { name: button }).click();
}

/** Report an event as the core would. */
async function core(page: Page, payload: unknown) {
  await page.evaluate(async (p) => {
    const path = "/src/lib/mock.ts";
    const { mock } = await import(/* @vite-ignore */ path);
    mock.emit("core", p);
  }, payload);
}

const ours = "ได้เลยครับ กำลังส่ง";

test.beforeEach(async ({ page }) => {
  await page.goto("/");
  await openChat(page, "สมหญิง ใจดี");
});

test("edit a message, and what was being typed comes back", async ({ page }) => {
  await box(page).fill("ร่างค้างไว้");
  await hoverAndClick(page, ours, "แก้ไขข้อความนี้");
  await expect(bar(page)).toBeVisible();
  await expect(box(page)).toHaveValue(ours);
  await expect(box(page)).toBeFocused();
  await expect(page.getByRole("button", { name: "บันทึก" })).toBeVisible();
  await expect(page.getByRole("button", { name: "ข้อความลับ อ่านแล้วลบ" })).toBeDisabled();

  await box(page).fill("ได้เลยครับ ส่งให้แล้ว");
  await box(page).press("Enter");
  await expect(bar(page)).toHaveCount(0);
  const edited = message(page, "ได้เลยครับ ส่งให้แล้ว");
  await expect(edited.locator(".meta")).toContainText("แก้ไขแล้ว");
  await expect(message(page, ours)).toHaveCount(0);
  await expect(box(page)).toHaveValue("ร่างค้างไว้");
  // The reaction stays with the edited message.
  await expect(edited.locator(".chip")).toHaveText("👍 สมหญิง ใจดี");
});

test("Esc or the cross leaves the message as it was", async ({ page }) => {
  await hoverAndClick(page, ours, "แก้ไขข้อความนี้");
  await box(page).fill("เปลี่ยนใจ");
  await box(page).press("Escape");
  await expect(bar(page)).toHaveCount(0);
  await expect(box(page)).toHaveValue("");
  await expect(message(page, ours)).toHaveCount(1);

  await hoverAndClick(page, ours, "แก้ไขข้อความนี้");
  await bar(page).getByRole("button", { name: "ยกเลิกการแก้ไข" }).click();
  await expect(bar(page)).toHaveCount(0);
  await expect(message(page, ours).locator(".meta")).not.toContainText("แก้ไขแล้ว");

  // An empty edit is refused with a hint.
  await hoverAndClick(page, ours, "แก้ไขข้อความนี้");
  await box(page).fill("");
  await page.getByRole("button", { name: "บันทึก" }).click();
  await expect(page.getByRole("alert")).toHaveText("ข้อความว่าง ถ้าจะลบให้ใช้ ยกเลิกการส่ง");
});

test("unsend asks first, then leaves only a line", async ({ page }) => {
  await hoverAndClick(page, ours, "ยกเลิกการส่งข้อความนี้");
  const yes = page.getByRole("button", { name: "ยืนยันยกเลิกการส่ง" });
  await expect(yes).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(yes).toHaveCount(0);
  await expect(message(page, ours)).toHaveCount(1);

  await hoverAndClick(page, ours, "ยกเลิกการส่งข้อความนี้");
  await page.getByRole("button", { name: "ยืนยันยกเลิกการส่ง" }).click();
  await expect(message(page, ours)).toHaveCount(0);
  const line = message(page, "คุณยกเลิกการส่งข้อความนี้");
  await expect(line).toHaveCount(1);
  // Its reaction went, and it offers nothing any more.
  await expect(line.locator(".chip")).toHaveCount(0);
  await expect(line.getByRole("button")).toHaveCount(0);
});

test("old messages cannot be changed, and the buttons go when time is up", async ({ page }) => {
  await openChat(page, "วิทยา");
  const old = message(page, "เห็นแล้วครับ ขึ้นในเรดาร์เลย");
  await expect(old.getByRole("button", { name: "ตอบกลับข้อความนี้" })).toHaveCount(1);
  await expect(old.getByRole("button", { name: "แก้ไขข้อความนี้" })).toHaveCount(0);
  await expect(old.getByRole("button", { name: "ยกเลิกการส่งข้อความนี้" })).toHaveCount(0);
  // Theirs never can.
  await expect(message(page, "สวัสดีครับ ลองแอปใหม่อยู่").getByRole("button", { name: "แก้ไขข้อความนี้" })).toHaveCount(0);
});

test("the buttons disappear once 15 minutes have passed", async ({ page }) => {
  await page.clock.install();
  await page.goto("/");
  await openChat(page, "สมหญิง ใจดี");
  await expect(message(page, ours).getByRole("button", { name: "แก้ไขข้อความนี้" })).toHaveCount(1);
  // Written 11 minutes ago: 4 more and a tick of the 30 s clock.
  await page.clock.fastForward("04:31");
  await expect(message(page, ours).getByRole("button", { name: "แก้ไขข้อความนี้" })).toHaveCount(0);
  await expect(message(page, ours).getByRole("button", { name: "ยกเลิกการส่งข้อความนี้" })).toHaveCount(0);
});

test("their edits and unsends show, and a quote of an unsent message hides it", async ({ page }) => {
  await openChat(page, "วิทยา");
  await expect(message(page, "ไฟล์อยู่ในไดรฟ์กลาง โฟลเดอร์ IT").locator(".meta")).toContainText("แก้ไขแล้ว");
  await expect(message(page, "วิทยา ยกเลิกการส่งข้อความนี้")).toHaveCount(1);

  // Our message quoted by วิทยา is unsent (from another device of ours, as the core would report).
  const quoted = "เห็นแล้วครับ ขึ้นในเรดาร์เลย";
  const id = await message(page, quoted).getAttribute("data-id");
  await core(page, {
    kind: "changed",
    message: { id, contact: 2, outgoing: true, body: "", created_at: Date.now(), status: "read", unsent: true },
  });
  await expect(message(page, "คุณยกเลิกการส่งข้อความนี้")).toHaveCount(1);
  const quote = message(page, "ตั้งชื่อเครื่องตรงไหนครับ").locator(".quote");
  await expect(quote).toHaveText("ข้อความเดิมถูกยกเลิกแล้ว");
  await expect(quote).not.toContainText(quoted);
});

test("a message still waiting is edited without the mark, and cannot be unsent", async ({ page }) => {
  await openChat(page, "กมล");
  const waiting = "พรุ่งนี้เช้าเข้าออฟฟิศไหมครับ";
  await expect(message(page, waiting).getByRole("button", { name: "ยกเลิกการส่งข้อความนี้" })).toHaveCount(0);
  await hoverAndClick(page, waiting, "แก้ไขข้อความนี้");
  await box(page).fill("พรุ่งนี้บ่ายเข้าออฟฟิศไหมครับ");
  await box(page).press("Enter");
  const edited = message(page, "พรุ่งนี้บ่ายเข้าออฟฟิศไหมครับ");
  await expect(edited.locator(".meta")).toContainText("รอส่ง");
  await expect(edited.locator(".meta")).not.toContainText("แก้ไขแล้ว");
});

test("someone on an older app gets an error and nothing changes", async ({ page }) => {
  await openChat(page, "ธนา");
  const body = "ส่งเอกสารให้แล้วครับ";
  await hoverAndClick(page, body, "แก้ไขข้อความนี้");
  await box(page).fill("ส่งเอกสารสองชุดให้แล้วครับ");
  await box(page).press("Enter");
  await expect(page.getByRole("alert")).toHaveText("แอปของอีกฝ่ายยังไม่รองรับการแก้ไข");
  await expect(bar(page)).toBeVisible();
  await box(page).press("Escape");
  await expect(message(page, body)).toHaveCount(1);
});

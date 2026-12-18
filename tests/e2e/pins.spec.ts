import { expect, test, type Page } from "@playwright/test";
import { openChat } from "./helpers";

const list = (page: Page) => page.getByRole("list", { name: "ข้อความ" });
const message = (page: Page, body: string) =>
  list(page)
    .locator("li[data-id]")
    .filter({ has: page.locator(".bubble").getByText(body, { exact: true }) });
const bar = (page: Page) => page.getByRole("region", { name: "ข้อความที่ปักหมุด" });

async function pinIt(page: Page, body: string) {
  await message(page, body).hover();
  await message(page, body).getByRole("button", { name: "ปักหมุดข้อความนี้" }).click();
}

/** Report an event as the core would. */
async function core(page: Page, payload: unknown) {
  await page.evaluate(async (p) => {
    const path = "/src/lib/mock.ts";
    const { mock } = await import(/* @vite-ignore */ path);
    mock.emit("core", p);
  }, payload);
}

test.beforeEach(async ({ page }) => {
  await page.goto("/");
});

test("pin and unpin; a chat without pins has no bar", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  await expect(bar(page)).toHaveCount(0);
  await pinIt(page, "ส่งไฟล์รายงานเดือนนี้ให้หน่อยค่ะ");
  await expect(bar(page)).toContainText("สมหญิง ใจดี");
  await expect(bar(page)).toContainText("ส่งไฟล์รายงานเดือนนี้ให้หน่อยค่ะ");
  await expect(bar(page)).toContainText("1/1");
  await expect(bar(page).getByRole("button", { name: "หมุดถัดไป" })).toHaveCount(0);
  const m = message(page, "ส่งไฟล์รายงานเดือนนี้ให้หน่อยค่ะ");
  await expect(m.locator(".meta")).toContainText("ปักหมุดไว้");

  await m.hover();
  await m.getByRole("button", { name: "เลิกปักหมุดข้อความนี้" }).click();
  await expect(bar(page)).toHaveCount(0);
  await expect(m.locator(".meta")).not.toContainText("ปักหมุดไว้");
});

test("going through pins, round and round, and jumping to one", async ({ page }) => {
  await openChat(page, "วิทยา");
  await expect(bar(page)).toContainText("ไฟล์อยู่ในไดรฟ์กลาง โฟลเดอร์ IT");
  await pinIt(page, "เห็นแล้วครับ ขึ้นในเรดาร์เลย");
  await pinIt(page, "ตั้งชื่อเครื่องตรงไหนครับ");
  // Newest first.
  await expect(bar(page)).toContainText("ตั้งชื่อเครื่องตรงไหนครับ");
  await expect(bar(page)).toContainText("1/3");
  const next = bar(page).getByRole("button", { name: "หมุดถัดไป" });
  await next.click();
  await expect(bar(page)).toContainText("เห็นแล้วครับ ขึ้นในเรดาร์เลย");
  await expect(bar(page)).toContainText("คุณ");
  await expect(bar(page)).toContainText("2/3");
  await next.click();
  await expect(bar(page)).toContainText("3/3");
  await next.click();
  await expect(bar(page)).toContainText("1/3");

  await next.click();
  await next.click();
  await bar(page).getByRole("button", { name: /^ไปที่ข้อความที่ปักหมุด/ }).click();
  await expect(message(page, "ไฟล์อยู่ในไดรฟ์กลาง โฟลเดอร์ IT")).toHaveClass(/flash/);
  await expect(message(page, "ไฟล์อยู่ในไดรฟ์กลาง โฟลเดอร์ IT")).toBeInViewport();

  // Unpin from the bar takes off the one shown.
  await bar(page).getByRole("button", { name: "เลิกปักหมุดข้อความที่แสดงในแถบ" }).click();
  await expect(bar(page)).toContainText("/2");
  await expect(bar(page)).not.toContainText("ไฟล์อยู่ในไดรฟ์กลาง");
});

test("secret and unsent messages offer no pin", async ({ page }) => {
  await openChat(page, "วิทยา");
  await expect(message(page, "วิทยา ยกเลิกการส่งข้อความนี้").getByRole("button")).toHaveCount(0);
  await page.getByRole("button", { name: "ข้อความลับ อ่านแล้วลบ" }).click();
  await page.locator("#msg").fill("ลับมาก");
  await page.locator("#msg").press("Enter");
  const secret = list(page).locator("li").filter({ has: page.locator(".bubble.secret") }).last();
  await expect(secret).toBeVisible();
  await expect(secret.getByRole("button", { name: "ปักหมุดข้อความนี้" })).toHaveCount(0);
});

test("an eleventh pin is refused", async ({ page }) => {
  await openChat(page, "กมล");
  for (let i = 1; i <= 11; i++) {
    await page.locator("#msg").fill(`ข้อ ${i}`);
    await page.locator("#msg").press("Enter");
  }
  for (let i = 1; i <= 10; i++) await pinIt(page, `ข้อ ${i}`);
  await expect(bar(page)).toContainText("1/10");
  await pinIt(page, "ข้อ 11");
  await expect(page.getByRole("alert")).toHaveText("ปักหมุดได้ไม่เกิน 10 ข้อความต่อแชท เลิกปักหมุดข้อความเก่าก่อน");
  await expect(bar(page)).toContainText("1/10");
});

test("a pin shows the edited text, and goes when the message is unsent", async ({ page }) => {
  await openChat(page, "วิทยา");
  const id = await message(page, "ไฟล์อยู่ในไดรฟ์กลาง โฟลเดอร์ IT").getAttribute("data-id");
  const at = Date.now();
  await core(page, { kind: "changed", message: { id, contact: 2, outgoing: false, body: "ไฟล์อยู่ในไดรฟ์กลาง โฟลเดอร์ IT/2026", created_at: at, status: "read", edited: true } });
  await expect(bar(page)).toContainText("ไฟล์อยู่ในไดรฟ์กลาง โฟลเดอร์ IT/2026");
  await core(page, { kind: "changed", message: { id, contact: 2, outgoing: false, body: "", created_at: at, status: "read", unsent: true } });
  await expect(bar(page)).toHaveCount(0);
});

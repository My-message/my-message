import { expect, test, type Page } from "@playwright/test";
import { openChat } from "./helpers";

const list = (page: Page) => page.getByRole("list", { name: "ข้อความ" });
/** The message whose own text (not a quote of it) is exactly `body`. */
const message = (page: Page, body: string) =>
  list(page)
    .locator("li[data-id]")
    .filter({ has: page.locator(".bubble").getByText(body, { exact: true }) });
const bar = (page: Page) => page.getByRole("group", { name: "กำลังตอบกลับ" });
const replyButton = (page: Page, body: string) =>
  message(page, body).getByRole("button", { name: "ตอบกลับข้อความนี้" });

test.beforeEach(async ({ page }) => {
  await page.goto("/");
  await openChat(page, "สมหญิง ใจดี");
});

test("replying to their message shows the quote above the answer", async ({ page }) => {
  const question = "ส่งไฟล์รายงานเดือนนี้ให้หน่อยค่ะ";
  await message(page, question).hover();
  await replyButton(page, question).click();
  await expect(bar(page)).toContainText(`ตอบกลับ สมหญิง ใจดี: ${question}`);
  await expect(page.locator("#msg")).toBeFocused();

  await page.keyboard.type("ส่งแล้วครับ");
  await page.keyboard.press("Enter");
  await expect(bar(page)).toHaveCount(0);
  const quote = message(page, "ส่งแล้วครับ").getByRole("button", { name: /^ตอบกลับ สมหญิง ใจดี/ });
  await expect(quote).toContainText(question);

  // The next message is an ordinary one again.
  await page.locator("#msg").fill("อีกเรื่องครับ");
  await page.locator("#msg").press("Enter");
  await expect(message(page, "อีกเรื่องครับ").locator(".quote")).toHaveCount(0);
});

test("clicking the quote jumps to the original and highlights it", async ({ page }) => {
  const original = "ประมาณเก้าโมงครับ";
  // An old message far up the chat (from the older history).
  const target = message(page, original).first();
  await target.scrollIntoViewIfNeeded();
  await replyButton(page, original).first().click();
  await page.locator("#msg").fill("ยังเหมือนเดิมไหม");
  await page.locator("#msg").press("Enter");
  await expect(target).not.toBeInViewport();

  await message(page, "ยังเหมือนเดิมไหม").locator("button.quote").click();
  await expect(target).toBeInViewport();
  await expect(target).toHaveClass(/flash/);
});

test("replying to our own message, and from a right-click", async ({ page }) => {
  const ours = "ได้เลยครับ กำลังส่ง";
  await message(page, ours).locator(".bubble").click({ button: "right" });
  await expect(bar(page)).toContainText(`ตอบกลับ ข้อความของคุณ: ${ours}`);
  await page.keyboard.type("ส่งไปแล้วนะครับ");
  await page.keyboard.press("Enter");
  await expect(message(page, "ส่งไปแล้วนะครับ").locator("button.quote")).toContainText(new RegExp(`^คุณ\\s*${ours}$`));
});

test("Esc, the cross, another chat and secret mode drop the reply", async ({ page }) => {
  const q = "ขอบคุณค่ะ";
  await replyButton(page, q).click();
  await page.keyboard.press("Escape");
  await expect(bar(page)).toHaveCount(0);

  await replyButton(page, q).click();
  await bar(page).getByRole("button", { name: "ยกเลิกการตอบกลับ" }).click();
  await expect(bar(page)).toHaveCount(0);
  await expect(page.locator("#msg")).toBeFocused();

  await replyButton(page, q).click();
  await page.getByRole("button", { name: "ข้อความลับ อ่านแล้วลบ" }).click();
  await expect(bar(page)).toHaveCount(0);
  // And nothing can be quoted while writing a secret.
  await expect(list(page).getByRole("button", { name: "ตอบกลับข้อความนี้" })).toHaveCount(0);
  await page.getByRole("button", { name: "ข้อความลับ อ่านแล้วลบ" }).click();

  await replyButton(page, q).click();
  await openChat(page, "ธนา");
  await openChat(page, "สมหญิง ใจดี");
  await expect(bar(page)).toHaveCount(0);
});

test("quotes use this device's copy, and say when the original is gone", async ({ page }) => {
  await openChat(page, "วิทยา");
  const ours = "เห็นแล้วครับ ขึ้นในเรดาร์เลย";

  const kept = message(page, "ตั้งชื่อเครื่องตรงไหนครับ").locator(".quote");
  await expect(kept).toContainText(new RegExp(`^คุณ\\s*${ours}$`));
  await expect(kept).toHaveRole("button");

  const gone = message(page, "อันนี้ยังใช้ได้อยู่ไหมครับ").locator(".quote");
  await expect(gone).toContainText("เอกสารประกอบการประชุมไตรมาสก่อน");
  await expect(gone).toContainText("ข้อความเดิมไม่อยู่ในเครื่องนี้แล้ว");
  await expect(gone.getByRole("button")).toHaveCount(0);
  await expect(gone).not.toHaveRole("button");

  // The sender's own words for the quote are not shown: ours are.
  const misled = message(page, "เข้าใจแล้วครับ").locator(".quote");
  await expect(misled).toContainText(ours);
  await expect(misled).not.toContainText("คำที่ไม่เคยพิมพ์");
});

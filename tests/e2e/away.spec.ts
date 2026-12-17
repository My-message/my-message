import { expect, test, type Page } from "@playwright/test";
import { openChat } from "./helpers";

const statusButton = (page: Page) => page.getByRole("button", { name: /^สถานะของฉัน/ });
/** The status button opens a menu; its first item sets away. */
async function openAway(page: Page) {
  await statusButton(page).click();
  await page.getByRole("menuitem", { name: "ตั้งสถานะไม่อยู่…" }).click();
}
const dialog = (page: Page) => page.getByRole("dialog", { name: "สถานะไม่อยู่" });
const bar = (page: Page) => page.getByRole("status").filter({ hasText: "คุณตั้งสถานะไม่อยู่" });
const replySwitch = (page: Page) => dialog(page).getByRole("switch", { name: "ตอบกลับอัตโนมัติ" });
const messageField = (page: Page) => dialog(page).getByRole("textbox", { name: "ข้อความตอบกลับ" });

test.beforeEach(async ({ page }) => {
  await page.goto("/");
  await expect(statusButton(page)).toHaveAccessibleName(/ออนไลน์/);
});

test("going away shows the bar, and coming back removes it", async ({ page }) => {
  await openAway(page);
  await expect(replySwitch(page)).toHaveAttribute("aria-checked", "true");
  await messageField(page).fill("ประชุมถึงบ่ายสองครับ");
  await dialog(page).getByRole("button", { name: "ตั้งเป็นไม่อยู่" }).click();

  await expect(dialog(page)).toHaveCount(0);
  await expect(bar(page)).toContainText("ตอบกลับอัตโนมัติ: “ประชุมถึงบ่ายสองครับ”");
  await expect(statusButton(page)).toHaveAccessibleName(/ไม่อยู่/);

  await bar(page).getByRole("button", { name: "กลับมาแล้ว" }).click();
  await expect(bar(page)).toHaveCount(0);
  await expect(statusButton(page)).toHaveAccessibleName(/ออนไลน์/);
});

test("an empty or too long message is refused", async ({ page }) => {
  await openAway(page);
  await messageField(page).fill("   ");
  await dialog(page).getByRole("button", { name: "ตั้งเป็นไม่อยู่" }).click();
  await expect(dialog(page).getByRole("alert")).toHaveText("ใส่ข้อความตอบกลับก่อน");

  await messageField(page).fill("ก".repeat(501));
  await expect(dialog(page).getByText("501/500")).toBeVisible();
  await dialog(page).getByRole("button", { name: "ตั้งเป็นไม่อยู่" }).click();
  await expect(dialog(page).getByRole("alert")).toContainText("ไม่เกิน 500 ตัวอักษร");
  await expect(bar(page)).toHaveCount(0);
});

test("with the auto-reply off the message is not used", async ({ page }) => {
  await openAway(page);
  await replySwitch(page).click();
  await expect(replySwitch(page)).toHaveAttribute("aria-checked", "false");
  await expect(messageField(page)).toBeDisabled();
  await dialog(page).getByRole("button", { name: "ตั้งเป็นไม่อยู่" }).click();
  await expect(bar(page)).toContainText("ไม่ได้ตอบกลับอัตโนมัติ");
});

test("the default message can be put back", async ({ page }) => {
  await openAway(page);
  await messageField(page).fill("อะไรก็ได้");
  await dialog(page).getByRole("button", { name: "ใช้ข้อความเริ่มต้น" }).click();
  await expect(messageField(page)).toHaveValue(/ตอนนี้ไม่อยู่ที่เครื่อง/);
});

test("Ctrl+K can set away and come back", async ({ page }) => {
  await page.keyboard.press("Control+k");
  await page.getByRole("combobox").fill(">ไม่อยู่");
  await page.getByRole("option", { name: /ตั้งสถานะไม่อยู่/ }).click();
  await dialog(page).getByRole("button", { name: "ตั้งเป็นไม่อยู่" }).click();
  await expect(bar(page)).toBeVisible();

  await page.keyboard.press("Control+k");
  await page.getByRole("combobox").fill(">กลับมา");
  await page.getByRole("option", { name: /กลับมาแล้ว/ }).click();
  await expect(bar(page)).toHaveCount(0);
});

test("auto-replies are labelled in the chat, ordinary messages are not", async ({ page }) => {
  const list = page.getByRole("list", { name: "ข้อความ" });

  // One we sent while away earlier.
  await openChat(page, "วิทยา");
  const ours = list.locator("li[data-id]").filter({ hasText: "ตอนนี้ไม่อยู่ที่เครื่อง" });
  await expect(ours).toContainText("ตอบกลับอัตโนมัติ");
  await expect(list.locator("li[data-id]").filter({ hasText: "สวัสดีครับ ลองแอปใหม่อยู่" })).not.toContainText(
    "ตอบกลับอัตโนมัติ",
  );

  // นภา is away: writing to her brings her auto-reply, once.
  await openChat(page, "นภา");
  await page.locator("#msg").fill("ขอเอกสารลาหน่อยครับ");
  await page.locator("#msg").press("Enter");
  const theirs = list.locator("li[data-id]").filter({ hasText: "ลาพักร้อนถึงวันศุกร์" });
  await expect(theirs).toContainText("ตอบกลับอัตโนมัติ");
  await expect(list.locator("li[data-id]").filter({ hasText: "ขอเอกสารลาหน่อยครับ" })).not.toContainText(
    "ตอบกลับอัตโนมัติ",
  );
  await page.locator("#msg").fill("อีกเรื่องครับ");
  await page.locator("#msg").press("Enter");
  await page.waitForTimeout(1000);
  await expect(theirs).toHaveCount(1);
});

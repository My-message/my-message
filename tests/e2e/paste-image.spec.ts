import { expect, test } from "@playwright/test";
import { fileCard, openChat, pasteImage, pasteText } from "./helpers";

const preview = (page: import("@playwright/test").Page) => page.getByRole("group", { name: "ภาพที่วาง" });

test.beforeEach(async ({ page }) => {
  await page.goto("/");
});

test("pasting text is left alone", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  expect(await pasteText(page, "hello")).toBe(false);
  await expect(preview(page)).toHaveCount(0);
});

test("a pasted image waits for confirmation and Esc drops it", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  const before = await page.locator(".file").count();

  expect(await pasteImage(page, 300, 150)).toBe(true);
  await expect(preview(page)).toContainText("ส่งภาพนี้ให้ สมหญิง ใจดี?");
  await expect(preview(page)).toContainText("300×150");

  await page.locator("#msg").press("Escape");
  await expect(preview(page)).toHaveCount(0);
  await expect(page.locator(".file")).toHaveCount(before);
});

test("Enter sends the image and the chat shows it with a thumbnail", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  await pasteImage(page);
  await page.locator("#msg").press("Enter");
  await expect(preview(page)).toHaveCount(0);

  const card = fileCard(page, /ภาพหน้าจอ \d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d\.png/).last();
  await expect(card).toContainText("รออีกฝ่ายกดรับ");
  // The mock's recipient accepts a moment later.
  await expect(card).toContainText("เสร็จแล้ว");
  await expect(card.getByRole("button", { name: /เปิดภาพ/ }).locator("img")).toBeVisible();
});

test("the send button sends a pasted image even with no text", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  await pasteImage(page);
  await preview(page).getByRole("button", { name: "ส่งภาพ" }).click();
  await expect(fileCard(page, /ภาพหน้าจอ \d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d\.png/).last()).toBeVisible();
});

// Sending reloads the contact list, which used to wipe the draft.
test("text typed before pasting stays in the field", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  await page.locator("#msg").fill("ดูภาพนี้");
  await pasteImage(page);
  await page.locator("#msg").press("Enter");
  await expect(preview(page)).toHaveCount(0);
  await expect(page.locator("#msg")).toHaveValue("ดูภาพนี้");
});

test("an image cannot go as a secret message", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  await page.getByRole("button", { name: "ข้อความลับ อ่านแล้วลบ" }).click();
  await pasteImage(page);
  await preview(page).getByRole("button", { name: "ส่งภาพ" }).click();
  await expect(page.getByRole("alert")).toContainText("ภาพส่งเป็นข้อความลับไม่ได้");
  await expect(preview(page)).toBeVisible();
});

test("pasting for someone offline queues it, and it can be cancelled", async ({ page }) => {
  await openChat(page, "กมล");
  await pasteImage(page);
  await page.locator("#msg").press("Enter");

  const card = fileCard(page, /ภาพหน้าจอ \d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d\.png/).last();
  await expect(card).toContainText("รอส่ง");
  await card.getByRole("button", { name: /ยกเลิกไฟล์ที่รอส่ง/ }).click();
  await expect(fileCard(page, /ภาพหน้าจอ \d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d\.png/)).toHaveCount(0);
});

test("an incoming file can be accepted from its card", async ({ page }) => {
  await openChat(page, "ธนา");
  const card = fileCard(page, "budget-2027.xlsx");
  await expect(card).toContainText("รอคุณกดรับ");
  await card.getByRole("button", { name: "รับไฟล์" }).click();
  await expect(card).toContainText("กำลังรับ");

  // The transfer center shows the same state.
  await page.getByRole("button", { name: /ศูนย์ส่งไฟล์/ }).click();
  const center = page.getByRole("dialog", { name: "ศูนย์ส่งไฟล์" });
  await expect(center.getByText("budget-2027.xlsx")).toBeVisible();
  await expect(center.getByRole("button", { name: "รับไฟล์" })).toHaveCount(0);
});

test("an incoming file can be declined from its card", async ({ page }) => {
  await openChat(page, "ธนา");
  const card = fileCard(page, "budget-2027.xlsx");
  await card.getByRole("button", { name: "ปฏิเสธ" }).click();
  await expect(card).toContainText("ถูกปฏิเสธ");
  await expect(card.getByRole("button")).toHaveCount(0);
});

test("files sit in the chat in time order with their state", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  await expect(fileCard(page, "slides-q4.pptx")).toContainText("กำลังส่ง 62%");
  await expect(fileCard(page, "report-nov.pdf")).toContainText("เสร็จแล้ว");
  // Not images: no thumbnail.
  await expect(fileCard(page, "report-nov.pdf").locator(".shot")).toHaveCount(0);
});

test("received images show a thumbnail, and a moved one says so", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  // Thumbnails load once the card is in view.
  const shot = fileCard(page, "ภาพหน้าจอ 2026-12-15 09.12.40.png");
  await shot.scrollIntoViewIfNeeded();
  await expect(shot.locator("img")).toBeVisible();
  const moved = fileCard(page, "ภาพที่ถูกย้ายไปแล้ว.png");
  await moved.scrollIntoViewIfNeeded();
  await expect(moved).toContainText("ไม่พบไฟล์");
  await expect(moved.locator("img")).toHaveCount(0);
});

test("switching chats drops a pasted image that was not sent", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  await pasteImage(page);
  await expect(preview(page)).toBeVisible();
  await openChat(page, "วิทยา");
  await expect(preview(page)).toHaveCount(0);
});

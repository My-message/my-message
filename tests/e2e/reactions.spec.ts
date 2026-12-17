import { expect, test, type Page } from "@playwright/test";
import { openChat } from "./helpers";

const list = (page: Page) => page.getByRole("list", { name: "ข้อความ" });
/** The message whose own text is exactly `body`. */
const message = (page: Page, body: string) =>
  list(page)
    .locator("li[data-id]")
    .filter({ has: page.locator(".bubble").getByText(body, { exact: true }) });
const reactButton = (page: Page, body: string) =>
  message(page, body).getByRole("button", { name: "แสดงความรู้สึกต่อข้อความนี้" });
const picker = (page: Page) => page.getByRole("group", { name: "เลือกความรู้สึก" });

async function openPicker(page: Page, body: string) {
  await message(page, body).hover();
  await reactButton(page, body).click();
  await expect(picker(page)).toBeVisible();
}

test.beforeEach(async ({ page }) => {
  await page.goto("/");
  await openChat(page, "สมหญิง ใจดี");
});

test("react, change it, and take it back", async ({ page }) => {
  const body = "ขอบคุณค่ะ";
  await openPicker(page, body);
  await expect(picker(page).getByRole("button")).toHaveCount(6);
  await picker(page).getByRole("button", { name: "👍" }).click();
  await expect(picker(page)).toHaveCount(0);
  await expect(reactButton(page, body)).toBeFocused();
  const mine = message(page, body).locator(".chip.mine");
  await expect(mine).toHaveText("👍 คุณ");

  // The picker shows the current one, and a new pick replaces it.
  await openPicker(page, body);
  await expect(picker(page).getByRole("button", { name: "👍" })).toHaveAttribute("aria-pressed", "true");
  await expect(picker(page).getByRole("button", { name: "❤️" })).toHaveAttribute("aria-pressed", "false");
  await picker(page).getByRole("button", { name: "❤️" }).click();
  await expect(mine).toHaveText("❤️ คุณ");

  // Picking the same one again takes it back; so does the chip.
  await openPicker(page, body);
  await picker(page).getByRole("button", { name: "❤️" }).click();
  await expect(mine).toHaveCount(0);
  await openPicker(page, body);
  await picker(page).getByRole("button", { name: "😂" }).click();
  await message(page, body).getByRole("button", { name: /^ความรู้สึกของคุณ 😂/ }).click();
  await expect(message(page, body).locator(".chips")).toHaveCount(0);
});

test("their reaction shows with their name and cannot be removed by us", async ({ page }) => {
  const ours = message(page, "ได้เลยครับ กำลังส่ง");
  const theirs = ours.locator(".chip").filter({ hasText: "สมหญิง ใจดี" });
  await expect(theirs).toHaveText("👍 สมหญิง ใจดี");
  await expect(ours.locator(".chips").getByRole("button")).toHaveCount(0);

  // Ours sits next to it.
  await openPicker(page, "ได้เลยครับ กำลังส่ง");
  await picker(page).getByRole("button", { name: "🙏" }).click();
  await expect(ours.locator(".chip")).toHaveText(["🙏 คุณ", "👍 สมหญิง ใจดี"]);
});

test("Esc or a click elsewhere closes the picker without reacting", async ({ page }) => {
  const body = "ได้รับแล้วนะคะ";
  await openPicker(page, body);
  await picker(page).getByRole("button", { name: "😮" }).focus();
  await page.keyboard.press("Escape");
  await expect(picker(page)).toHaveCount(0);
  await expect(reactButton(page, body)).toBeFocused();

  await openPicker(page, body);
  await page.locator("#msg").click();
  await expect(picker(page)).toHaveCount(0);
  await expect(message(page, body).locator(".chips")).toHaveCount(0);
});

test("no reacting while writing a secret", async ({ page }) => {
  await openPicker(page, "ขอบคุณค่ะ");
  await page.getByRole("button", { name: "ข้อความลับ อ่านแล้วลบ" }).click();
  await expect(picker(page)).toHaveCount(0);
  await expect(list(page).getByRole("button", { name: "แสดงความรู้สึกต่อข้อความนี้" })).toHaveCount(0);
  // Reactions already there still show.
  await expect(message(page, "ได้เลยครับ กำลังส่ง").locator(".chip")).toHaveText("👍 สมหญิง ใจดี");
});

test("someone on an older app gets an error, and nothing is shown", async ({ page }) => {
  await openChat(page, "ธนา");
  const body = "เครื่องผมยังใช้แอปรุ่นเก่าอยู่ครับ";
  await openPicker(page, body);
  await picker(page).getByRole("button", { name: "👍" }).click();
  await expect(page.getByRole("alert")).toHaveText("แอปของอีกฝ่ายยังไม่รองรับปฏิกิริยา");
  await expect(message(page, body).locator(".chips")).toHaveCount(0);
});

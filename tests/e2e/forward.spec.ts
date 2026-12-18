import { expect, test, type Page } from "@playwright/test";
import { openChat } from "./helpers";

const list = (page: Page) => page.getByRole("list", { name: "ข้อความ" });
const message = (page: Page, body: string) =>
  list(page)
    .locator("li[data-id]")
    .filter({ has: page.locator(".bubble").getByText(body, { exact: true }) });
const dialog = (page: Page, name = "ส่งต่อข้อความ") => page.getByRole("dialog", { name });
const person = (page: Page, name: string, d = dialog(page)) =>
  d.getByRole("list", { name: "เลือกคนที่จะส่งต่อให้" }).getByRole("button").filter({ hasText: name });

async function forwardMessage(page: Page, body: string) {
  await message(page, body).hover();
  await message(page, body).getByRole("button", { name: "ส่งต่อข้อความนี้" }).click();
  await expect(dialog(page)).toBeVisible();
}

test.beforeEach(async ({ page }) => {
  await page.goto("/");
});

test("forward their message to two people", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  const body = "ส่งไฟล์รายงานเดือนนี้ให้หน่อยค่ะ";
  await forwardMessage(page, body);
  await expect(dialog(page).getByRole("textbox", { name: "ข้อความที่จะส่งต่อ" })).toHaveValue(body);
  await expect(dialog(page).getByRole("searchbox", { name: "ค้นหาชื่อ" })).toBeFocused();
  const send = dialog(page).getByRole("button", { name: /^ส่งต่อ/ });
  await expect(send).toBeDisabled();

  await person(page, "วิทยา").click();
  await person(page, "นภา").click();
  await expect(person(page, "วิทยา")).toHaveAttribute("aria-pressed", "true");
  await expect(send).toHaveText("ส่งต่อ (2 คน)");
  await send.click();
  await expect(dialog(page)).toHaveCount(0);
  await expect(page.getByText("ส่งถึง 2 คน")).toBeVisible();

  await openChat(page, "วิทยา");
  await expect(message(page, body)).toHaveClass(/me/);
  await openChat(page, "นภา");
  await expect(message(page, body)).toHaveClass(/me/);
});

test("edit before forwarding; the original stays", async ({ page }) => {
  await openChat(page, "วิทยา");
  const body = "ไฟล์อยู่ในไดรฟ์กลาง โฟลเดอร์ IT";
  await forwardMessage(page, body);
  const box = dialog(page).getByRole("textbox", { name: "ข้อความที่จะส่งต่อ" });
  await box.fill("   ");
  await person(page, "สมหญิง").click();
  await expect(dialog(page).getByRole("button", { name: /^ส่งต่อ/ })).toBeDisabled();
  await box.fill("ไฟล์อยู่ในไดรฟ์กลาง โฟลเดอร์ IT ชั้น 5");
  await box.press("Control+Enter");
  await expect(dialog(page)).toHaveCount(0);
  await expect(message(page, body)).toHaveCount(1);
  await openChat(page, "สมหญิง ใจดี");
  await expect(message(page, "ไฟล์อยู่ในไดรฟ์กลาง โฟลเดอร์ IT ชั้น 5")).toHaveClass(/me/);
});

test("unsent and secret messages cannot be forwarded", async ({ page }) => {
  await openChat(page, "วิทยา");
  await expect(message(page, "วิทยา ยกเลิกการส่งข้อความนี้").getByRole("button")).toHaveCount(0);
  await page.getByRole("button", { name: "ข้อความลับ อ่านแล้วลบ" }).click();
  await page.locator("#msg").fill("ลับมาก");
  await page.locator("#msg").press("Enter");
  const secret = list(page).locator("li").filter({ has: page.locator(".bubble.secret") }).last();
  await expect(secret).toBeVisible();
  await expect(secret.getByRole("button", { name: "ส่งต่อข้อความนี้" })).toHaveCount(0);
});

test("filter names; a changed key cannot be chosen; offline waits", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  await forwardMessage(page, "ขอบคุณค่ะ");
  await expect(person(page, "ปิยะ")).toBeDisabled();
  await expect(person(page, "ปิยะ")).toContainText("กุญแจเปลี่ยน");
  await dialog(page).getByRole("searchbox", { name: "ค้นหาชื่อ" }).fill("กม");
  await expect(dialog(page).getByRole("list", { name: "เลือกคนที่จะส่งต่อให้" }).getByRole("button")).toHaveCount(1);
  await expect(person(page, "กมล")).toContainText("รอส่ง");
  await person(page, "กมล").click();
  await dialog(page).getByRole("searchbox", { name: "ค้นหาชื่อ" }).fill("ไม่มีใครชื่อนี้");
  await expect(dialog(page).getByText("ไม่พบชื่อนี้")).toBeVisible();
  // The choice survives the filter.
  await dialog(page).getByRole("button", { name: "ส่งต่อ (1 คน)" }).click();
  await expect(page.getByText("ส่งถึง 1 คน · 1 คนรอส่งเมื่อกลับมาออนไลน์")).toBeVisible();
});

test("Esc closes the window without sending", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  await forwardMessage(page, "ขอบคุณค่ะ");
  await person(page, "วิทยา").click();
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toHaveCount(0);
  await openChat(page, "วิทยา");
  await expect(message(page, "ขอบคุณค่ะ")).toHaveCount(0);
});

test("forward a finished file; a moved file is refused", async ({ page }) => {
  await openChat(page, "สมหญิง ใจดี");
  // Only finished files offer it.
  await expect(page.getByRole("button", { name: "ส่งต่อไฟล์ slides-q4.pptx" })).toHaveCount(0);
  await page.getByRole("button", { name: "ส่งต่อไฟล์ report-nov.pdf" }).click();
  const d = dialog(page, "ส่งต่อไฟล์");
  await expect(d).toContainText("report-nov.pdf");
  await person(page, "วิทยา", d).click();
  await d.getByRole("button", { name: "ส่งต่อ (1 คน)" }).click();
  await expect(d).toHaveCount(0);
  await expect(page.getByText("ส่งถึง 1 คน")).toBeVisible();
  await openChat(page, "วิทยา");
  await expect(list(page).getByText("report-nov.pdf")).toBeVisible();

  await openChat(page, "สมหญิง ใจดี");
  await page.getByRole("button", { name: "ส่งต่อไฟล์ ภาพที่ถูกย้ายไปแล้ว.png" }).click();
  await person(page, "วิทยา", d).click();
  await d.getByRole("button", { name: "ส่งต่อ (1 คน)" }).click();
  await expect(d.getByRole("alert")).toContainText("ไม่พบไฟล์ อาจถูกย้ายหรือลบไปแล้ว");
});

test("sending to several people still sums up the same way", async ({ page }) => {
  await page.getByRole("button", { name: "ส่งถึงหลายคน" }).click();
  const people = page.getByRole("list", { name: "รายชื่อ" });
  await people.getByRole("button", { name: /วิทยา/ }).click();
  await people.getByRole("button", { name: /กมล/ }).click();
  await page.getByRole("button", { name: "เขียนข้อความ" }).click();
  const d = page.getByRole("dialog", { name: "ส่งถึงหลายคน" });
  await d.getByRole("textbox").fill("ประชุมบ่ายสาม");
  await d.getByRole("button", { name: "ส่งถึง 2 คน" }).click();
  await expect(d).toHaveCount(0);
  await expect(page.getByText("ส่งถึง 2 คน · 1 คนรอส่งเมื่อกลับมาออนไลน์")).toBeVisible();
});

import { expect, test, type Page } from "@playwright/test";
import { openChat } from "./helpers";

const chat = (page: Page, name: string) => page.getByRole("region", { name: `ห้องแชทกับ ${name}` });
const shown = (page: Page, name: string) => chat(page, name).locator("header .typing");

/** Report an event as the core would. */
async function core(page: Page, payload: unknown) {
  await page.evaluate(async (p) => {
    // A path the dev server serves, not one TypeScript can resolve.
    const path = "/src/lib/mock.ts";
    const { mock } = await import(/* @vite-ignore */ path);
    mock.emit("core", p);
  }, payload);
}

/** What we told the core to send, and forget it. */
async function sent(page: Page) {
  return page.evaluate(async () => {
    const path = "/src/lib/mock.ts";
    const { mock } = await import(/* @vite-ignore */ path);
    return mock.typingSent.splice(0);
  });
}

const fromSomying = (body: string) => ({
  kind: "message",
  message: { id: "8".repeat(26), contact: 1, outgoing: false, body, created_at: Date.now(), status: "delivered" },
});

test.beforeEach(async ({ page }) => {
  await page.goto("/");
  await openChat(page, "สมหญิง ใจดี");
  await sent(page);
});

test("their typing shows in the header and their message clears it", async ({ page }) => {
  await core(page, { kind: "typing", contact: 1, typing: true });
  await expect(shown(page, "สมหญิง ใจดี")).toHaveText("กำลังพิมพ์…");
  await expect(chat(page, "สมหญิง ใจดี").getByRole("status").filter({ hasText: "กำลังพิมพ์" })).toHaveText(
    "สมหญิง ใจดี กำลังพิมพ์",
  );
  await core(page, fromSomying("ว่างค่ะ"));
  await expect(shown(page, "สมหญิง ใจดี")).toHaveCount(0);
  // The usual line is back.
  await expect(chat(page, "สมหญิง ใจดี").locator("header .sub")).toContainText("192.168.1.20");
});

test("a stop clears it, and so do 6 seconds without news", async ({ page }) => {
  await core(page, { kind: "typing", contact: 1, typing: true });
  await expect(shown(page, "สมหญิง ใจดี")).toBeVisible();
  await core(page, { kind: "typing", contact: 1, typing: false });
  await expect(shown(page, "สมหญิง ใจดี")).toHaveCount(0);

  await core(page, { kind: "typing", contact: 1, typing: true });
  await expect(shown(page, "สมหญิง ใจดี")).toBeVisible();
  await page.waitForTimeout(4000);
  await expect(shown(page, "สมหญิง ใจดี")).toBeVisible();
  await expect(shown(page, "สมหญิง ใจดี")).toHaveCount(0, { timeout: 4000 });
});

test("only the chat of the person typing shows it", async ({ page }) => {
  await core(page, { kind: "typing", contact: 2, typing: true });
  await page.waitForTimeout(300);
  await expect(shown(page, "สมหญิง ใจดี")).toHaveCount(0);
  await openChat(page, "วิทยา");
  await expect(shown(page, "วิทยา")).toHaveText("กำลังพิมพ์…");
});

test("our typing is sent every 3 seconds at most, with one stop", async ({ page }) => {
  const box = page.locator("#msg");
  await box.pressSequentially("ส่งให้");
  expect(await sent(page)).toEqual([{ contact: 1, typing: true }]);
  // Still typing after 3 s: said again.
  await page.waitForTimeout(3100);
  await box.pressSequentially("นะ");
  expect(await sent(page)).toEqual([{ contact: 1, typing: true }]);
  await box.fill("");
  await box.dispatchEvent("input");
  expect(await sent(page)).toEqual([{ contact: 1, typing: false }]);

  // Changing chat stops it.
  await box.pressSequentially("อีกเรื่อง");
  expect(await sent(page)).toEqual([{ contact: 1, typing: true }]);
  await openChat(page, "วิทยา");
  expect(await sent(page)).toEqual([{ contact: 1, typing: false }]);
});

test("sending a message stops our typing", async ({ page }) => {
  const box = page.locator("#msg");
  await box.pressSequentially("ได้เลย");
  await box.press("Enter");
  await expect(chat(page, "สมหญิง ใจดี").getByText("ได้เลย", { exact: true })).toBeVisible();
  expect(await sent(page)).toEqual([
    { contact: 1, typing: true },
    { contact: 1, typing: false },
  ]);
});

test("writing a secret, or to someone offline, sends nothing", async ({ page }) => {
  await page.getByRole("button", { name: "ข้อความลับ อ่านแล้วลบ" }).click();
  await page.locator("#msg").pressSequentially("ลับมาก");
  expect(await sent(page)).toEqual([]);

  await openChat(page, "กมล");
  await sent(page);
  await page.locator("#msg").pressSequentially("ฝากไว้ก่อน");
  expect(await sent(page)).toEqual([]);
});

test("switched off in settings, ours is not sent but theirs still shows", async ({ page }) => {
  await page.getByRole("button", { name: "ตั้งค่าและโปรไฟล์ของฉัน" }).click();
  await page.getByRole("button", { name: "ความปลอดภัยและเครือข่าย" }).click();
  const sw = page.getByRole("switch", { name: "บอกคนอื่นเมื่อฉันกำลังพิมพ์" });
  await expect(sw).toHaveAttribute("aria-checked", "true");
  await sw.click();
  await expect(page.getByText("บันทึกแล้ว มีผลทันที")).toBeVisible();
  await page.keyboard.press("Escape");

  await page.locator("#msg").pressSequentially("เงียบ ๆ");
  expect(await sent(page)).toEqual([]);
  await core(page, { kind: "typing", contact: 1, typing: true });
  await expect(shown(page, "สมหญิง ใจดี")).toBeVisible();
});

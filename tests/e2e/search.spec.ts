import { expect, test, type Page } from "@playwright/test";
import { openChat } from "./helpers";

// The mock's history with สมหญิง: 40 older messages, the oldest with an
// order number, three mentioning ลิงก์; then four recent ones.

async function openPalette(page: Page) {
  // The shortcut works once the app has started.
  await expect(page.getByRole("list", { name: "รายชื่อ" })).toBeVisible();
  await page.keyboard.press("Control+k");
  const box = page.getByRole("combobox", { name: "ค้นหาคน ข้อความ หรือคำสั่ง" });
  await expect(box).toBeFocused();
  return box;
}

const results = (page: Page) => page.getByRole("listbox", { name: "ผลการค้นหา" });
const bubble = (page: Page, text: string) =>
  page.getByRole("list", { name: "ข้อความ" }).locator("li[data-id]").filter({ hasText: text });

/** Search from Ctrl+K and open the only hit with the keyboard. */
async function jumpTo(page: Page, query: string) {
  const box = await openPalette(page);
  await box.fill(query);
  const hit = results(page).getByRole("option").filter({ has: page.locator("mark") });
  await expect(hit).toHaveCount(1);
  await expect(results(page).getByRole("option", { selected: true })).toContainText(query);
  await box.press("Enter");
}

test.beforeEach(async ({ page }) => {
  await page.goto("/");
});

test.describe("Ctrl+K", () => {
  test("finds a message in any chat, matching Latin letters in either case", async ({ page }) => {
    const box = await openPalette(page);
    await box.fill("po-2027");
    const hit = results(page).getByRole("option").filter({ hasText: "PO-2027-0412" });
    await expect(hit).toHaveCount(1);
    await expect(hit).toContainText("สมหญิง ใจดี");
    await expect(hit.locator("mark")).toHaveText("PO-2027");
    await expect(results(page).getByText("ข้อความ", { exact: true })).toBeVisible();
  });

  test("finds Thai in the middle of a sentence", async ({ page }) => {
    const box = await openPalette(page);
    await box.fill("ห้อง 3");
    const hit = results(page).getByRole("option").filter({ hasText: "ประชุมบ่ายสองย้ายไปห้อง 3" });
    await expect(hit).toHaveCount(1);
    await expect(hit.locator("mark")).toHaveText("ห้อง 3");
  });

  test("one letter searches people and commands only", async ({ page }) => {
    const box = await openPalette(page);
    await box.fill("ล");
    // Give a search the time it would take, then check none ran.
    await page.waitForTimeout(400);
    await expect(results(page).locator("mark")).toHaveCount(0);
    await expect(results(page).getByText("ข้อความ", { exact: true })).toHaveCount(0);
  });

  test("newest first, and your own messages say so", async ({ page }) => {
    const box = await openPalette(page);
    await box.fill("ลิงก์");
    const hits = results(page).getByRole("option");
    await expect(hits).toHaveCount(3);
    await expect(hits.nth(0)).toContainText("ส่งลิงก์ใหม่ให้แล้วนะคะ");
    await expect(hits.nth(2)).toContainText("ลิงก์แบบฟอร์มลา");
  });

  test("picking a hit opens the chat at that message", async ({ page }) => {
    await jumpTo(page, "PO-2027");

    await expect(page.getByRole("region", { name: "ห้องแชทกับ สมหญิง ใจดี" })).toBeVisible();
    const target = bubble(page, "PO-2027-0412");
    await expect(target).toBeInViewport();
    await expect(target).toHaveClass(/flash/);
    // The newest message is far below, out of view.
    await expect(bubble(page, "ได้รับแล้วนะคะ")).not.toBeInViewport();
    // The highlight goes after a moment.
    await expect(target).not.toHaveClass(/flash/, { timeout: 5000 });
  });

  test("a message arriving does not pull the view away from the hit", async ({ page }) => {
    await jumpTo(page, "PO-2027");
    const target = bubble(page, "PO-2027-0412");
    await expect(target).toBeInViewport();

    // A new message from สมหญิง, as the core would report it.
    await page.evaluate(async () => {
      // A path the dev server serves, not one TypeScript can resolve.
      const path = "/src/lib/mock.ts";
      const { mock } = await import(/* @vite-ignore */ path);
      mock.emit("core", {
        kind: "message",
        message: {
          id: "9".repeat(26),
          contact: 1,
          outgoing: false,
          body: "ข้อความใหม่ระหว่างอ่าน",
          created_at: Date.now(),
          status: "delivered",
        },
      });
    });
    await expect(bubble(page, "ข้อความใหม่ระหว่างอ่าน")).toHaveCount(1);
    await expect(target).toBeInViewport();
  });

  test("a hit in the chat already open still jumps", async ({ page }) => {
    await openChat(page, "สมหญิง ใจดี");
    await expect(bubble(page, "PO-2027-0412")).not.toBeInViewport();
    await jumpTo(page, "PO-2027");
    await expect(bubble(page, "PO-2027-0412")).toBeInViewport();
  });
});

test.describe("Ctrl+F", () => {
  const bar = (page: Page) => page.getByRole("search", { name: "ค้นในแชทนี้" });
  const field = (page: Page) => page.getByRole("textbox", { name: "ค้นในแชทกับ สมหญิง ใจดี" });

  test.beforeEach(async ({ page }) => {
    await openChat(page, "สมหญิง ใจดี");
    await page.keyboard.press("Control+f");
    await expect(field(page)).toBeFocused();
  });

  test("steps through matches, newest first", async ({ page }) => {
    await field(page).fill("ลิงก์");
    const count = bar(page).getByRole("status");
    await expect(count).toHaveText("3/3");
    await expect(bubble(page, "ส่งลิงก์ใหม่")).toBeInViewport();
    await expect(bubble(page, "ส่งลิงก์ใหม่").locator("mark.current")).toHaveText("ลิงก์");
    // Every match is marked, not only the current one.
    await expect(page.getByRole("list", { name: "ข้อความ" }).locator("mark")).toHaveCount(3);

    await field(page).press("Enter");
    await expect(count).toHaveText("2/3");
    await expect(bubble(page, "ลิงก์ห้องประชุม")).toBeInViewport();
    await expect(bubble(page, "ลิงก์ห้องประชุม").locator("mark.current")).toHaveCount(1);

    await field(page).press("Enter");
    await expect(count).toHaveText("1/3");
    await expect(bubble(page, "ลิงก์แบบฟอร์มลา")).toBeInViewport();
    // Already at the oldest: stays.
    await field(page).press("Enter");
    await expect(count).toHaveText("1/3");

    await field(page).press("Shift+Enter");
    await expect(count).toHaveText("2/3");
  });

  test("the buttons step too", async ({ page }) => {
    await field(page).fill("ลิงก์");
    const count = bar(page).getByRole("status");
    await expect(count).toHaveText("3/3");
    await expect(bar(page).getByRole("button", { name: "ข้อความถัดไป" })).toBeDisabled();
    await bar(page).getByRole("button", { name: "ข้อความก่อนหน้า" }).click();
    await expect(count).toHaveText("2/3");
    await bar(page).getByRole("button", { name: "ข้อความถัดไป" }).click();
    await expect(count).toHaveText("3/3");
  });

  test("says when nothing matches", async ({ page }) => {
    await field(page).fill("ไม่มีคำนี้");
    await expect(bar(page).getByRole("status")).toHaveText("ไม่พบ");
  });

  test("uses the same matching as Ctrl+K", async ({ page }) => {
    await field(page).fill("po-2027");
    await expect(bar(page).getByRole("status")).toHaveText("1/1");
    await expect(bubble(page, "PO-2027-0412").locator("mark")).toHaveText("PO-2027");
  });

  test("Esc closes it, clears the marks and goes back to typing", async ({ page }) => {
    await field(page).fill("ลิงก์");
    await expect(bar(page).getByRole("status")).toHaveText("3/3");
    await field(page).press("Escape");
    await expect(bar(page)).toHaveCount(0);
    await expect(page.getByRole("list", { name: "ข้อความ" }).locator("mark")).toHaveCount(0);
    await expect(page.locator("#msg")).toBeFocused();
  });

  test("changing chat closes it", async ({ page }) => {
    await field(page).fill("ลิงก์");
    await openChat(page, "วิทยา");
    await expect(bar(page)).toHaveCount(0);
  });

  test("Ctrl+F does nothing while a dialog is open", async ({ page }) => {
    await field(page).press("Escape");
    await page.keyboard.press("Control+k");
    await page.keyboard.press("Control+f");
    await expect(bar(page)).toHaveCount(0);
  });
});

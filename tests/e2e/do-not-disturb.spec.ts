import { expect, test, type Page } from "@playwright/test";
import { openChat } from "./helpers";

const statusButton = (page: Page) => page.getByRole("button", { name: /^สถานะของฉัน/ });
const dndBar = (page: Page) => page.getByRole("status").filter({ hasText: "ข้อความยังเข้าตามปกติ" });
const bell = (page: Page, name: string) => page.getByRole("button", { name: new RegExp(`^การแจ้งเตือนของ ${name}`) });
const row = (page: Page, name: string) => page.getByRole("list", { name: "รายชื่อ" }).getByRole("button").filter({ hasText: name });

/** A message from `contact` arrives; returns whether it would notify. */
async function receive(page: Page, contact: number, body: string) {
  return page.evaluate(
    async ([contact, body]) => {
      const path = "/src/lib/mock.ts";
      const { mock } = await import(/* @vite-ignore */ path);
      mock.receive(contact, body);
      return mock.notified.at(-1).shown as boolean;
    },
    [contact, body] as const,
  );
}

test.beforeEach(async ({ page }) => {
  await page.goto("/");
  await expect(statusButton(page)).toBeVisible();
});

test("mute one person for an hour, others still notify", async ({ page }) => {
  await openChat(page, "วิทยา");
  await expect(bell(page, "วิทยา")).toHaveAccessibleName(/เปิดอยู่/);
  await bell(page, "วิทยา").click();
  const menu = page.getByRole("menu", { name: "การแจ้งเตือนของ วิทยา" });
  await expect(menu.getByRole("menuitem").first()).toBeFocused();
  await menu.getByRole("menuitem", { name: "ปิดเสียง 1 ชั่วโมง" }).click();
  await expect(menu).toHaveCount(0);
  await expect(bell(page, "วิทยา")).toHaveAccessibleName(/ปิดเสียงถึง \d\d:\d\d/);
  await expect(row(page, "วิทยา")).toContainText("ปิดเสียงอยู่");

  await page.getByRole("button", { name: /^แชทกับ สมหญิง/ }).first().click();
  expect(await receive(page, 2, "เช็คอีเมลหน่อยครับ")).toBe(false);
  expect(await receive(page, 1, "ถึงแล้วค่ะ")).toBe(true);
  // Still counted as unread.
  await expect(row(page, "วิทยา")).toContainText(/1\s*ข้อความยังไม่อ่าน/);
});

test("unmute from the bell, and a mute kept from before shows", async ({ page }) => {
  await expect(row(page, "ปิยะ")).toContainText("ปิดเสียงอยู่");
  await openChat(page, "ปิยะ");
  await expect(bell(page, "ปิยะ")).toHaveAccessibleName(/ปิดเสียงจนกว่าจะเปิดเอง/);
  await bell(page, "ปิยะ").click();
  await page.getByRole("menuitem", { name: "เปิดการแจ้งเตือน" }).click();
  await expect(bell(page, "ปิยะ")).toHaveAccessibleName(/เปิดอยู่/);
  await expect(row(page, "ปิยะ")).not.toContainText("ปิดเสียงอยู่");
  expect(await receive(page, 3, "สวัสดี")).toBe(true);
});

test("Esc closes the menu and gives focus back", async ({ page }) => {
  await openChat(page, "วิทยา");
  await bell(page, "วิทยา").click();
  await page.keyboard.press("ArrowDown");
  await expect(page.getByRole("menuitem", { name: "ปิดเสียง 8 ชั่วโมง" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menu")).toHaveCount(0);
  await expect(bell(page, "วิทยา")).toBeFocused();
});

test("do not disturb from the status button quiets everyone until turned off", async ({ page }) => {
  await statusButton(page).click();
  await page.getByRole("menuitem", { name: "ห้ามรบกวนจนกว่าจะปิดเอง" }).click();
  await expect(dndBar(page)).toContainText("ห้ามรบกวนจนกว่าจะปิดเอง");
  await expect(statusButton(page)).toHaveAccessibleName(/ห้ามรบกวน/);
  expect(await receive(page, 1, "ด่วนค่ะ")).toBe(false);
  expect(await receive(page, 2, "ด่วนครับ")).toBe(false);
  await expect(row(page, "สมหญิง")).toContainText(/3\s*ข้อความยังไม่อ่าน/);

  await dndBar(page).getByRole("button", { name: "ปิดห้ามรบกวน" }).click();
  await expect(dndBar(page)).toHaveCount(0);
  expect(await receive(page, 1, "อีกเรื่องค่ะ")).toBe(true);
});

test("timed do not disturb shows until when, and ends by itself", async ({ page }) => {
  await page.clock.install({ time: new Date("2026-12-17T14:00:00") });
  await page.goto("/");
  await statusButton(page).click();
  await page.getByRole("menuitem", { name: "ห้ามรบกวน 1 ชั่วโมง" }).click();
  await expect(dndBar(page)).toContainText("ห้ามรบกวนถึง 15:00");
  await page.clock.fastForward("01:00:31");
  await expect(dndBar(page)).toHaveCount(0);
  await expect(statusButton(page)).not.toHaveAccessibleName(/ห้ามรบกวน/);
  expect(await receive(page, 1, "หมดเวลาแล้ว")).toBe(true);

  await statusButton(page).click();
  await page.getByRole("menuitem", { name: "ห้ามรบกวนถึง 8 โมงเช้าพรุ่งนี้" }).click();
  await expect(dndBar(page)).toContainText("ห้ามรบกวนถึงพรุ่งนี้ 08:00");
});

test("a timed mute ends by itself", async ({ page }) => {
  await page.clock.install();
  await page.goto("/");
  await openChat(page, "วิทยา");
  await bell(page, "วิทยา").click();
  await page.getByRole("menuitem", { name: "ปิดเสียง 1 ชั่วโมง" }).click();
  await expect(bell(page, "วิทยา")).toHaveAccessibleName(/ปิดเสียงถึง/);
  await page.clock.fastForward("01:00:31");
  await expect(bell(page, "วิทยา")).toHaveAccessibleName(/เปิดอยู่/);
  expect(await receive(page, 2, "กลับมาเด้งแล้ว")).toBe(true);
});

test("Ctrl+K turns do not disturb and a mute on and off", async ({ page }) => {
  const run = async (label: string) => {
    await page.keyboard.press("Control+k");
    await page.getByRole("combobox").fill(`>${label}`);
    await page.getByRole("option", { name: label }).first().click();
  };
  await run("ห้ามรบกวน 1 ชั่วโมง");
  await expect(dndBar(page)).toContainText("ห้ามรบกวนถึง");
  await run("ปิดห้ามรบกวน");
  await expect(dndBar(page)).toHaveCount(0);

  await openChat(page, "วิทยา");
  await run("ปิดเสียง / เปิดเสียง");
  await expect(bell(page, "วิทยา")).toHaveAccessibleName(/ปิดเสียงจนกว่าจะเปิดเอง/);
  await run("ปิดเสียง / เปิดเสียง");
  await expect(bell(page, "วิทยา")).toHaveAccessibleName(/เปิดอยู่/);
});

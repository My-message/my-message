import { expect, test, type Page } from "@playwright/test";

async function openSecuritySettings(page: Page) {
  await page.getByRole("button", { name: "ตั้งค่าและโปรไฟล์ของฉัน" }).click();
  await page.getByRole("button", { name: "ความปลอดภัยและเครือข่าย" }).click();
  return page.getByRole("switch", { name: "เปิด my-message เองเมื่อเข้าสู่ระบบ" });
}

test("the switch turns launch at login on and off", async ({ page }) => {
  await page.goto("/");
  const sw = await openSecuritySettings(page);
  await expect(sw).toHaveAttribute("aria-checked", "false");
  await sw.click();
  await expect(sw).toHaveAttribute("aria-checked", "true");
  await expect(page.getByText("my-message จะเปิดเองและอยู่ใน tray")).toBeVisible();
  await sw.click();
  await expect(sw).toHaveAttribute("aria-checked", "false");
});

test("when the system refuses, the reason shows and the switch stays put", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => localStorage.setItem("mock.autostartFail", "1"));
  const sw = await openSecuritySettings(page);
  await sw.click();
  await expect(page.getByText(/ตั้งค่าการเปิดเองไม่ได้/)).toBeVisible();
  await expect(sw).toHaveAttribute("aria-checked", "false");
});

async function onboard(page: Page, autostart: boolean) {
  await page.goto("/?mock=fresh");
  const box = page.getByRole("checkbox", { name: /เปิด my-message เองเมื่อเข้าสู่ระบบ/ });
  await expect(box).toBeChecked();
  if (!autostart) await box.uncheck();
  await page.getByLabel("ชื่อที่คนในวงจะเห็น").fill("ทดสอบ");
  await page.getByRole("button", { name: "เริ่มใช้งาน" }).click();
}

test("first run turns it on by default", async ({ page }) => {
  await onboard(page, true);
  await expect(await openSecuritySettings(page)).toHaveAttribute("aria-checked", "true");
});

test("first run leaves it off when unticked", async ({ page }) => {
  await onboard(page, false);
  await expect(await openSecuritySettings(page)).toHaveAttribute("aria-checked", "false");
});

import { expect, type Page } from "@playwright/test";

/** Open the chat with someone from the contact list. */
export async function openChat(page: Page, name: string) {
  await page.getByRole("list", { name: "รายชื่อ" }).getByRole("button", { name: new RegExp(name) }).click();
  await expect(page.getByRole("region", { name: `ห้องแชทกับ ${name}` })).toBeVisible();
}

/**
 * Paste into the message field what the clipboard would hold after
 * Win+Shift+S: a PNG drawn in the page. Returns whether the app took over
 * the paste (it should only for images).
 */
export async function pasteImage(page: Page, width = 300, height = 150) {
  return page.locator("#msg").evaluate(
    async (input, [w, h]) => {
      const c = document.createElement("canvas");
      c.width = w;
      c.height = h;
      const g = c.getContext("2d")!;
      g.fillStyle = "#e33";
      g.fillRect(0, 0, w, h);
      const blob = await new Promise<Blob>((ok) => c.toBlob((b) => ok(b!), "image/png"));
      const d = new DataTransfer();
      d.items.add(new File([blob], "image.png", { type: "image/png" }));
      const e = new ClipboardEvent("paste", { clipboardData: d, bubbles: true, cancelable: true });
      input.dispatchEvent(e);
      return e.defaultPrevented;
    },
    [width, height] as const,
  );
}

/** Paste plain text the same way. */
export async function pasteText(page: Page, text: string) {
  return page.locator("#msg").evaluate((input, t) => {
    const d = new DataTransfer();
    d.setData("text/plain", t);
    const e = new ClipboardEvent("paste", { clipboardData: d, bubbles: true, cancelable: true });
    input.dispatchEvent(e);
    return e.defaultPrevented;
  }, text);
}

/** The file card in the open chat whose text contains `name`. */
export function fileCard(page: Page, name: string | RegExp) {
  return page.locator(".file").filter({ hasText: name });
}

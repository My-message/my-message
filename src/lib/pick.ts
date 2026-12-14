// File pickers: the native dialog in Tauri, <input type=file> in a browser.
import { inTauri } from "./api";

export async function pickPhoto(): Promise<string | null> {
  if (inTauri) {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const p = await open({
      multiple: false,
      filters: [{ name: "รูปภาพ", extensions: ["png", "jpg", "jpeg", "webp"] }],
    });
    return typeof p === "string" ? p : null;
  }
  return browserPick("image/png,image/jpeg,image/webp").then((f) => (f ? URL.createObjectURL(f) : null));
}

export async function pickFiles(folder = false): Promise<string[]> {
  if (inTauri) {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const p = await open({ multiple: !folder, directory: folder });
    if (!p) return [];
    return Array.isArray(p) ? p : [p];
  }
  return browserPick("").then((f) => (f ? [f.name] : []));
}

export async function pickFolder(): Promise<string | null> {
  const p = await pickFiles(true);
  return p[0] ?? null;
}

export async function pickSavePath(name: string): Promise<string | null> {
  if (inTauri) {
    const { save } = await import("@tauri-apps/plugin-dialog");
    return save({ defaultPath: name });
  }
  return name;
}

function browserPick(accept: string): Promise<File | null> {
  return new Promise((resolve) => {
    const i = document.createElement("input");
    i.type = "file";
    i.accept = accept;
    i.onchange = () => resolve(i.files?.[0] ?? null);
    i.click();
  });
}

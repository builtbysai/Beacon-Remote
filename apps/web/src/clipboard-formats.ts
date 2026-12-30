// This device's clipboard with formatting (M2): plain text always, and the same content as HTML when the browser
// offers it and it fits. The computer's side keeps Windows' "HTML Format" beside the text the same way.
import { focusedClipboard } from "./display-windows.js";

/** Bytes of formatted text sent at most (the computer refuses more); larger formatting is left out. */
export const MAX_HTML_BYTES = 24 * 1024;

/** Text with optional formatting, or (with no text) an image as PNG. */
export type ClipboardContent = { text: string; html?: string; image?: Blob };

const utf8Length = (value: string) => new TextEncoder().encode(value).length;

/** Formatting that is non-empty and within the limit, or undefined. */
export function fittingHtml(html: string | undefined): string | undefined {
  return html && utf8Length(html) <= MAX_HTML_BYTES ? html : undefined;
}

/**
 * Whether this page may read the clipboard without the browser asking. Only then is it read by itself: otherwise the
 * browser's question would cover the screen the moment a computer opens. A browser that cannot say counts as no.
 */
export async function mayReadUnasked(
  permissions: Permissions | undefined = navigator.permissions,
): Promise<boolean> {
  try {
    const status = await permissions?.query({
      name: "clipboard-read" as PermissionName,
    });
    return status?.state === "granted";
  } catch {
    return false;
  }
}

/** Reads this device's clipboard: its text, and its HTML when the browser can read it. Throws if it may not read. */
export async function readLocalClipboard(
  clipboard: Clipboard = focusedClipboard(),
): Promise<ClipboardContent> {
  if (typeof clipboard.read === "function") {
    try {
      const items = await clipboard.read();
      for (const item of items) {
        // An image with no text beside it (a screenshot, a copied picture).
        if (
          !item.types.includes("text/plain") &&
          item.types.includes("image/png")
        )
          return { text: "", image: await item.getType("image/png") };
        if (!item.types.includes("text/plain")) continue;
        const text = await (await item.getType("text/plain")).text();
        const html = item.types.includes("text/html")
          ? fittingHtml(await (await item.getType("text/html")).text())
          : undefined;
        return html ? { text, html } : { text };
      }
    } catch {
      // Fall back to plain text below (some browsers allow readText but not read).
    }
  }
  return { text: await clipboard.readText() };
}

/** Writes text, with its HTML beside it when there is some and the browser can write both. */
export async function writeLocalClipboard(
  content: ClipboardContent,
  clipboard: Clipboard = focusedClipboard(),
): Promise<void> {
  const html = fittingHtml(content.html);
  const Item = (globalThis as { ClipboardItem?: typeof ClipboardItem })
    .ClipboardItem;
  if (content.image) {
    if (!Item || typeof clipboard.write !== "function")
      throw new Error("This browser cannot copy images.");
    await clipboard.write([new Item({ "image/png": content.image })]);
    return;
  }
  if (html && Item && typeof clipboard.write === "function") {
    try {
      await clipboard.write([
        new Item({
          "text/plain": new Blob([content.text], { type: "text/plain" }),
          "text/html": new Blob([html], { type: "text/html" }),
        }),
      ]);
      return;
    } catch {
      // Plain text below.
    }
  }
  await clipboard.writeText(content.text);
}

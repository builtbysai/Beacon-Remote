// This device's clipboard with formatting (M2): plain text always, and the same content as HTML when the browser
// offers it and it fits. The computer's side keeps Windows' "HTML Format" beside the text the same way.

/** Bytes of formatted text sent at most (the computer refuses more); larger formatting is left out. */
export const MAX_HTML_BYTES = 24 * 1024;

export type ClipboardContent = { text: string; html?: string };

const utf8Length = (value: string) => new TextEncoder().encode(value).length;

/** Formatting that is non-empty and within the limit, or undefined. */
export function fittingHtml(html: string | undefined): string | undefined {
  return html && utf8Length(html) <= MAX_HTML_BYTES ? html : undefined;
}

/** Reads this device's clipboard: its text, and its HTML when the browser can read it. Throws if it may not read. */
export async function readLocalClipboard(
  clipboard: Clipboard = navigator.clipboard,
): Promise<ClipboardContent> {
  if (typeof clipboard.read === "function") {
    try {
      const items = await clipboard.read();
      for (const item of items) {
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
  clipboard: Clipboard = navigator.clipboard,
): Promise<void> {
  const html = fittingHtml(content.html);
  const Item = (globalThis as { ClipboardItem?: typeof ClipboardItem })
    .ClipboardItem;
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

import { useState } from "react";
import { Dialog } from "./Dialog.js";
import { deviceShortcut, platformOf, shortcutFile } from "./device-shortcut.js";

/** The device's own desktop shortcut, or null where none can be made (a removed or temporary one, an odd address). */
export function shortcutForDevice(machine: {
  id: string;
  name: string;
  revokedAt?: string | null;
  uninstalledAt?: string | null;
  uninstallPending?: boolean;
  temporary?: boolean;
}) {
  if (
    machine.revokedAt ||
    machine.uninstalledAt ||
    machine.uninstallPending ||
    machine.temporary
  )
    return null;
  return deviceShortcut(window.location.origin, machine.id, machine.name);
}

/**
 * A desktop shortcut to one device (as Beacon View's camera shortcut): drag it out, download it as a file for this
 * computer, or copy its address. It holds the device's address only; opening it asks for access as Connect does.
 */
export function DeviceShortcut({
  machine,
  onClose,
}: {
  machine: { id: string; name: string };
  onClose: () => void;
}) {
  const [said, setSaid] = useState("");
  const shortcut = deviceShortcut(
    window.location.origin,
    machine.id,
    machine.name,
  );
  if (!shortcut) return null;
  const platform = platformOf(navigator.userAgent, navigator.maxTouchPoints);
  const file = shortcutFile(
    platform,
    shortcut,
    `${window.location.origin}/favicon.ico`,
  );
  const phone = platform === "phone";
  const share = phone && typeof navigator.share === "function";
  function download() {
    if (!file) return;
    const address = URL.createObjectURL(
      new Blob([file.body], { type: file.type }),
    );
    const link = document.createElement("a");
    link.href = address;
    link.download = file.name;
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(address), 10_000);
    setSaid(
      platform === "linux"
        ? "Saved. Move it to your desktop; it may ask once to allow it."
        : "Saved. Move it from Downloads to your desktop.",
    );
  }
  async function copy() {
    try {
      await navigator.clipboard.writeText(shortcut!.href);
      setSaid("Link copied.");
    } catch {
      setSaid("Couldn’t copy. Select the link below and copy it.");
    }
  }
  return (
    <Dialog
      title="Desktop shortcut"
      titleId="device-shortcut-title"
      className="device-shortcut"
      onClose={onClose}
    >
      <a
        className="device-shortcut-tile"
        href={shortcut.href}
        draggable
        title={phone ? undefined : "Drag to your desktop"}
        // A drag source, not a way out of this window: opening it here would connect at once.
        onClick={(event) => event.preventDefault()}
      >
        <img src="/beacon-mark-192.png" alt="" width={40} height={40} />
        <span>{shortcut.name}</span>
      </a>
      {!phone && <p className="note">Drag it to your desktop, or:</p>}
      <div className="actions">
        {file && (
          <button type="button" onClick={download}>
            Download shortcut
          </button>
        )}
        {share ? (
          <button
            type="button"
            className={file ? "secondary" : undefined}
            onClick={() =>
              void navigator
                .share({ title: shortcut.name, url: shortcut.href })
                .catch(() => undefined)
            }
          >
            Share link
          </button>
        ) : (
          <button
            type="button"
            className={file ? "secondary" : undefined}
            onClick={() => void copy()}
          >
            Copy link
          </button>
        )}
      </div>
      {said && (
        <p className="note" role="status">
          {said}
        </p>
      )}
      {said.startsWith("Couldn’t") && (
        <input
          className="device-shortcut-address"
          readOnly
          value={shortcut.href}
          aria-label="Shortcut address"
          onFocus={(event) => event.currentTarget.select()}
        />
      )}
      <p className="note">
        It opens {shortcut.name} and asks for access as Connect does. It holds
        no password.
      </p>
    </Dialog>
  );
}

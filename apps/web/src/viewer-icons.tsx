// Small line icons for the viewer's toolbar. Each is 24x24, drawn with the current text colour.
const paths: Record<string, string> = {
  check: "M3 12h4l2.5-6 4 12 2.5-6h5",
  back: "M15 5l-7 7 7 7",
  home: "M4 11l8-7 8 7v8a1 1 0 0 1-1 1h-4v-6h-6v6H5a1 1 0 0 1-1-1z",
  // Two displays side by side, one upright.
  displays:
    "M3 7h10a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1zM8 15v3M5.5 18h5M17.5 5H21a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1h-3.5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1z",
  display:
    "M4 5h16a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM12 16v3.5M8.5 19.5h7",
  recents:
    "M6 6h12a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1z",
  keyboard:
    "M3 7h18a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1zM6 10.5h.01M10 10.5h.01M14 10.5h.01M18 10.5h.01M7.5 14h9",
  copyFrom:
    "M9 4h8a1 1 0 0 1 1 1v3M7 8h9a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V9a1 1 0 0 1 1-1zM9.5 14.5L12 17l2.5-2.5M12 11.5V17",
  sendTo:
    "M9 4h8a1 1 0 0 1 1 1v3M7 8h9a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V9a1 1 0 0 1 1-1zM9.5 14L12 11.5 14.5 14M12 11.5V17",
  lock: "M7 11h10a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1zM8.5 11V8a3.5 3.5 0 0 1 7 0v3",
  mic: "M12 3a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0V6a3 3 0 0 1 3-3zM6 11a6 6 0 0 0 12 0M12 17v4",
  record: "M12 7a5 5 0 1 0 0 10 5 5 0 0 0 0-10z",
  fullscreen:
    "M4 9V5a1 1 0 0 1 1-1h4M15 4h4a1 1 0 0 1 1 1v4M20 15v4a1 1 0 0 1-1 1h-4M9 20H5a1 1 0 0 1-1-1v-4",
  more: "M5 12h.01M12 12h.01M19 12h.01",
  // A mouse with a lock bar: the pointer is held in the picture.
  pointerLock:
    "M12 3a5 5 0 0 1 5 5v8a5 5 0 0 1-10 0V8a5 5 0 0 1 5-5zM12 3v6M7 9.5h10",
  sound:
    "M5 9.5h3L12 6v12l-4-3.5H5zM15.5 9a4 4 0 0 1 0 6M18 6.5a8 8 0 0 1 0 11",
  camera:
    "M4 7h10a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1zM15 11l6-3v8l-6-3",
  terminal:
    "M4 5h16a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM7 9.5l3 2.5-3 2.5M12.5 15H17",
  // A fingertip and what it touches.
  touch:
    "M9 11V6.5a1.8 1.8 0 0 1 3.6 0V11l4.6 1a2 2 0 0 1 1.6 2.2l-.6 4.8a2 2 0 0 1-2 1.8h-4.4a3 3 0 0 1-2.4-1.2L5.5 15a1.6 1.6 0 0 1 2.4-2L9 14zM6.2 8.5a4.8 4.8 0 0 1 9.2 0",
  // A pencil.
  point:
    "M4.5 19.5l1-4.5L16 4.5a1.5 1.5 0 0 1 2.1 0l1.4 1.4a1.5 1.5 0 0 1 0 2.1L9 18.5zM14 6.5l3.5 3.5",
  // Two ends and the way between them.
  tunnel:
    "M4 8a4 4 0 0 1 0 8M20 8a4 4 0 0 0 0 8M8.5 12h7M13 9.5l2.5 2.5-2.5 2.5",
  // Little passes through.
  lessData: "M4 5h16l-6.5 8v5.5l-3 1.5v-7z",
  mute: "M5 9.5h3L12 6v12l-4-3.5H5zM16 9.5l4 5M20 9.5l-4 5",
  file: "M14 3H7a1 1 0 0 0-1 1v16a1 1 0 0 0 1 1h10a1 1 0 0 0 1-1V7zM14 3v4h4M12 17v-5M9.5 14.5L12 12l2.5 2.5",
  privacy:
    "M3 3l18 18M10.6 6.1A10 10 0 0 1 12 6c5 0 8.5 4 9.5 6-.5 1-1.6 2.6-3.2 3.9M6.6 7.6C4.6 8.9 3.2 10.8 2.5 12c1 2 4.5 6 9.5 6 1.5 0 2.9-.4 4.1-1M9.9 9.9a3 3 0 0 0 4.2 4.2",
  print:
    "M7 9V4h10v5M7 17H5a1 1 0 0 1-1-1v-6a1 1 0 0 1 1-1h14a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-2M7 14h10v6H7zM16.5 11.5h.01",
  device:
    "M8 3h8a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H8a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM11 18h2",
  zoom: "M11 5a6 6 0 1 0 0 12 6 6 0 0 0 0-12zM15.5 15.5L20 20M11 8.5v5M8.5 11h5",
  restart: "M19 12a7 7 0 1 1-2.2-5.1M17.5 3.5v4h-4",
  end: "M6 6l12 12M18 6L6 18",
  panel:
    "M4 5h16a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM15 5v14",
};

export function ViewerIcon({ name }: { name: keyof typeof paths | string }) {
  if (name === "more")
    return (
      <svg
        viewBox="0 0 24 24"
        width="20"
        height="20"
        fill="currentColor"
        aria-hidden="true"
        focusable="false"
      >
        <circle cx="5.5" cy="12" r="1.8" />
        <circle cx="12" cy="12" r="1.8" />
        <circle cx="18.5" cy="12" r="1.8" />
      </svg>
    );
  return (
    <svg
      viewBox="0 0 24 24"
      width="20"
      height="20"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.7"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d={paths[name] ?? paths.more} />
    </svg>
  );
}

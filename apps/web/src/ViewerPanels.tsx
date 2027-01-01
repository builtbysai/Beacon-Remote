import type { ReactNode } from "react";
import type { MonitorState } from "./monitor-choice.js";
import { ViewerIcon } from "./viewer-icons.js";

/** A panel beside the viewer's buttons (a sheet above them on a phone). A press outside closes it. */
export function ViewerPanel({
  title,
  onClose,
  children,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
}) {
  return (
    <div
      className="viewer-panel-slot"
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        event.stopPropagation();
        onClose();
      }}
    >
      <div className="viewer-panel-scrim" onPointerDown={onClose} />
      <section className="viewer-panel" role="dialog" aria-label={title}>
        <header>
          <h2>{title}</h2>
          <button
            type="button"
            className="viewer-panel-close"
            aria-label="Close"
            // The keyboard follows into the panel, so Escape closes it and not something on the computer.
            autoFocus
            onClick={onClose}
          >
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <path d="M4 4l8 8M12 4l-8 8" />
            </svg>
          </button>
        </header>
        {children}
      </section>
    </div>
  );
}

/** The computer's displays as they stand on its desk, the shown one filled in. */
function DisplayMap({
  monitors,
  oneWindow,
  onChoose,
}: {
  monitors: MonitorState;
  oneWindow: boolean;
  onChoose: (next: number) => void;
}) {
  const places =
    monitors.screens?.length === monitors.count
      ? monitors.screens
      : // An arrangement the computer did not send: side by side.
        Array.from({ length: monitors.count }, (_, index) => ({
          x: index * 1920,
          y: 0,
          width: 1920,
          height: 1080,
        }));
  const left = Math.min(...places.map((at) => at.x));
  const top = Math.min(...places.map((at) => at.y));
  const width = Math.max(...places.map((at) => at.x + at.width)) - left;
  const height = Math.max(...places.map((at) => at.y + at.height)) - top;
  const share = (part: number, whole: number) => `${(part / whole) * 100}%`;
  return (
    <div
      className="display-map"
      role="radiogroup"
      aria-label="Displays"
      style={{
        aspectRatio: `${width} / ${height}`,
        maxWidth: `${Math.min(300, (190 * width) / height)}px`,
      }}
    >
      {places.map((at, index) => {
        const shown = !oneWindow && (monitors.all || monitors.index === index);
        return (
          <button
            key={index}
            type="button"
            role="radio"
            aria-checked={!oneWindow && !monitors.all && shown}
            aria-label={`Display ${index + 1}${index === 0 ? ", primary" : ""}${shown ? ", shown" : ""}`}
            className={shown ? "shown" : undefined}
            style={{
              left: share(at.x - left, width),
              top: share(at.y - top, height),
              width: share(at.width, width),
              height: share(at.height, height),
            }}
            onClick={() => onChoose(index)}
          >
            <span>
              {index + 1}
              {index === 0 && <small>Main</small>}
            </span>
          </button>
        );
      })}
    </div>
  );
}

/** What the picture shows: one display, all of them, or one window. */
export function DisplayPanel({
  monitors,
  windows,
  shownWindow,
  onMonitor,
  apart,
  onApart,
  onWindow,
  onClose,
}: {
  monitors: MonitorState;
  /** The computer's windows; null while asking, undefined when it cannot show one. */
  windows: { id: number; title: string }[] | null | undefined;
  shownWindow: number | null;
  onMonitor: (next: number | "all") => void;
  /** Displays shown in a browser window of their own (ADR 0122). */
  apart: readonly number[];
  /** Left out where such windows make no sense, as on a phone. */
  onApart?: (display: number) => void;
  onWindow: (next: number | "screen") => void;
  onClose: () => void;
}) {
  const oneWindow = shownWindow !== null;
  return (
    <ViewerPanel title="Display" onClose={onClose}>
      {monitors.count > 1 && (
        <>
          <DisplayMap
            monitors={monitors}
            oneWindow={oneWindow}
            onChoose={onMonitor}
          />
          {monitors.canShowAll && (
            <button
              type="button"
              className="panel-row"
              aria-pressed={monitors.all && !oneWindow}
              onClick={() => onMonitor("all")}
            >
              All displays
            </button>
          )}
          {monitors.canShowAll && monitors.screens && onApart && (
            <>
              <h3>In its own window</h3>
              {monitors.screens.map((_, index) => (
                <button
                  key={index}
                  type="button"
                  className="panel-row"
                  aria-pressed={apart.includes(index)}
                  onClick={() => onApart(index)}
                >
                  Display {index + 1}
                </button>
              ))}
            </>
          )}
        </>
      )}
      {monitors.count < 2 && (
        <button
          type="button"
          className="panel-row"
          aria-pressed={!oneWindow}
          onClick={() => onWindow("screen")}
        >
          Whole screen
        </button>
      )}
      {windows !== undefined && (
        <>
          <h3>One window</h3>
          {windows === null ? (
            <p className="panel-note">Looking for windows…</p>
          ) : windows.length === 0 ? (
            <p className="panel-note">No open windows.</p>
          ) : (
            windows.map((window) => (
              <button
                key={window.id}
                type="button"
                className="panel-row"
                data-private="window list"
                aria-pressed={shownWindow === window.id}
                onClick={() => onWindow(window.id)}
              >
                {window.title}
              </button>
            ))
          )}
        </>
      )}
    </ViewerPanel>
  );
}

/** One thing in the More panel that is on or off, or is done once. */
export function PanelTool({
  icon,
  label,
  note,
  on,
  disabled,
  onClick,
}: {
  icon: Parameters<typeof ViewerIcon>[0]["name"];
  label: string;
  note?: string;
  /** Undefined for an action; otherwise a switch. */
  on?: boolean;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className="panel-tool"
      {...(on === undefined ? {} : { role: "switch", "aria-checked": on })}
      disabled={disabled}
      onClick={onClick}
    >
      <ViewerIcon name={icon} />
      <span>
        {label}
        {note && <small>{note}</small>}
      </span>
      {on !== undefined && <i className="panel-switch" aria-hidden="true" />}
    </button>
  );
}

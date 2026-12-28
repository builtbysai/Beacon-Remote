import { useEffect, useRef, useState } from "react";
import { googleDrive } from "./google-drive.js";

/** Whether files can go to the person's Google Drive, and connecting it the first time it is used. */
export function useGoogleDrive() {
  const [available, setAvailable] = useState(false);
  const [connecting, setConnecting] = useState(false);
  const connected = useRef(false);
  const stop = useRef<AbortController | null>(null);
  useEffect(() => {
    let shown = true;
    googleDrive
      .state()
      .then((state) => {
        if (!shown) return;
        connected.current = state.connected;
        setAvailable(state.available);
      })
      .catch(() => undefined);
    return () => {
      shown = false;
      stop.current?.abort();
    };
  }, []);
  return {
    available,
    connecting,
    cancel: () => stop.current?.abort(),
    /** Straight from a click: a window that opens later is blocked. */
    async ready() {
      if (connected.current) {
        // It may have been disconnected elsewhere; then the next click asks.
        connected.current = (await googleDrive.state()).connected;
        if (!connected.current)
          throw new Error("Google Drive was disconnected. Choose it again.");
        return;
      }
      stop.current?.abort();
      const waiting = new AbortController();
      stop.current = waiting;
      setConnecting(true);
      try {
        await googleDrive.connect(waiting.signal);
        connected.current = true;
      } finally {
        if (stop.current === waiting) setConnecting(false);
      }
    },
  };
}
export type DriveLink = ReturnType<typeof useGoogleDrive>;

/** Shown while Google's own window is open: in a panel, or as one of the viewer's messages. */
export function DriveWaiting({
  drive,
  message = false,
}: {
  drive: DriveLink;
  message?: boolean;
}) {
  if (!drive.connecting) return null;
  const Line = message ? "span" : "p";
  return (
    <Line role="status">
      Finish in the Google window.{" "}
      <button
        type="button"
        className={message ? "viewer-control" : "secondary"}
        onClick={drive.cancel}
      >
        Cancel
      </button>
    </Line>
  );
}

/** Settings: only there once a Drive is connected. */
export function DriveSettings() {
  const [connected, setConnected] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    googleDrive
      .state()
      .then((state) => setConnected(state.connected))
      .catch(() => undefined);
  }, []);
  if (!connected) return null;
  return (
    <div className="settings-drive">
      <h2>Google Drive</h2>
      <p>Connected, only for files you save there.</p>
      <button
        type="button"
        className="secondary"
        onClick={() => {
          setError("");
          googleDrive
            .disconnect()
            .then(() => setConnected(false))
            .catch((failure: Error) => setError(failure.message));
        }}
      >
        Disconnect
      </button>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </div>
  );
}

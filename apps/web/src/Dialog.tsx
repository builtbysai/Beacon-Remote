import { useEffect, useRef, type ReactNode } from "react";
import { addLayer, dropLayer, layerLeft } from "./back-layers.js";

/**
 * One short task over the page: a window in the middle, a sheet from the bottom on a phone. The browser's own dialog
 * keeps focus inside and the page behind it out of reach; Escape, the phone's Back, a press beside it and the X close it.
 */
export function Dialog({
  title,
  titleId,
  onClose,
  className = "",
  children,
  ...rest
}: {
  title: string;
  titleId: string;
  onClose: () => void;
  className?: string;
  children: ReactNode;
  "aria-busy"?: boolean;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const done = useRef(onClose);
  done.current = onClose;
  const closing = useRef(false);
  const close = () => {
    const element = dialog.current;
    if (!element || closing.current) return;
    closing.current = true;
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) {
      done.current();
      return;
    }
    element.dataset.leaving = "";
    // Whatever becomes of the animation, it closes.
    setTimeout(() => done.current(), 170);
  };
  const leave = useRef(close);
  leave.current = close;
  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    element.showModal();
    heading.current?.focus();
    let layer = addLayer(window.history, "dialog");
    const back = () => {
      if (!layer || !layerLeft(window.history, layer)) return;
      layer = 0;
      leave.current();
    };
    window.addEventListener("popstate", back);
    return () => {
      window.removeEventListener("popstate", back);
      element.close();
      if (layer) dropLayer(window.history, layer);
    };
  }, []);
  return (
    <dialog
      {...rest}
      ref={dialog}
      className={`dialog ${className}`}
      aria-labelledby={titleId}
      onCancel={(event) => {
        event.preventDefault();
        close();
      }}
      onPointerDown={(event) => {
        // The dialog itself is only hit beside its content.
        if (event.target === event.currentTarget) close();
      }}
    >
      <div className="dialog-body">
        <div className="dialog-top">
          <h2 id={titleId} ref={heading} tabIndex={-1}>
            {title}
          </h2>
          <button
            type="button"
            className="dialog-close"
            aria-label="Close"
            onClick={close}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M6 6l12 12M18 6 6 18" />
            </svg>
          </button>
        </div>
        {children}
      </div>
    </dialog>
  );
}

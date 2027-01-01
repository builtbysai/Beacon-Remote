import { useEffect, useRef, useState, type RefObject } from "react";

const PHONE = "(max-width: 700px), (max-height: 500px) and (pointer: coarse)";
// Long enough to see where the controls are, then the picture has the screen.
const SHOWN_FOR = 2500;
const SAID_FOR = 5000;

export type ViewerState = "connecting" | "viewing" | "ended";

/** On a phone the bars lie over the picture and slide away once it is there. Everywhere else they stay. */
export function useViewerBars(
  picture: boolean,
  // Something that needs the bars in reach: an open panel, a question, the end.
  keep: boolean,
) {
  const [phone, setPhone] = useState(
    () => typeof matchMedia === "function" && matchMedia(PHONE).matches,
  );
  const [away, setAway] = useState(false);
  useEffect(() => {
    if (typeof matchMedia !== "function") return;
    const query = matchMedia(PHONE);
    const change = () => setPhone(query.matches);
    change();
    query.addEventListener("change", change);
    return () => query.removeEventListener("change", change);
  }, []);
  useEffect(() => {
    if (!phone || !picture || keep) {
      setAway(false);
      return;
    }
    const timer = setTimeout(() => setAway(true), SHOWN_FOR);
    return () => clearTimeout(timer);
  }, [phone, picture, keep]);
  return { phone, away: phone && away, toggle: () => setAway((now) => !now) };
}

/**
 * What the viewer has to say while the picture is there: shown for a moment, then gone. What was said before the picture
 * came ("Connecting…") is not repeated over it.
 */
export function useBrief(message: string, live: boolean) {
  const [said, setSaid] = useState("");
  const before = useRef(message);
  useEffect(() => {
    if (!live) {
      before.current = message;
      setSaid("");
      return;
    }
    if (message === before.current) return;
    before.current = message;
    setSaid(message);
    const timer = setTimeout(() => setSaid(""), SAID_FOR);
    return () => clearTimeout(timer);
  }, [message, live]);
  return said;
}

/** The one thing that stays when the bars are away. */
export function BarsHandle({
  away,
  onToggle,
}: {
  away: boolean;
  onToggle: () => void;
}) {
  return (
    <button
      type="button"
      className="viewer-handle"
      aria-label={away ? "Show the controls" : "Hide the controls"}
      aria-expanded={!away}
      onClick={onToggle}
    >
      <span aria-hidden="true" />
    </button>
  );
}

/** While zoomed the picture is as high as the screen and wider than it; it moves along with the pointer. */
export function usePictureZoom(
  stage: RefObject<HTMLDivElement | null>,
  video: RefObject<HTMLVideoElement | null>,
) {
  const [zoomed, setZoomed] = useState(false);
  const [canZoom, setCanZoom] = useState(false);
  const pointer = useRef({ x: 0.5, y: 0.5 });
  useEffect(() => {
    const picture = video.current;
    const area = stage.current;
    if (!picture || !area) return;
    const measure = () => {
      const { videoWidth, videoHeight } = picture;
      const { clientWidth, clientHeight } = area;
      setCanZoom(
        videoWidth > 0 &&
          videoWidth / videoHeight > (clientWidth / clientHeight) * 1.25,
      );
      if (!videoHeight) return;
      const ratio = videoWidth / videoHeight;
      picture.style.setProperty("--picture-ratio", String(ratio));
      picture.style.setProperty(
        "--zoomed-width",
        `${Math.round(clientHeight * ratio)}px`,
      );
    };
    const sizes = new ResizeObserver(measure);
    sizes.observe(area);
    picture.addEventListener("resize", measure);
    picture.addEventListener("loadedmetadata", measure);
    measure();
    return () => {
      sizes.disconnect();
      picture.removeEventListener("resize", measure);
      picture.removeEventListener("loadedmetadata", measure);
    };
  }, [stage, video]);
  const on = zoomed && canZoom;
  useEffect(() => {
    const picture = video.current;
    const area = stage.current;
    if (!picture || !area) return;
    const follow = () => {
      if (!on) return;
      // The view moves only when the pointer nears its side, so a second tap lands where the first did.
      const at = pointer.current.x * picture.offsetWidth;
      const margin = area.clientWidth * 0.2;
      if (at < area.scrollLeft + margin) area.scrollLeft = at - margin;
      else if (at > area.scrollLeft + area.clientWidth - margin)
        area.scrollLeft = at - area.clientWidth + margin;
    };
    const moved = (event: Event) => {
      pointer.current = (event as CustomEvent<{ x: number; y: number }>).detail;
      follow();
    };
    picture.addEventListener("beacon-pointer", moved);
    follow();
    return () => picture.removeEventListener("beacon-pointer", moved);
  }, [stage, video, on]);
  return { zoomed: on, canZoom, toggle: () => setZoomed((now) => !now) };
}

/** What the bar of a minimized connection says. Before its first picture it is connecting, not reconnecting. */
export function pillStatus(state: ViewerState, shownOnce: boolean): string {
  if (state === "ended") return "Disconnected";
  if (state === "viewing") return "Connected";
  return shownOnce ? "Reconnecting…" : "Connecting…";
}

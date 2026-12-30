import { useEffect, useRef, useState, type RefObject } from "react";

type Shape = {
  width: number;
  height: number;
  hotX: number;
  hotY: number;
  png: string;
  /** How wide the computer's own screen is, in its pixels. */
  desktopWidth?: number;
};
// A pointer image is a square with the arrow in its corner, about 60% of its height.
const SMALLEST = 22;
const LARGEST = 40;

/**
 * How large the computer's pointer is drawn: like everything else in the picture, but never too small to find and never
 * larger than a pointer on this device, unless the computer's own is that large (a setting for people who need it).
 */
export function pointerScale(
  shape: { width: number; height: number },
  picture: number,
): number {
  const size = Math.max(shape.width, shape.height, 1);
  const wanted = size * (picture > 0 ? picture : 1);
  const largest = Math.max(LARGEST, Math.min(size, wanted));
  return Math.min(largest, Math.max(SMALLEST, wanted)) / size;
}

/** Where a point of the computer's screen (0 to 1) is inside the stage. The picture keeps its shape, with bars. */
export function pointInStage(
  at: { x: number; y: number },
  box: { left: number; top: number; width: number; height: number },
  picture: { width: number; height: number },
) {
  if (!picture.width || !picture.height || !box.width) return null;
  const fit = Math.min(box.width / picture.width, box.height / picture.height);
  const width = picture.width * fit;
  const height = picture.height * fit;
  return {
    left: box.left + (box.width - width) / 2 + at.x * width,
    top: box.top + (box.height - height) / 2 + at.y * height,
    width,
  };
}

/**
 * The computer's pointer, for fingers. A touch screen has no cursor and the computer leaves its own out of the picture,
 * so it is drawn here: always visible, exactly where the next tap or slide acts. A mouse has its own and hides this one.
 */
export function TouchPointer({
  video,
}: {
  video: RefObject<HTMLVideoElement | null>;
}) {
  const mark = useRef<HTMLDivElement>(null);
  const [shape, setShape] = useState<Shape | null>(null);
  const [shown, setShown] = useState(false);
  // In the middle until the first touch: that is where a trackpad slide starts from.
  const at = useRef({ x: 0.5, y: 0.5 });
  const [width, setWidth] = useState(0);
  useEffect(() => {
    const picture = video.current;
    if (!picture) return;
    const place = () => {
      const element = mark.current;
      if (!element) return;
      const point = pointInStage(
        at.current,
        {
          left: picture.offsetLeft,
          top: picture.offsetTop,
          width: picture.offsetWidth,
          height: picture.offsetHeight,
        },
        { width: picture.videoWidth, height: picture.videoHeight },
      );
      if (!point) return;
      element.style.transform = `translate(${point.left}px, ${point.top}px)`;
      setWidth(point.width);
    };
    const moved = (event: Event) => {
      at.current = (event as CustomEvent<{ x: number; y: number }>).detail;
      place();
    };
    const changed = (event: Event) =>
      // Windows hides its pointer while it is touched; the arrow stands in.
      setShape((event as CustomEvent<Shape | null>).detail);
    const pressed = () => {
      const ring = mark.current?.firstElementChild;
      ring?.getAnimations?.().forEach((animation) => animation.cancel());
      ring?.animate?.(
        [
          { opacity: 0.7, transform: "translate(-50%, -50%) scale(0.3)" },
          { opacity: 0, transform: "translate(-50%, -50%) scale(1)" },
        ],
        { duration: 320, easing: "ease-out" },
      );
    };
    const used = (event: PointerEvent) =>
      setShown(event.pointerType === "touch");
    setShown(window.matchMedia("(pointer: coarse)").matches);
    const sizes = new ResizeObserver(place);
    sizes.observe(picture);
    if (picture.parentElement) sizes.observe(picture.parentElement);
    place();
    picture.addEventListener("beacon-pointer", moved);
    picture.addEventListener("beacon-pointer-shape", changed);
    picture.addEventListener("beacon-pointer-press", pressed);
    picture.addEventListener("resize", place);
    picture.addEventListener("pointerdown", used);
    picture.addEventListener("pointermove", used);
    return () => {
      sizes.disconnect();
      picture.removeEventListener("beacon-pointer", moved);
      picture.removeEventListener("beacon-pointer-shape", changed);
      picture.removeEventListener("beacon-pointer-press", pressed);
      picture.removeEventListener("resize", place);
      picture.removeEventListener("pointerdown", used);
      picture.removeEventListener("pointermove", used);
    };
  }, [video]);
  // The picture may be made smaller than the computer's screen (ADR 0125); the pointer is measured on that screen.
  const size = shape
    ? pointerScale(shape, shape.desktopWidth ? width / shape.desktopWidth : 1)
    : 1;
  return (
    <div
      ref={mark}
      className="touch-pointer"
      aria-hidden="true"
      hidden={!shown}
    >
      <span />
      {shape ? (
        <img
          alt=""
          src={`data:image/png;base64,${shape.png}`}
          style={{
            width: shape.width * size,
            height: shape.height * size,
            left: -shape.hotX * size,
            top: -shape.hotY * size,
          }}
        />
      ) : (
        <svg width="12" height="17" viewBox="0 0 20 28">
          <path
            d="M1 1v21l5.2-4.8 3.6 8.6 4-1.7-3.6-8.4H18z"
            fill="#fff"
            stroke="#111"
            strokeWidth="1.6"
            strokeLinejoin="round"
          />
        </svg>
      )}
    </div>
  );
}

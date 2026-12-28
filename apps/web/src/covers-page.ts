import { useEffect, type RefObject } from "react";

/** An open viewer covers the page: nothing behind it scrolls or can be reached. Minimized, the page is there again. */
export function useCoversPage(
  shell: RefObject<HTMLElement | null>,
  covering: boolean,
  first?: RefObject<HTMLElement | null>,
) {
  useEffect(() => {
    if (!covering) return;
    const previous = document.activeElement;
    const background: { element: HTMLElement; inert: boolean }[] = [];
    for (
      let branch: HTMLElement | null = shell.current;
      branch?.parentElement;
      branch = branch.parentElement
    ) {
      for (const sibling of Array.from(branch.parentElement.children)) {
        if (sibling instanceof HTMLElement && sibling !== branch) {
          background.push({ element: sibling, inert: sibling.inert });
          sibling.inert = true;
        }
      }
      if (branch.parentElement === document.body) break;
    }
    first?.current?.focus({ preventScroll: true });
    return () => {
      for (const { element, inert } of background) element.inert = inert;
      if (previous instanceof HTMLElement && previous.isConnected)
        previous.focus();
    };
  }, [covering, first, shell]);
}

/** What this page uses of noVNC 1.7 (docs/API.md there). */
declare module "@novnc/novnc" {
  export default class RFB extends EventTarget {
    constructor(
      target: HTMLElement,
      channel: object,
      options?: { shared?: boolean },
    );
    scaleViewport: boolean;
    background: string;
    focus(options?: FocusOptions): void;
    disconnect(): void;
    approveServer(): void;
    sendCredentials(credentials: Record<string, string>): void;
    sendCtrlAltDel(): void;
    sendKey(keysym: number, code: string | null, down?: boolean): void;
  }
}

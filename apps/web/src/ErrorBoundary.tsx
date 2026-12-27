import { Component, type ReactNode } from "react";
import { reportError } from "./error-reports.js";

/** A failure while drawing the page would otherwise leave it blank. */
export class ErrorBoundary extends Component<
  { children: ReactNode },
  { failed: boolean }
> {
  override state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  override componentDidCatch(error: unknown) {
    reportError(error, "crash");
  }
  override render() {
    if (!this.state.failed) return this.props.children;
    return (
      <main className="page-failed" role="alert">
        <h1>This page stopped working</h1>
        <p>
          The problem was reported. Your computers are not affected, and any
          connection from this page has ended.
        </p>
        <button onClick={() => window.location.reload()}>Reload</button>
      </main>
    );
  }
}

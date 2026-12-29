import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { wakeSignIn } from "../src/signin-wake.js";

const realFetch = globalThis.fetch;
afterEach(() => {
  globalThis.fetch = realFetch;
});

// Answers the authority reads in turn (the last one repeats); wake asks are counted.
function computer(...states: Record<string, unknown>[]) {
  const seen = { reads: 0, wakes: 0 };
  globalThis.fetch = (async (url: string) => {
    if (String(url).endsWith("/signin-wake")) {
      seen.wakes += 1;
      return new Response("{}", { status: 200 });
    }
    const state = states[Math.min(seen.reads, states.length - 1)];
    seen.reads += 1;
    return new Response(JSON.stringify(state), { status: 200 });
  }) as typeof fetch;
  return seen;
}

const signedIn = {
  enabled: true,
  state: "signed-in",
  endpointReady: false,
  connectable: false,
  wakeable: false,
  continuity: true,
};
const signIn = {
  enabled: true,
  state: "sign-in",
  endpointReady: true,
  connectable: true,
  wakeable: false,
  continuity: true,
};

test("a signed-in computer with nothing to open is believed at once without a settle time", async () => {
  const seen = computer(signedIn);
  const started = Date.now();
  assert.equal(await wakeSignIn("m", new AbortController().signal), false);
  assert.ok(Date.now() - started < 400);
  assert.equal(seen.reads, 1);
});

test("after Switch user, the stale signed-in report gives way to the sign-in screen", async () => {
  // The old desktop is still reported twice, then the sign-in screen that replaced it.
  computer(signedIn, signedIn, signIn);
  assert.equal(
    await wakeSignIn("m", new AbortController().signal, 10_000, 5000),
    true,
  );
});

test("another account on the console ends the wait at once, settle time or not", async () => {
  computer({ ...signedIn, state: "other-user" });
  const started = Date.now();
  assert.equal(
    await wakeSignIn("m", new AbortController().signal, 10_000, 5000),
    false,
  );
  assert.ok(Date.now() - started < 400);
});

test("a person the owner allowed does not wait while the owner is connected", async () => {
  computer({ ...signedIn, connectable: false, ownerFirst: true });
  const started = Date.now();
  assert.equal(
    await wakeSignIn("m", new AbortController().signal, 10_000, 5000),
    false,
  );
  assert.ok(Date.now() - started < 400);
});

test("a computer that is still starting is waited for, whatever it last reported", async () => {
  // Stale from before the restart, then nothing yet, then the sign-in screen.
  computer(signedIn, { ...signedIn, state: "unavailable" }, signIn);
  assert.equal(
    await wakeSignIn("m", new AbortController().signal, 10_000, 10_000),
    true,
  );
});

test("a computer that was revoked or removed ends the wait at once; a passing server fault does not", async () => {
  const answers = (...statuses: number[]) => {
    const seen = { reads: 0 };
    globalThis.fetch = (async () => {
      const status = statuses[Math.min(seen.reads, statuses.length - 1)]!;
      seen.reads += 1;
      return new Response(JSON.stringify(signIn), { status });
    }) as typeof fetch;
    return seen;
  };
  for (const status of [404, 401]) {
    const seen = answers(status);
    assert.equal(
      await wakeSignIn("m", new AbortController().signal, 10_000, 8000),
      false,
    );
    assert.equal(seen.reads, 1);
  }
  const seen = answers(503, 200);
  assert.equal(await wakeSignIn("m", new AbortController().signal), true);
  assert.equal(seen.reads, 2);
});

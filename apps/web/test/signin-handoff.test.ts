import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { test } from "node:test";
import {
  desktopAfterSignIn,
  handoffDesktop,
  signedIn,
  type HandoffIO,
} from "../src/signin-handoff.js";
import { ApiError } from "../src/api.js";
function fixture() {
  const machine = randomUUID(),
    scope = {
      leaseId: randomUUID(),
      instanceId: randomUUID(),
      consoleSessionId: 3,
    };
  const ready = {
    state: "ready",
    ...scope,
    machineId: machine,
    hostContext: { instanceId: randomUUID(), consoleSessionId: 3 },
  };
  const grant = {
    id: randomUUID(),
    source: "desktop",
    capability: "desktop:control",
    approval: "policy",
    expiresAtMillis: 0,
    iceServers: [],
    iceTransportPolicy: "all",
  };
  const host = {
    id: machine,
    online: true,
    accessMode: "trusted",
    allowControl: true,
  };
  let now = 0;
  const requests: { path: string; body: unknown }[] = [];
  const io: HandoffIO = {
    now: () => now,
    wait: async () => {
      now += 500;
    },
    request: async (path, body) => {
      requests.push({ path, body });
      return path.endsWith("/handoff")
        ? ready
        : path.endsWith("/sessions")
          ? grant
          : path === "machines"
            ? { machines: [host] }
            : { ok: true };
    },
  };
  return {
    machine,
    scope,
    ready,
    grant,
    host,
    requests,
    io,
    advance: (value: number) => {
      now = value;
    },
  };
}
test("handoff asks for a fresh policy grant pinned to the verified host and sign-in intent", async () => {
  const f = fixture();
  let pending = true;
  const request = f.io.request;
  f.io.request = async (path, body, signal) => {
    if (path.endsWith("/handoff") && pending) {
      pending = false;
      return { state: "pending" };
    }
    return request(path, body, signal);
  };
  const grant = await handoffDesktop(
    f.machine,
    f.scope,
    new AbortController().signal,
    () => {},
    f.io,
  );
  assert.equal(grant.id, f.grant.id);
  assert.deepEqual(f.requests.at(-1)?.body, {
    source: "desktop",
    capability: "desktop:control",
    requirePolicy: true,
    hostContext: f.ready.hostContext,
    signinLeaseId: f.scope.leaseId,
  });
  assert.ok(!f.requests.some((entry) => entry.path.endsWith("/stop")));
});
test("wrong context, local-approval substitution and timeout cannot become a desktop connection", async () => {
  for (const mode of ["console", "worker", "approval", "timeout"]) {
    const f = fixture();
    const request = f.io.request;
    f.io.request = async (path, body, signal) => {
      if (path.endsWith("/handoff")) {
        if (mode === "console") return { ...f.ready, consoleSessionId: 4 };
        if (mode === "worker") return { ...f.ready, instanceId: randomUUID() };
        if (mode === "timeout") {
          f.advance(30000);
          return { state: "pending" };
        }
      }
      if (mode === "approval" && path.endsWith("/sessions")) {
        f.requests.push({ path, body });
        return { ...f.grant, approval: "local" };
      }
      return request(path, body, signal);
    };
    await assert.rejects(
      handoffDesktop(
        f.machine,
        f.scope,
        new AbortController().signal,
        () => {},
        f.io,
      ),
    );
    assert.ok(
      f.requests.some(
        (entry) => entry.path === `signin/leases/${f.scope.leaseId}/stop`,
      ),
      mode,
    );
    if (mode === "approval")
      assert.ok(
        f.requests.some(
          (entry) => entry.path === `sessions/${f.grant.id}/stop`,
        ),
      );
    else
      assert.ok(!f.requests.some((entry) => entry.path.endsWith("/sessions")));
  }
});
test("Stop while ordinary admission is delayed disposes the late grant with independent cleanup signals", async () => {
  const f = fixture(),
    abort = new AbortController();
  let resolve: (value: unknown) => void = () => {};
  let entered = () => {};
  const waiting = new Promise<void>((done) => {
    entered = done;
  });
  const pending = new Promise<unknown>((done) => {
    resolve = done;
  });
  const request = f.io.request;
  f.io.request = async (path, body, signal) => {
    if (path.endsWith("/sessions")) {
      entered();
      return pending;
    }
    assert.equal(signal.aborted, false);
    return request(path, body, signal);
  };
  const transfer = handoffDesktop(
    f.machine,
    f.scope,
    abort.signal,
    () => {},
    f.io,
  );
  await waiting;
  abort.abort();
  resolve(f.grant);
  await assert.rejects(transfer);
  assert.ok(
    f.requests.some(
      (entry) => entry.path === `signin/leases/${f.scope.leaseId}/stop`,
    ),
  );
  assert.ok(
    f.requests.some((entry) => entry.path === `sessions/${f.grant.id}/stop`),
  );
});

test("after a refused handoff the desktop opens the ordinary way once its host is online", async () => {
  const { machine, host, grant: expected } = fixture();
  let now = 0;
  const admission: number[] = [];
  const io: HandoffIO = {
    now: () => now,
    wait: async (_, milliseconds = 500) => {
      now += milliseconds;
    },
    request: async (path, body) => {
      if (path === "machines")
        return { machines: [{ ...host, online: now >= 82_000 }] };
      assert.match(path, /\/sessions$/);
      assert.deepEqual(body, {
        source: "desktop",
        capability: "desktop:control",
        requirePolicy: true,
      });
      admission.push(now);
      if (admission.length === 1) throw new ApiError(429);
      return expected;
    },
  };
  const grant = await desktopAfterSignIn(
    machine,
    new AbortController().signal,
    io,
  );
  assert.deepEqual(grant, expected);
  assert.deepEqual(admission, [82_500, 99_000]);
});

test("the desktop fallback stops a returned grant if approval changed or the viewer cancelled", async () => {
  for (const cancelled of [true, false]) {
    const f = fixture();
    const controller = new AbortController();
    const request = f.io.request;
    f.io.request = async (path, body, signal) => {
      if (path.endsWith("/sessions")) {
        if (cancelled) controller.abort();
        return { ...f.grant, approval: cancelled ? "policy" : "local" };
      }
      assert.equal(signal.aborted, false);
      return request(path, body, signal);
    };
    await assert.rejects(
      desktopAfterSignIn(f.machine, controller.signal, f.io),
    );
    assert.deepEqual(
      f.requests
        .filter(({ path }) => path !== "machines")
        .map(({ path }) => path),
      [`sessions/${f.grant.id}/stop`],
    );
  }
});

test("the desktop fallback stops at once when access is refused and gives up after its window", async () => {
  let now = 0;
  const io = (status: number): HandoffIO => ({
    now: () => now,
    wait: async () => {
      now += 500;
    },
    request: async () => {
      throw new ApiError(status);
    },
  });
  await assert.rejects(
    desktopAfterSignIn(randomUUID(), new AbortController().signal, io(403)),
  );
  now = 0;
  await assert.rejects(
    desktopAfterSignIn(
      randomUUID(),
      new AbortController().signal,
      io(409),
      3000,
    ),
  );
  assert.ok(now >= 3000);
});

test("permission lowered while Windows starts prevents desktop admission", async () => {
  const f = fixture();
  let polls = 0;
  f.io.request = async (path) => {
    assert.equal(path, "machines");
    return {
      machines: [
        {
          ...f.host,
          online: false,
          allowControl: ++polls === 1,
        },
      ],
    };
  };
  await assert.rejects(
    desktopAfterSignIn(f.machine, new AbortController().signal, f.io),
    (error) => error instanceof ApiError && error.status === 403,
  );
  assert.equal(polls, 2);
});

test("signed in only when the computer says so", async () => {
  const answer = (body: unknown): HandoffIO => ({
    now: () => 0,
    wait: async () => {},
    request: async () => body,
  });
  const base = { enabled: true, endpointReady: true, connectable: false };
  assert.equal(
    await signedIn("m", answer({ ...base, state: "signed-in" })),
    true,
  );
  assert.equal(
    await signedIn("m", answer({ ...base, state: "sign-in" })),
    false,
  );
  assert.equal(await signedIn("m", answer(null)), false);
});

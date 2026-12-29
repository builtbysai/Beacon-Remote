import assert from "node:assert/strict";
import test from "node:test";
import type { Config } from "../src/config.js";
import { stunServers } from "../src/relay.js";

test("a server names its own relay for STUN, never someone else's", () => {
  const of = (config: Partial<Config>) => stunServers(config as Config);
  assert.deepEqual(of({}), []);
  assert.deepEqual(
    of({ TURN_URLS: ["turn:own.example.test:3478?transport=udp"] }),
    [{ urls: ["stun:own.example.test:3478"] }],
  );
  assert.deepEqual(
    of({
      STUN_URL: "stun:stun.example.test:3478",
      TURN_URLS: ["turn:own.example.test:3478?transport=udp"],
    }),
    [{ urls: ["stun:stun.example.test:3478"] }],
  );
});

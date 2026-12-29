import assert from "node:assert/strict";
import test from "node:test";
import { addAddress, addCode, setupName } from "../src/AddDevice.js";
import { pairingLink } from "../src/PairComputer.js";

test("the phone pairing link carries the code and workspace address, encoded", () => {
  const link = new URL(pairingLink("https://remote.example.com", "a-b_C+/9"));
  assert.equal(link.protocol, "beaconremote:");
  assert.equal(link.host, "pair");
  assert.equal(link.searchParams.get("code"), "a-b_C+/9");
  assert.equal(link.searchParams.get("server"), "https://remote.example.com");
});

test("the address for a new device keeps its code in the fragment and reads it back", () => {
  const address = new URL(
    `https://${addAddress("remote.example.com", "AB3K-9PQ2")}`,
  );
  assert.equal(address.pathname + address.search, "/add");
  assert.equal(addCode(address.pathname, address.hash), "AB3K-9PQ2");
  assert.equal(addCode("/add/", "#ab3k9pq2"), "AB3K-9PQ2");
  for (const [path, hash] of [
    ["/", "#AB3K-9PQ2"],
    ["/add", ""],
    ["/add", "#login=abcdefgh"],
  ] as const)
    assert.equal(addCode(path, hash), null);
});

test("the installer's name carries the code as the installer reads it", () => {
  // install.rs, code_from_name: exactly this shape.
  assert.match(
    setupName(addCode("/add", "#ab3k9pq2")!),
    /^BeaconRemoteSetup-[A-Z0-9]{4}-[A-Z0-9]{4}\.exe$/,
  );
});

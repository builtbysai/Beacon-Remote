import assert from "node:assert/strict";
import { test } from "node:test";
import { PortTunnels } from "../src/port-tunnels.js";
import { keysym } from "../src/vnc-keys.js";

const settled = () => new Promise((done) => setImmediate(done));
function lane() {
  const sent: Uint8Array[] = [];
  const channel = {
    readyState: "open",
    send: (bytes: Uint8Array) => void sent.push(bytes.slice()),
  } as unknown as RTCDataChannel;
  const tunnels = new PortTunnels(() => {});
  tunnels.attach(channel);
  const say = (kind: number, ...payload: number[]) =>
    channel.onmessage?.({
      data: Uint8Array.of(255, 0, 0, 1, kind, ...payload).buffer,
    } as MessageEvent);
  return { sent, channel, tunnels, say };
}

test("a connection that ends in the page opens, passes bytes and keeps to the window", async () => {
  const { sent, tunnels, say } = lane();
  const page = tunnels.page("nas", 5900);
  // The number of the page's own connections, OPEN, the port and the name.
  assert.deepEqual(
    [...sent[0]!],
    [255, 0, 0, 1, 1, 0x17, 0x0c, ...Buffer.from("nas")],
  );
  let opened = 0;
  const got: number[] = [];
  page.onopen = () => opened++;
  page.onmessage = ({ data }) => got.push(...new Uint8Array(data));
  page.send(Uint8Array.of(1));
  assert.equal(sent.length, 1, "nothing goes out before it is open");
  say(6);
  say(6);
  assert.equal(opened, 1);
  say(2, 7, 8, 9);
  assert.deepEqual(got, [7, 8, 9]);
  // The computer learns that three more bytes may come.
  assert.deepEqual([...sent.at(-1)!], [255, 0, 0, 1, 3, 0, 0, 0, 3]);

  sent.length = 0;
  const large = new Uint8Array(300 * 1024).map((_, at) => at % 251);
  page.send(large);
  const bytes = () => sent.reduce((sum, part) => sum + part.length - 5, 0);
  assert.equal(bytes(), 256 * 1024);
  assert.equal(page.bufferedAmount, 44 * 1024);
  say(3, 0, 1, 0, 0);
  assert.equal(bytes(), large.length);
  assert.deepEqual(
    Buffer.concat(sent.map((part) => part.subarray(5))),
    Buffer.from(large),
  );
  assert.ok(sent.every((part) => part.length <= 16 * 1024 + 5));
});

test("it says why it ended, once", async () => {
  for (const [end, why] of [
    [({ say }) => say(5, 1), "refused"],
    [({ say }) => say(5, 2), "locked"],
    [({ tunnels }) => tunnels.attach(null), "lost"],
    [({ say }) => say(5, 0), ""],
  ] as [(on: ReturnType<typeof lane>) => void, string][]) {
    const on = lane();
    const page = on.tunnels.page("nas", 5900);
    const ends: string[] = [];
    page.onclose = ({ reason }) => ends.push(reason);
    end(on);
    page.close();
    await settled();
    assert.deepEqual(ends, [why]);
    assert.equal(page.ended, why);
  }
  // No lane at all: told after the caller could listen.
  const page = new PortTunnels(() => {}).page("nas", 5900);
  const ends: string[] = [];
  page.onclose = ({ reason }) => ends.push(reason);
  await settled();
  assert.deepEqual(ends, ["lost"]);
});

test("what a phone types becomes the right key", () => {
  assert.equal(keysym("a"), 0x61);
  assert.equal(keysym("é"), 0xe9);
  assert.equal(keysym("€"), 0x010020ac);
  assert.equal(keysym("\n"), 0xff0d);
  assert.equal(keysym("😀"), 0x0101f600);
});

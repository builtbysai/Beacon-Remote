import assert from "node:assert/strict";
import test from "node:test";
import { TerminalClient, type TerminalState } from "../src/terminal-client.js";

function fake(readyState = "open") {
  const sent: (string | Uint8Array)[] = [];
  const channel = {
    readyState,
    binaryType: "",
    onopen: null as null | (() => void),
    onclose: null as null | (() => void),
    onmessage: null as null | ((event: { data: unknown }) => void),
    send: (data: string | Uint8Array) => void sent.push(data),
    close: () => {},
  };
  return {
    channel,
    sent,
    client: new TerminalClient(channel as unknown as RTCDataChannel),
  };
}

test("the shell starts once the channel opens, at the size the page has then", () => {
  const { channel, sent, client } = fake("connecting");
  client.start(80, 24);
  client.resize(120, 40);
  client.type("too early");
  assert.deepEqual(sent, []);
  channel.readyState = "open";
  channel.onopen?.();
  client.resize(120, 40);
  client.resize(121, 40);
  assert.deepEqual(
    sent.map((text) => JSON.parse(String(text)) as unknown),
    [
      { type: "start", cols: 120, rows: 40 },
      { type: "size", cols: 121, rows: 40 },
    ],
  );
});

test("a large paste goes in parts that together are what was pasted", () => {
  const { sent, client } = fake();
  const text = "å".repeat(40_000);
  client.type(text);
  assert.ok(sent.every((part) => part.length <= 16 * 1024));
  assert.equal(Buffer.concat(sent as Uint8Array[]).toString("utf8"), text);
});

test("output is confirmed only once it is on screen, and states are told plainly", () => {
  const { channel, sent, client } = fake();
  const waiting: (() => void)[] = [];
  const states: TerminalState[] = [];
  client.output = (_, shown) => void waiting.push(shown);
  client.state = (state) => void states.push(state);
  for (let n = 0; n < 4; n++)
    channel.onmessage?.({ data: new Uint8Array(16 * 1024).buffer });
  assert.deepEqual(sent, []);
  for (const shown of waiting) shown();
  assert.deepEqual(sent, [
    '{"type":"seen","bytes":32768}',
    '{"type":"seen","bytes":32768}',
  ]);
  for (const data of [
    '{"type":"started"}',
    '{"type":"exited","code":7}',
    '{"type":"surprise"}',
    "not json",
  ])
    channel.onmessage?.({ data });
  channel.onclose?.();
  channel.onclose?.();
  assert.deepEqual(states, ["started", { exited: 7 }, "closed"]);
});

test("Let it finish goes with every start, and the computer's answer and a taken-up terminal are told", () => {
  const { channel, sent, client } = fake();
  const states: TerminalState[] = [];
  const finishing: { on: boolean; minutes: number }[] = [];
  client.state = (state) => void states.push(state);
  client.finishing = (said) => void finishing.push(said);
  client.letFinish(true, 60);
  client.start(80, 24);
  client.letFinish(false);
  client.start(80, 24);
  assert.deepEqual(
    sent.map((text) => JSON.parse(String(text)) as unknown),
    [
      { type: "finish", on: true, minutes: 60 },
      { type: "start", cols: 80, rows: 24, finish: true, minutes: 60 },
      { type: "finish", on: false, minutes: 30 },
      { type: "start", cols: 80, rows: 24 },
    ],
  );
  for (const data of [
    '{"type":"resumed"}',
    '{"type":"finishing","on":true,"minutes":30}',
    '{"type":"finishing","on":false}',
  ])
    channel.onmessage?.({ data });
  assert.deepEqual(states, ["resumed"]);
  assert.deepEqual(finishing, [
    { on: true, minutes: 30 },
    { on: false, minutes: 0 },
  ]);
});

test("closing says so before the channel goes, so the shell is not left to finish", () => {
  const { sent, client } = fake();
  client.letFinish(true);
  client.close();
  assert.deepEqual(
    sent.map((text) => JSON.parse(String(text)) as unknown),
    [{ type: "finish", on: true, minutes: 30 }, { type: "close" }],
  );
});

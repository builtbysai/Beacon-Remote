import assert from "node:assert/strict";
import { test } from "node:test";
import {
  areas,
  CheckClient,
  type CheckState,
  explain,
  fixesOf,
} from "../src/check-client.js";

const GB = 1024 ** 3;

test("every finding says what is wrong and what helps", () => {
  for (const raw of [
    { code: "service", for: "printing", name: "Print Spooler" },
    { code: "service", for: "", name: "Some service" },
    { code: "crash", name: "bad.exe", times: 4 },
    { code: "stopped", times: 1 },
    { code: "disk", times: 2 },
    { code: "processor", percent: 97, name: "busy.exe" },
    { code: "processor", percent: 97, name: null },
    { code: "memory", percent: 93, name: null },
    { code: "router", lost: 25, delay: 4, wifi: true },
    { code: "router", lost: 0, delay: 80, wifi: false },
    { code: "names", name: "10.0.0.9" },
    { code: "printer", why: "offline", jobs: 2, name: "Office" },
    { code: "updates" },
    { code: "uptime", days: 41 },
  ]) {
    const said = explain(raw)!;
    assert.ok(said.title && said.help, raw.code);
    assert.doesNotMatch(
      said.title + said.help,
      /undefined|null|NaN|“”/,
      raw.code,
    );
  }
  assert.equal(explain({ code: "from a newer version" }), null);
  assert.match(explain({ code: "stopped", times: 1 })!.title, /once/);
  assert.match(
    explain({
      code: "crash",
      name: "a.exe",
      times: 3,
      last: "2026-12-29T22:12:35.4868200Z",
    })!.help,
    /^Last .+\. Update/,
  );
});

test("a full drive names what is worth emptying, the largest first", () => {
  const drive = { code: "drive", name: "C:", free: 5 * GB, total: 100 * GB };
  assert.match(
    explain({ ...drive, recycled: GB, downloads: 9 * GB, temporary: 1000 })!
      .help,
    /^There are 9 GB in Downloads, 1 GB in the recycle bin\.$/,
  );
  assert.match(explain(drive)!.help, /no longer needed/);
});

test("the page asks once the channel opens and shows only what it can read", () => {
  const sent: string[] = [];
  const channel = {
    readyState: "open",
    send: (message: string) => sent.push(message),
    close: () => {},
  } as unknown as RTCDataChannel;
  const client = new CheckClient(channel);
  const states: CheckState[] = [];
  client.state = (state) => states.push(state);
  channel.onopen!({} as Event);
  assert.deepEqual(sent, ['{"type":"run"}']);
  const say = (data: string) => channel.onmessage!({ data } as MessageEvent);
  say("not json");
  say('{"type":"working"}');
  say(
    '{"type":"findings","findings":[null,{"code":"updates"},{"code":"new"}],"unread":["printer",7]}',
  );
  assert.equal(states[0], "working");
  const done = states[1] as Exclude<CheckState, string>;
  assert.equal(done.findings.length, 1);
  assert.equal(areas(done.unread), "printer");
  assert.match(areas(), /^drives, .* and restarts$/);
  channel.onclose!({} as Event);
  assert.equal(states.at(-1), "closed");
});

test("only a fix the computer offers has a button, and it is asked for by name", () => {
  const drive = { code: "drive", name: "C:", recycled: 2 * GB };
  assert.deepEqual(fixesOf(drive), []);
  const [fix, ...more] = fixesOf({ ...drive, fixes: ["recycle", "format"] });
  assert.equal(more.length, 0);
  assert.match(fix!.warning, /^2 GB is deleted for good\.$/);
  const sent: string[] = [];
  const channel = {
    readyState: "open",
    send: (message: string) => sent.push(message),
  } as unknown as RTCDataChannel;
  const client = new CheckClient(channel);
  const results: string[] = [];
  client.result = (text) => results.push(text);
  client.fix(fix!);
  assert.deepEqual(sent, ['{"type":"fix","fix":"recycle","name":"C:"}']);
  const say = (data: string) => channel.onmessage!({ data } as MessageEvent);
  say(`{"type":"fixed","fix":"recycle","freed":${2 * GB}}`);
  say('{"type":"fixed","fix":"close","left":1}');
  say('{"type":"fixed"}');
  assert.deepEqual(results, [
    "2 GB freed.",
    "It is still open. It may be asking to save.",
    "That did not work.",
  ]);
});

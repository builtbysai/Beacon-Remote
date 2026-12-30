import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { test } from "node:test";
import { filesWaiting } from "../src/file-queue.js";
import {
  Sha256,
  FileSender,
  POINT_EVERY,
  DownloadResume,
  transferLine,
  type Transfer,
} from "../src/file-transfer.js";

// A saved file's address is given back a minute later: the tests need not wait for that.
const later = globalThis.setTimeout;
globalThis.setTimeout = ((work: () => void, wait?: number, ...rest: []) => {
  const timer = later(work, wait, ...rest);
  if (wait === 60_000) timer.unref();
  return timer;
}) as typeof setTimeout;

test("incremental SHA-256 matches the platform hash for every padding boundary and chunking", () => {
  for (const length of [
    0, 1, 3, 55, 56, 57, 63, 64, 65, 119, 120, 128, 1000, 100_003,
  ]) {
    const data = randomBytes(length);
    const expected = createHash("sha256").update(data).digest("hex");
    for (const step of [1, 7, 16384, 99_999]) {
      const hash = new Sha256();
      for (let offset = 0; offset < data.length; offset += step)
        hash.update(data.subarray(offset, offset + step));
      assert.equal(hash.hex(), expected, `${length} bytes in steps of ${step}`);
    }
  }
});

test("reading the digest does not disturb a hash that keeps going", () => {
  const first = randomBytes(100);
  const second = randomBytes(77);
  const hash = new Sha256().update(first);
  hash.hex();
  hash.update(second);
  assert.equal(
    hash.hex(),
    createHash("sha256").update(first).update(second).digest("hex"),
  );
});

// A stand-in for the browser's RTCDataChannel: records what is sent and lets the test deliver messages.
function fakeChannel() {
  const sent: (string | Uint8Array)[] = [];
  const channel = {
    readyState: "open",
    bufferedAmount: 0,
    bufferedAmountLowThreshold: 0,
    binaryType: "blob",
    onmessage: null as ((event: { data: unknown }) => void) | null,
    onclose: null as (() => void) | null,
    onbufferedamountlow: null as (() => void) | null,
    send: (data: string | Uint8Array) => void sent.push(data),
  };
  return { channel: channel as unknown as RTCDataChannel, raw: channel, sent };
}
const frame = (id: number, bytes: Uint8Array) => {
  const out = new Uint8Array(4 + bytes.length);
  new DataView(out.buffer).setUint32(0, id);
  out.set(bytes, 4);
  return out.buffer;
};

for (const interruption of [
  "cancel",
  "pause",
  "disconnect",
  "timeout",
  "drain",
] as const) {
  test(`an upload waiting for buffer space settles on ${interruption}`, async (t) => {
    if (interruption === "timeout")
      t.mock.timers.enable({ apis: ["setTimeout"] });
    const { channel, raw, sent } = fakeChannel();
    const sender = new FileSender(
      channel,
      () => {},
      () => {},
    );
    sender.ready = true;
    raw.bufferedAmount = 5 * 1024 * 1024;
    const result = sender.send(new File(["beacon"], "test.txt"));
    const deliver = (data: object) =>
      raw.onmessage!({ data: JSON.stringify(data) });
    deliver({ t: "accept", id: 1 });
    for (let attempt = 0; attempt < 20 && !raw.onbufferedamountlow; attempt++) {
      await new Promise<void>((resolve) => setImmediate(resolve));
    }
    assert.ok(raw.onbufferedamountlow, "upload is waiting for its buffer");
    if (interruption === "cancel") sender.cancel();
    else if (interruption === "pause") deliver({ t: "paused" });
    else if (interruption === "disconnect") {
      raw.readyState = "closed";
      raw.onclose!();
    } else if (interruption === "timeout") {
      t.mock.timers.tick(30_000);
    } else {
      raw.bufferedAmount = 0;
      raw.onbufferedamountlow();
      for (let attempt = 0; attempt < 20 && sent.length < 3; attempt++) {
        await new Promise<void>((resolve) => setImmediate(resolve));
      }
      assert.deepEqual(
        sent[1],
        new Uint8Array(frame(1, Buffer.from("beacon"))),
      );
      assert.equal(JSON.parse(sent[2] as string).t, "end");
      deliver({ t: "done", id: 1 });
    }
    const expected =
      interruption === "drain"
        ? "done"
        : interruption === "timeout" || interruption === "disconnect"
          ? "failed"
          : "cancelled";
    assert.equal(await result, expected);
    assert.equal(raw.onbufferedamountlow, null);
    if (interruption !== "drain") {
      assert.deepEqual(
        sent.slice(1).map((item) => JSON.parse(item as string)),
        interruption === "disconnect" ? [] : [{ t: "cancel", id: 1 }],
      );
    }
  });
}

test("a file the computer offers is received only after the person accepts, and only if it arrives intact", async () => {
  const { FileSender } = await import("../src/file-transfer.js");
  const downloads: string[] = [];
  (globalThis as unknown as { document: unknown }).document = {
    createElement: () => {
      const element = {
        download: "",
        href: "",
        click() {
          downloads.push(element.download);
        },
      };
      return element;
    },
  };
  const offers: unknown[] = [];
  const transfers: { status: string; incoming?: boolean }[] = [];
  const { channel, raw, sent } = fakeChannel();
  const sender = new FileSender(
    channel,
    (t) => t && transfers.push(t),
    () => undefined,
    (offer) => offers.push(offer),
  );
  const deliver = (data: unknown) => raw.onmessage!({ data });

  // The computer's ids are even; an odd or malformed offer is ignored.
  deliver(JSON.stringify({ t: "send", id: 3, name: "x", size: 5 }));
  deliver(JSON.stringify({ t: "send", id: 2, name: "", size: 5 }));
  assert.equal(offers.length, 0);
  deliver(JSON.stringify({ t: "send", id: 2, name: "log.txt", size: 11 }));
  assert.equal(offers.length, 1);
  assert.equal(sent.length, 0, "nothing is accepted until the person says so");

  sender.accept({ id: 2, name: "log.txt", size: 11 });
  assert.deepEqual(JSON.parse(sent[0] as string), { t: "accept", id: 2 });
  const data = new TextEncoder().encode("hello world");
  deliver(frame(9, data)); // someone else's id: ignored
  deliver(frame(2, data));
  const good = new Sha256().update(data).hex();

  // A wrong checksum is discarded and reported, nothing is saved.
  const bad = fakeChannel();
  const second = new FileSender(
    bad.channel,
    () => undefined,
    () => undefined,
    () => undefined,
  );
  second.accept({ id: 4, name: "bad.txt", size: 11 });
  bad.raw.onmessage!({ data: frame(4, data) });
  bad.raw.onmessage!({
    data: JSON.stringify({ t: "end", id: 4, sha256: "0".repeat(64) }),
  });
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(JSON.parse(bad.sent[1] as string), {
    t: "failed",
    id: 4,
    reason: "incomplete",
  });
  assert.equal(downloads.length, 0);

  deliver(JSON.stringify({ t: "end", id: 2, sha256: good }));
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(JSON.parse(sent[1] as string), { t: "done", id: 2 });
  assert.deepEqual(downloads, ["log.txt"]);
  assert.equal(transfers.at(-1)?.status, "done");
  assert.equal(transfers.at(-1)?.incoming, true);

  // Too large for the browser: declined with a reason, never accepted.
  const huge = fakeChannel();
  const third = new FileSender(
    huge.channel,
    () => undefined,
    () => undefined,
    () => undefined,
  );
  await third.accept({ id: 6, name: "big.iso", size: 600 * 1024 * 1024 });
  assert.deepEqual(JSON.parse(huge.sent[0] as string), {
    t: "reject",
    id: 6,
    reason: "too-large",
  });
});

test("a file over the memory limit streams to the file the person chose, and only becomes a file if it is intact", async () => {
  const { FileSender } = await import("../src/file-transfer.js");
  const written: Uint8Array[] = [];
  let closed = 0;
  let aborted = 0;
  const host = globalThis as unknown as { showSaveFilePicker?: unknown };
  host.showSaveFilePicker = async () => ({
    createWritable: async () => ({
      write: async (data: Uint8Array) => {
        written.push(new Uint8Array(data));
      },
      close: async () => {
        closed += 1;
      },
      abort: async () => {
        aborted += 1;
      },
    }),
  });
  try {
    const big = 600 * 1024 * 1024;
    const run = async (sha256: (bytes: Uint8Array) => string) => {
      const { channel, raw, sent } = fakeChannel();
      const transfers: { status: string }[] = [];
      const sender = new FileSender(
        channel,
        (t) => t && transfers.push(t),
        () => undefined,
      );
      await sender.accept({ id: 2, name: "big.iso", size: big });
      assert.deepEqual(JSON.parse(sent[0] as string), { t: "accept", id: 2 });
      return { raw, sent, transfers, sha256 };
    };

    // The size announced is large, but only the bytes that arrive are written, in order, never held for later.
    const ok = await run(() => "");
    const first = new Uint8Array(1000).fill(7);
    const hashMatch = new Sha256().update(first).hex();
    // The announced size is not reached, so even a matching checksum is refused: it is not intact.
    ok.raw.onmessage!({ data: frame(2, first) });
    ok.raw.onmessage!({
      data: JSON.stringify({ t: "end", id: 2, sha256: hashMatch }),
    });
    await new Promise((resolve) => setTimeout(resolve, 5));
    assert.equal(written.length, 1);
    assert.equal(written[0]!.length, 1000);
    assert.equal(aborted, 1, "a short file leaves nothing behind");
    assert.equal(closed, 0);
    assert.equal(JSON.parse(ok.sent[1] as string).reason, "incomplete");

    // No streaming support: declined, the offer is never accepted.
    delete host.showSaveFilePicker;
    const none = fakeChannel();
    const refused = new FileSender(
      none.channel,
      () => undefined,
      () => undefined,
    );
    await refused.accept({ id: 4, name: "big.iso", size: big });
    assert.equal(JSON.parse(none.sent[0] as string).reason, "too-large");
  } finally {
    delete host.showSaveFilePicker;
  }
});

test("an upload carries on from the part the computer kept only if that part is exactly this file's start", async () => {
  const { FileSender } = await import("../src/file-transfer.js");
  const bytes = randomBytes(50_000);
  const file = new File([bytes], "tool.bin");
  const settle = () => new Promise((resolve) => setTimeout(resolve, 20));
  const start = () => {
    const { channel, raw, sent } = fakeChannel();
    const sender = new FileSender(
      channel,
      () => undefined,
      () => undefined,
    );
    sender.ready = true;
    return { sender, raw, sent };
  };
  const frames = (sent: (string | Uint8Array)[]) =>
    sent.filter((item): item is Uint8Array => typeof item !== "string");

  // The computer kept the first 20,000 bytes and proves it with their hash: only the rest is sent.
  const good = start();
  const done = good.sender.send(file);
  await settle();
  assert.equal(JSON.parse(good.sent[0] as string).fresh, undefined);
  good.raw.onmessage!({
    data: JSON.stringify({
      t: "accept",
      id: 1,
      resume: {
        offset: 20_000,
        sha256: createHash("sha256")
          .update(bytes.subarray(0, 20_000))
          .digest("hex"),
      },
    }),
  });
  for (let i = 0; i < 200 && !String(good.sent.at(-1)).includes('"end"'); i++)
    await settle();
  const payload = Buffer.concat(frames(good.sent).map((f) => f.subarray(4)));
  assert.deepEqual(payload, bytes.subarray(20_000));
  const end = JSON.parse(good.sent.at(-1) as string);
  assert.equal(end.t, "end");
  assert.equal(end.sha256, createHash("sha256").update(bytes).digest("hex"));
  good.raw.onmessage!({
    data: JSON.stringify({ t: "done", id: 1, name: "tool.bin" }),
  });
  assert.equal(await done, "done");

  // A kept part that is not this file's start is thrown away and the file starts again from nothing.
  const bad = start();
  void bad.sender.send(file);
  await settle();
  bad.raw.onmessage!({
    data: JSON.stringify({
      t: "accept",
      id: 1,
      resume: { offset: 20_000, sha256: "0".repeat(64) },
    }),
  });
  for (let i = 0; i < 200 && bad.sent.length < 3; i++) await settle();
  const messages = bad.sent
    .filter((item) => typeof item === "string")
    .map((item) => JSON.parse(item as string));
  assert.equal(messages[1].t, "cancel");
  assert.equal(messages[2].t, "offer");
  assert.equal(messages[2].fresh, true);
  bad.raw.readyState = "closed";
  bad.raw.onclose!();
});

test("download resume survives a channel replacement only within its viewer grant", async () => {
  const cache = new DownloadResume();
  const first = fakeChannel();
  const states: Transfer[] = [];
  const offer = {
    id: 2,
    name: "resume.bin",
    size: 8,
    transferId: "a".repeat(32),
  };
  const data = new TextEncoder().encode("abcdefgh");
  const sender = new FileSender(
    first.channel,
    (t) => {
      if (t) states.push(t);
    },
    () => {},
    () => {},
    { downloads: cache },
  );
  await sender.accept(offer);
  first.raw.onmessage!({ data: frame(2, data.slice(0, 4)) });
  first.raw.readyState = "closed";
  first.raw.onclose!();
  assert.equal(states.at(-1)?.status, "interrupted");
  const second = fakeChannel();
  const receiver = new FileSender(
    second.channel,
    () => {},
    () => {},
    () => {},
    { downloads: cache },
  );
  const next = { ...offer, id: 4 };
  assert.equal(cache.has(next), true);
  assert.equal(
    second.sent.length,
    0,
    "reconnecting does not accept automatically",
  );
  await receiver.accept(next);
  assert.deepEqual(JSON.parse(second.sent[0] as string), {
    t: "accept",
    id: 4,
    resume: { offset: 4, sha256: new Sha256().update(data.slice(0, 4)).hex() },
  });
  second.raw.onmessage!({ data: frame(4, data.slice(4)) });
  // Stop discards the complete-but-unconfirmed copy too.
  cache.dispose();
  receiver.cancel();
  assert.equal(cache.has(next), false);
  second.raw.readyState = "closed";
  second.raw.onclose!();
  assert.equal(cache.has(next), false);
});

test("discard and mismatched offers never reuse download bytes", async () => {
  for (const action of ["discard", "different-token", "different-size"]) {
    const cache = new DownloadResume();
    const first = fakeChannel();
    const offer = {
      id: 2,
      name: "same.bin",
      size: 8,
      transferId: "b".repeat(32),
    };
    const sender = new FileSender(
      first.channel,
      () => {},
      () => {},
      () => {},
      { downloads: cache },
    );
    await sender.accept(offer);
    first.raw.onmessage!({ data: frame(2, new Uint8Array([1, 2, 3, 4])) });
    first.raw.readyState = "closed";
    first.raw.onclose!();
    if (action === "discard") cache.clear();
    const next = {
      ...offer,
      id: 4,
      ...(action === "different-token" ? { transferId: "c".repeat(32) } : {}),
      ...(action === "different-size" ? { size: 9 } : {}),
    };
    assert.equal(cache.has(next), false);
    if (action === "discard") assert.equal(cache.refuses(next), true);
    else {
      const second = fakeChannel();
      const receiver = new FileSender(
        second.channel,
        () => {},
        () => {},
        () => {},
        { downloads: cache },
      );
      await receiver.accept(next);
      assert.deepEqual(JSON.parse(second.sent[0] as string), {
        t: "accept",
        id: 4,
      });
      receiver.cancel();
    }
    cache.dispose();
  }
});

test("host readiness discards a partial copy that no longer belongs to its pending transfer", async () => {
  const cache = new DownloadResume();
  const first = fakeChannel();
  const offer = { id: 2, name: "one.bin", size: 8, transferId: "d".repeat(32) };
  const sender = new FileSender(
    first.channel,
    () => {},
    () => {},
    () => {},
    { downloads: cache },
  );
  await sender.accept(offer);
  first.raw.onmessage!({ data: frame(2, new Uint8Array([1, 2])) });
  first.raw.readyState = "closed";
  first.raw.onclose!();
  const second = fakeChannel();
  new FileSender(
    second.channel,
    () => {},
    () => {},
    () => {},
    { downloads: cache },
  );
  second.raw.onmessage!({
    data: JSON.stringify({
      t: "ready",
      files: true,
      maxFile: 1024,
      downloadTransferId: offer.transferId,
    }),
  });
  assert.equal(cache.has(offer), true);
  second.raw.onmessage!({
    data: JSON.stringify({
      t: "ready",
      files: true,
      maxFile: 1024,
      downloadTransferId: null,
    }),
  });
  assert.equal(cache.has(offer), false);
  cache.dispose();
});

test("an upload reports how much has gone while it is sending", async () => {
  const { channel, raw, sent } = fakeChannel();
  const sender = new FileSender(
    channel,
    () => {},
    () => {},
  );
  sender.ready = true;
  const size = 200_000;
  const seen: number[] = [];
  const result = sender.send(
    new File([new Uint8Array(size)], "big.bin"),
    [],
    (transfer) => {
      if (transfer.status === "sending") seen.push(transfer.sent);
    },
  );
  const deliver = (data: object) =>
    raw.onmessage!({ data: JSON.stringify(data) });
  deliver({ t: "accept", id: 1 });
  const ended = () =>
    sent.some((data) => typeof data === "string" && data.includes('"end"'));
  for (let attempt = 0; attempt < 50 && !ended(); attempt++)
    await new Promise<void>((resolve) => setImmediate(resolve));
  deliver({ t: "done", id: 1, name: "big.bin" });
  assert.equal(await result, "done");
  assert.ok(seen.some((bytes) => bytes > 0 && bytes < size));
  assert.equal(seen.at(-1), size);
});

test("an empty file goes both ways, and a full disk is named before anything is sent", async () => {
  const nothing = createHash("sha256").digest("hex");
  const settle = () => new Promise((resolve) => setTimeout(resolve, 20));
  const seen: (Transfer | null)[] = [];
  const offers: { size: number }[] = [];
  const { channel, raw, sent } = fakeChannel();
  const sender = new FileSender(
    channel,
    (transfer) => void seen.push(transfer),
    () => undefined,
    (offer) => void (offer && offers.push(offer)),
  );
  sender.ready = true;
  const texts = () =>
    sent
      .filter((item) => typeof item === "string")
      .map((item) => JSON.parse(item as string));

  const up = sender.send(new File([], "empty.txt"));
  await settle();
  assert.equal(texts()[0].size, 0);
  raw.onmessage!({ data: JSON.stringify({ t: "accept", id: 1 }) });
  await settle();
  assert.deepEqual(texts()[1], { t: "end", id: 1, sha256: nothing });
  assert.equal(sent.length, 2, "no data frame");
  raw.onmessage!({ data: JSON.stringify({ t: "done", id: 1, name: "e" }) });
  assert.equal(await up, "done");

  const full = sender.send(new File(["x"], "big.bin"));
  await settle();
  raw.onmessage!({
    data: JSON.stringify({ t: "reject", id: 3, reason: "full" }),
  });
  assert.equal(await full, "failed");
  assert.equal(seen.at(-1)!.note, "There is not enough space left there.");

  raw.onmessage!({
    data: JSON.stringify({ t: "send", id: 2, name: "empty.txt", size: 0 }),
  });
  assert.equal(offers.length, 1);
  assert.equal(offers[0]!.size, 0);
});

test("a file whose connection was lost is said to wait, not to have failed", () => {
  const lost: Transfer = {
    name: "film.mp4",
    size: 100,
    sent: 40,
    status: "failed",
    note: "The file connection closed.",
  };
  assert.equal(
    transferLine(lost, [{ name: "film.mp4", status: "waiting" }]),
    "film.mp4 waits for the connection",
  );
  assert.equal(
    transferLine(lost, [{ name: "film.mp4", status: "failed" }]),
    "Could not send film.mp4. The file connection closed.",
  );
});

test("after a lost connection only the bytes since the last checksum point are read again", async () => {
  const bytes = Buffer.alloc(2 * POINT_EVERY + 300_000, 7);
  bytes.writeUInt32BE(0xbeac0, POINT_EVERY);
  const file = new File([bytes], "big.bin");
  const answer = (raw: ReturnType<typeof fakeChannel>["raw"], data: object) =>
    raw.onmessage!({ data: JSON.stringify(data) });
  const until = async (done: () => boolean) => {
    for (let i = 0; i < 4000 && !done(); i++)
      await new Promise<void>((resolve) => setTimeout(resolve));
    assert.ok(done());
  };
  const start = () => {
    const made = fakeChannel();
    const sender = new FileSender(
      made.channel,
      () => {},
      () => {},
    );
    sender.ready = true;
    return { ...made, sender, result: sender.send(file) };
  };
  const first = start();
  await until(() => first.sent.length > 0);
  answer(first.raw, { t: "accept", id: 1 });
  await until(
    () => String(first.sent.at(-1)).startsWith("{") && first.sent.length > 2,
  );
  first.raw.readyState = "closed";
  first.raw.onclose!();
  assert.notEqual(await first.result, "done");

  const reads: [number, number][] = [];
  const slice = file.slice.bind(file);
  file.slice = (from = 0, to = file.size) => {
    reads.push([from, to]);
    return slice(from, to);
  };
  const offset = POINT_EVERY + 100_000;
  const again = start();
  await until(() => again.sent.length > 0);
  answer(again.raw, {
    t: "accept",
    id: 1,
    resume: {
      offset,
      sha256: createHash("sha256")
        .update(bytes.subarray(0, offset))
        .digest("hex"),
    },
  });
  await until(() => String(again.sent.at(-1)).includes('"end"'));
  assert.deepEqual(reads, [
    [POINT_EVERY, offset],
    [offset, file.size],
  ]);
  assert.equal(
    JSON.parse(again.sent.at(-1) as string).sha256,
    createHash("sha256").update(bytes).digest("hex"),
  );
  again.raw.readyState = "closed";
  again.raw.onclose!();
});

test("a list out of sight says how many files it keeps", () => {
  const job = (status: "waiting" | "active" | "done" | "failed") => ({
    id: 1,
    direction: "up" as const,
    name: "a",
    folder: [],
    size: 1,
    done: 0,
    status,
  });
  assert.equal(filesWaiting([]), "");
  assert.equal(filesWaiting([job("done"), job("failed")]), "");
  assert.equal(filesWaiting([job("waiting")]), "1 file waits for you.");
  assert.equal(
    filesWaiting([job("active"), job("waiting"), job("done")]),
    "2 files wait for you.",
  );
});

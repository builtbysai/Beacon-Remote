import assert from "node:assert/strict";
import { test } from "node:test";
import { DirectVideo, FrameOrder, frameCount } from "../src/direct-video.js";

test("decoding starts at a keyframe and follows each frame after it", () => {
  const order = new FrameOrder<string>();
  assert.deepEqual(order.video(false, 1, null, "a"), []);
  assert.deepEqual(order.video(true, 2, null, "b"), ["b"]);
  assert.deepEqual(order.video(false, 3, null, "c"), ["c"]);
  assert.deepEqual(order.video(false, 3, null, "c"), [], "a repeated frame");
});

test("a lost frame stops decoding until the next keyframe", () => {
  const order = new FrameOrder<string>();
  order.video(true, 10, null, "a");
  assert.deepEqual(order.video(false, 12, null, "c"), [], "11 never arrived");
  assert.deepEqual(order.video(false, 13, null, "d"), [], "still waiting");
  assert.deepEqual(order.video(true, 14, null, "e"), ["e"]);
  assert.deepEqual(order.video(false, 15, null, "f"), ["f"]);
});

test("without frame numbers every frame after a keyframe is decoded", () => {
  const order = new FrameOrder<string>();
  assert.deepEqual(order.video(false, undefined, null, "a"), []);
  assert.deepEqual(order.video(true, undefined, null, "b"), ["b"]);
  assert.deepEqual(order.video(false, undefined, null, "c"), ["c"]);
});

test("each frame is decoded once and in order, whichever way it comes first", () => {
  const order = new FrameOrder<string>();
  order.video(true, 1, null, "key");
  // The computer starts numbering while the video runs; the first copy beats the first numbered video frame.
  assert.deepEqual(order.copy(2, "2 copy"), []);
  assert.deepEqual(order.video(false, 2, 1, "1"), ["1", "2 copy"]);
  assert.deepEqual(order.video(false, 3, 2, "2"), [], "its copy came first");
  assert.deepEqual(order.copy(3, "3 copy"), ["3 copy"]);
  // 4 is large and comes as video only; 5's copy waits for it.
  assert.deepEqual(order.copy(5, "5 copy"), []);
  assert.deepEqual(order.video(false, 4, 3, "3"), []);
  assert.deepEqual(order.video(false, 5, 4, "4"), ["4", "5 copy"]);
  assert.deepEqual(order.copy(4, "4 copy"), [], "too late");
  // A lost copy costs nothing.
  assert.deepEqual(order.video(false, 6, 5, "5"), []);
  assert.deepEqual(order.video(false, 7, 6, "6"), ["6"]);
});

test("a copy fills in for a video frame the network lost, and a real gap still waits for a keyframe", () => {
  const order = new FrameOrder<string>();
  order.video(true, 1, 1, "key");
  assert.deepEqual(order.copy(2, "2 copy"), ["2 copy"]);
  assert.deepEqual(order.video(false, 3, 3, "3"), ["3"], "2 came as a copy");
  assert.deepEqual(order.video(false, 5, 5, "5"), [], "4 never came");
  assert.deepEqual(order.copy(6, "6 copy"), []);
  assert.deepEqual(order.video(true, 6, 7, "key"), ["key"]);
  assert.deepEqual(order.copy(8, "8 copy"), ["8 copy"]);
});

test("the computer's frame number is read from in front of the picture", () => {
  const unit = (...count: number[]) =>
    new Uint8Array([
      ...[0, 0, 0, 1, 6, 5, 21],
      ...new TextEncoder().encode("beacon-frame-v1!"),
      ...count,
      0x80,
      ...[0, 0, 0, 1, 0x41, 9, 9],
    ]).buffer;
  assert.equal(frameCount(unit(0x80, 0x80, 0x80, 0x82, 0xac)), 300);
  assert.equal(frameCount(unit(0x80, 0x80, 0x80, 0x02, 0xac)), null);
  assert.equal(frameCount(new Uint8Array([0, 0, 0, 1, 0x41, 9]).buffer), null);
  assert.equal(frameCount(new ArrayBuffer(0)), null);
});

test("a slow decoder gets every frame, and one that cannot catch up hands over to the ordinary track", async () => {
  const fake = globalThis as Record<string, unknown>;
  const decoded: string[] = [];
  let queue = 0;
  fake.MediaStreamTrackGenerator = class {
    writable = new WritableStream();
    stop() {}
  };
  fake.VideoDecoder = class {
    state = "configured";
    get decodeQueueSize() {
      return queue;
    }
    configure() {}
    decode(chunk: { type: string }) {
      decoded.push(chunk.type);
    }
    close() {
      this.state = "closed";
    }
  };
  fake.EncodedVideoChunk = class {
    type: string;
    constructor(init: { type: string }) {
      this.type = init.type;
    }
  };
  try {
    let failed = 0;
    const video = new DirectVideo({
      stream: () => undefined,
      failed: () => failed++,
    });
    const feed = (type: "key" | "delta", frameId: number) =>
      video.feed({
        type,
        timestamp: 0,
        data: new ArrayBuffer(8),
        getMetadata: () => ({ frameId }),
      });
    feed("key", 1);
    queue = 10;
    feed("delta", 2);
    feed("delta", 3);
    assert.deepEqual(decoded, ["key", "delta", "delta"]);
    queue = 31;
    feed("delta", 4);
    feed("delta", 5);
    assert.equal(decoded.length, 3);
    assert.equal(failed, 1);
  } finally {
    delete fake.MediaStreamTrackGenerator;
    delete fake.VideoDecoder;
    delete fake.EncodedVideoChunk;
  }
});

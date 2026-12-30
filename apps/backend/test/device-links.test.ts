import assert from "node:assert/strict";
import {
  createHash,
  generateKeyPairSync,
  randomBytes,
  randomUUID,
  sign,
} from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";
import {
  deviceLinkEndMessage,
  deviceLinkMessage,
  type DeviceLinkVisit,
} from "../../../packages/protocol/src/index.js";

test(
  "two computers of one person meet and pass messages; nobody else gets in, and a removed one gets out",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const app = await createApp(pool, {
      DATABASE_URL: url,
      WEB_ORIGIN: "https://remote.example.test",
      NODE_ENV: "test",
      HOST: "127.0.0.1",
      PORT: 3029,
      SESSION_SECRET: randomBytes(32).toString("hex"),
      CONTROL_ENABLED: "true",
      TURN_URLS: ["turn:relay.example.test:3478"],
      TURN_SECRET: randomBytes(32).toString("hex"),
    });
    await app.ready();
    const accounts: string[] = [];
    const person = async () => {
      const id = randomUUID();
      accounts.push(id);
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'fixture')",
        [id, `${id}@example.test`],
      );
      return id;
    };
    const computer = async (account: string) => {
      const id = randomUUID();
      const keys = generateKeyPairSync("ed25519");
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key) VALUES ($1,$2,'Desk',$3)",
        [
          id,
          account,
          (
            keys.publicKey.export({ format: "der", type: "spki" }) as Buffer
          ).subarray(-32),
        ],
      );
      const visit = async (
        link: string,
        other: string,
        more: Partial<DeviceLinkVisit> = {},
        change: Partial<DeviceLinkVisit> = {},
      ) => {
        const body = {
          machineId: id,
          timestamp: Date.now(),
          nonce: randomUUID(),
          link,
          other,
          visit: id,
          said: 0,
          say: [],
          of: null,
          heard: 0,
          ...more,
        };
        const digest = createHash("sha256")
          .update(body.say.join("\n"))
          .digest("hex");
        const response = await app.inject({
          method: "POST",
          url: "/api/agent/link",
          payload: {
            version: 1,
            waitMillis: 0,
            ...body,
            signature: sign(
              null,
              Buffer.from(deviceLinkMessage(body, digest)),
              keys.privateKey,
            ).toString("base64"),
            ...change,
          },
        });
        return { status: response.statusCode, ...response.json() };
      };
      const end = async (link: string, other: string, nonce: string) => {
        const body = {
          machineId: id,
          timestamp: Date.now(),
          nonce,
          link,
          other,
          done: true,
        };
        const response = await app.inject({
          method: "POST",
          url: "/api/agent/link/end",
          payload: {
            version: 1,
            ...body,
            signature: sign(
              null,
              Buffer.from(deviceLinkEndMessage(body)),
              keys.privateKey,
            ).toString("base64"),
          },
        });
        return response.statusCode;
      };
      return { id, visit, end };
    };
    try {
      const owner = await person();
      const [desk, laptop] = [await computer(owner), await computer(owner)];
      const strange = await computer(await person());
      const link = randomUUID();

      // Alone: nobody there, and no relay yet.
      const alone = await desk.visit(link, laptop.id, { say: ["hello"] });
      assert.deepEqual(
        [alone.status, alone.visit, alone.messages, alone.iceServers],
        [200, null, [], []],
      );
      // Waiting ends when the other comes, not after the time.
      const began = Date.now();
      const waiting = desk.visit(link, laptop.id, {
        say: ["hello"],
        waitMillis: 15_000,
      });
      await new Promise((done) => setTimeout(done, 100));
      const came = await laptop.visit(link, desk.id, { say: ["hi", "offer"] });
      assert.deepEqual([came.visit, came.messages], [desk.id, ["hello"]]);
      assert.equal(came.iceServers.at(-1).urls[0].startsWith("turn:"), true);
      assert.deepEqual((await waiting).messages, ["hi", "offer"]);
      assert.ok(Date.now() - began < 5_000);
      // A message sent twice counts once; the next one arrives alone.
      await desk.visit(link, laptop.id, { say: ["hello", "answer"] });
      assert.deepEqual(
        (await laptop.visit(link, desk.id, { of: desk.id, heard: 1 })).messages,
        ["answer"],
      );
      // One side starts over: the other sees a new visit and only its new messages.
      const again = randomUUID();
      await desk.visit(link, laptop.id, { visit: again, say: ["again"] });
      const back = await laptop.visit(link, desk.id, { of: desk.id, heard: 2 });
      assert.deepEqual([back.visit, back.messages], [again, ["again"]]);

      // Somebody else's computer, the same number: not even a place to wait.
      assert.equal((await strange.visit(link, desk.id)).status, 404);
      assert.equal((await desk.visit(link, strange.id)).status, 404);
      assert.equal((await desk.visit(link, desk.id)).status, 404);
      // Another computer of the owner with this number meets nobody there.
      const third = await computer(owner);
      assert.equal((await third.visit(link, desk.id)).visit, null);
      // Changed on the way, or played again.
      assert.equal(
        (await desk.visit(link, laptop.id, {}, { say: ["changed"] })).status,
        401,
      );
      const nonce = randomUUID();
      assert.equal((await desk.visit(link, laptop.id, { nonce })).status, 200);
      assert.equal((await desk.visit(link, laptop.id, { nonce })).status, 409);

      // The end of a copy is on the owner's list once, and nobody else can write there.
      const told = async () =>
        (
          await pool.query<{ kind: string; detail: string[] }>(
            "SELECT kind,detail FROM account_notices WHERE account_id=$1 ORDER BY created_at",
            [owner],
          )
        ).rows;
      const nonceOnce = randomUUID();
      assert.equal(await desk.end(link, laptop.id, nonceOnce), 200);
      assert.equal(await desk.end(link, laptop.id, nonceOnce), 409);
      assert.equal(await strange.end(link, desk.id, randomUUID()), 404);
      assert.deepEqual(await told(), [
        { kind: "copy-finished", detail: ["Desk, with Desk"] },
      ]);

      // Removed while the other waits: the wait ends with a refusal.
      const last = laptop.visit(link, desk.id, {
        of: desk.id,
        heard: 0,
        waitMillis: 1_500,
      });
      const held = laptop.visit(randomUUID(), desk.id, { waitMillis: 1_500 });
      await new Promise((done) => setTimeout(done, 100));
      await pool.query("UPDATE machines SET revoked_at=now() WHERE id=$1", [
        desk.id,
      ]);
      await last;
      assert.equal((await held).status, 404);
      assert.equal((await desk.visit(link, laptop.id)).status, 401);
      assert.equal((await laptop.visit(link, desk.id)).status, 404);
    } finally {
      await app.close();
      await pool.query("DELETE FROM machines WHERE account_id=ANY($1)", [
        accounts,
      ]);
      await pool.query("DELETE FROM accounts WHERE id=ANY($1)", [accounts]);
      await pool.end();
    }
  },
);

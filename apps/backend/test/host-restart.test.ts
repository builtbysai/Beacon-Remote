import assert from "node:assert/strict";
import {
  createHash,
  generateKeyPairSync,
  randomBytes,
  randomUUID,
  sign,
} from "node:crypto";
import { once } from "node:events";
import { test } from "node:test";
import { Pool } from "pg";
import type { WebSocket } from "ws";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";
import { heartbeatMessage } from "../../../packages/protocol/src/index.js";

type Message = { type: string; [key: string]: unknown };

test(
  "a session goes to the next run of the app that served it, and only then",
  { skip: !process.env.TEST_DATABASE_URL },
  async (t) => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const origin = "https://remote.example.test";
    const app = await createApp(pool, {
      DATABASE_URL: url,
      WEB_ORIGIN: origin,
      NODE_ENV: "test",
      HOST: "127.0.0.1",
      PORT: 3010,
      SESSION_SECRET: randomBytes(32).toString("hex"),
    });
    await app.ready();
    const account = randomUUID();
    const login = randomBytes(32).toString("base64url");
    const headers = { origin, cookie: `remote_session=${login}` };
    const sockets: WebSocket[] = [];
    // Everything a socket receives, in order, with a wait for the next message of one type.
    const connect = async (
      id: string,
      role: "viewer" | "machine",
      h: Record<string, string>,
    ) => {
      const seen: Message[] = [];
      const socket = await app.injectWS(
        `/api/sessions/${id}/signal?role=${role}`,
        { headers: h },
        {
          onInit: (created) => {
            created.on("message", (data) =>
              seen.push(JSON.parse(data.toString()) as Message),
            );
          },
        },
      );
      sockets.push(socket);
      return {
        socket,
        closed: once(socket, "close"),
        send: (body: Message) => socket.send(JSON.stringify(body)),
        async got(type: string) {
          for (let waited = 0; waited < 4000; waited += 20) {
            const at = seen.findIndex((message) => message.type === type);
            if (at >= 0) return seen.splice(0, at + 1).at(-1)!;
            await new Promise((resolve) => setTimeout(resolve, 20));
          }
          throw new Error(`No "${type}" within 4 seconds`);
        },
      };
    };
    const status = async (id: string) =>
      (await pool.query("SELECT status FROM view_sessions WHERE id=$1", [id]))
        .rows[0].status as string;
    let address = 0;
    const computer = async (approval: "policy" | "local" = "policy") => {
      const id = randomUUID();
      // Requests are limited per address; each computer's come from one of their own.
      const remoteAddress = `10.0.0.${++address}`;
      const keys = generateKeyPairSync("ed25519");
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key,last_seen_at) VALUES ($1,$2,'Restart fixture',$3,now())",
        [
          id,
          account,
          keys.publicKey.export({ type: "spki", format: "der" }).subarray(-32),
        ],
      );
      if (approval === "policy")
        await pool.query(
          "INSERT INTO machine_access(machine_id,mode,allow_control) VALUES ($1,'trusted',true)",
          [id],
        );
      const beat = async (run: string) => {
        const timestamp = Date.now();
        const nonce = randomUUID();
        const answer = await app.inject({
          method: "POST",
          url: "/api/agent/heartbeat",
          payload: {
            version: 1,
            machineId: id,
            timestamp,
            nonce,
            instanceId: run,
            signature: sign(
              null,
              Buffer.from(heartbeatMessage(id, timestamp, nonce, run)),
              keys.privateKey,
            ).toString("base64"),
          },
        });
        assert.equal(answer.statusCode, 200);
        return answer.json().sessions as { id: string; token: string }[];
      };
      const open = async (
        run: string,
        reattaches: boolean,
        sameRunOnly?: boolean,
      ) => {
        const created = await app.inject({
          method: "POST",
          url: `/api/machines/${id}/sessions`,
          remoteAddress,
          headers,
          payload: { source: "desktop" },
        });
        assert.equal(created.statusCode, 200);
        assert.equal(created.json().approval, approval);
        const grant = (await beat(run))[0]!;
        const viewer = await connect(grant.id, "viewer", headers);
        const host = await connect(grant.id, "machine", {
          authorization: `Bearer ${grant.token}`,
        });
        host.send({
          type: "consent",
          accepted: true,
          resumable: true,
          reattaches,
          ...(sameRunOnly ? { sameRunOnly } : {}),
        });
        await viewer.got("consent");
        return { grant, viewer, host };
      };
      return { beat, open };
    };
    try {
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'fixture')",
        [account, `${account}@example.test`],
      );
      await pool.query(
        "INSERT INTO browser_sessions VALUES ($1,$2,now()+interval '1 hour')",
        [createHash("sha256").update(login).digest("hex"), account],
      );

      await t.test("the next run takes the session over", async () => {
        const phone = await computer();
        const first = randomUUID();
        const { grant, viewer, host } = await phone.open(first, true);
        // The same run asking again is not a restart.
        assert.deepEqual(await phone.beat(first), []);
        assert.equal(host.socket.readyState, 1);

        host.socket.terminate();
        await viewer.got("host-away");
        // Still the same run: it comes back by itself, so the session is offered to nobody.
        assert.deepEqual(await phone.beat(first), []);

        const second = randomUUID();
        const offered = await phone.beat(second);
        assert.deepEqual(
          offered.map(({ id, token }) => ({ id, token })),
          [{ id: grant.id, token: grant.token }],
        );
        const next = await connect(grant.id, "machine", {
          authorization: `Bearer ${grant.token}`,
        });
        assert.equal((await next.got("joined")).generation, 1);
        next.send({
          type: "consent",
          accepted: true,
          resumable: true,
          reattaches: true,
        });
        // The old picture's viewer is let go, and its normal way back leads to the new run.
        await viewer.closed;
        const resumed = await app.inject({
          method: "POST",
          url: `/api/sessions/${grant.id}/resume`,
          headers,
          payload: {},
        });
        assert.equal(resumed.statusCode, 200);
        const back = await connect(grant.id, "viewer", headers);
        assert.equal((await back.got("consent")).accepted, true);
        assert.equal((await next.got("viewer-resumed")).generation, 2);
        next.send({ type: "offer", sdp: "v=0", generation: 2 });
        assert.equal((await back.got("offer")).sdp, "v=0");
        assert.equal(await status(grant.id), "active");
        assert.deepEqual(await phone.beat(second), []);
        next.send({ type: "stop" });
        await back.got("ended");
      });

      await t.test("the next run is noticed before the lost one", async () => {
        const phone = await computer();
        const { grant, viewer, host } = await phone.open(randomUUID(), true);
        // The old socket still looks open: its end was never heard of.
        const offered = await phone.beat(randomUUID());
        assert.equal(offered[0]!.id, grant.id);
        await viewer.got("host-away");
        await host.closed;
        assert.equal(await status(grant.id), "active");
      });

      await t.test(
        "the next run may refuse, and must answer first",
        async () => {
          const phone = await computer();
          for (const said of [
            { type: "consent", accepted: false },
            { type: "renew", nonce: "1" },
          ]) {
            const { grant, viewer } = await phone.open(randomUUID(), true);
            await phone.beat(randomUUID());
            const next = await connect(grant.id, "machine", {
              authorization: `Bearer ${grant.token}`,
            });
            next.send(said);
            await next.closed;
            await viewer.closed;
            assert.equal(
              await status(grant.id),
              said.nonce ? "ended" : "denied",
            );
          }
        },
      );

      await t.test("an app that keeps failing is not fed forever", async () => {
        const phone = await computer();
        const { grant } = await phone.open(randomUUID(), true);
        for (let run = 0; run < 3; run++)
          assert.equal((await phone.beat(randomUUID()))[0]!.id, grant.id);
        assert.deepEqual(await phone.beat(randomUUID()), []);
        assert.equal(await status(grant.id), "ended");
      });

      await t.test(
        "what a person allowed waits for the same run, never for the next",
        async () => {
          const phone = await computer("local");
          const first = randomUUID();
          const { grant, viewer, host } = await phone.open(first, true);
          const back = () =>
            connect(grant.id, "machine", {
              authorization: `Bearer ${grant.token}`,
            });
          host.socket.terminate();
          await viewer.got("host-away");
          // Nobody else's key opens it, and the phone is not asked again.
          await assert.rejects(
            connect(grant.id, "machine", {
              authorization: `Bearer ${"x".repeat(43)}`,
            }),
          );
          assert.deepEqual(await phone.beat(first), []);
          const same = await back();
          assert.equal((await same.got("joined")).generation, 1);
          assert.equal(await status(grant.id), "active");

          // The app started again: that Allow is over, and its key with it.
          assert.deepEqual(await phone.beat(randomUUID()), []);
          assert.equal(await status(grant.id), "ended");
          await assert.rejects(back());

          // Taken off the account while it is away: it cannot return either.
          const other = await computer("local");
          const second = await other.open(randomUUID(), true);
          second.host.socket.terminate();
          await second.viewer.got("host-away");
          await pool.query("UPDATE machines SET revoked_at=now() WHERE id=$1", [
            (
              await pool.query(
                "SELECT machine_id FROM view_sessions WHERE id=$1",
                [second.grant.id],
              )
            ).rows[0].machine_id,
          ]);
          await second.viewer.got("ended");
          assert.equal(await status(second.grant.id), "ended");
        },
      );

      await t.test(
        "a computer's program returns to its own session, its next run never",
        async () => {
          for (const approval of ["local", "policy"] as const) {
            const pc = await computer(approval);
            const first = randomUUID();
            const { grant, viewer, host } = await pc.open(first, true, true);
            const back = () =>
              connect(grant.id, "machine", {
                authorization: `Bearer ${grant.token}`,
              });
            host.socket.terminate();
            await viewer.got("host-away");
            assert.deepEqual(await pc.beat(first), []);
            const same = await back();
            assert.equal((await same.got("joined")).generation, 1);
            await viewer.closed;
            assert.equal(await status(grant.id), "active");
            // The app itself started again: nothing is offered to it, also not what its own policy allowed.
            assert.deepEqual(await pc.beat(randomUUID()), []);
            assert.equal(await status(grant.id), "ended");
            await assert.rejects(back());
          }
          // Stop pressed without a line is heard as soon as there is one.
          const pc = await computer("local");
          const { grant, viewer, host } = await pc.open(
            randomUUID(),
            true,
            true,
          );
          host.socket.terminate();
          await viewer.got("host-away");
          const late = await connect(grant.id, "machine", {
            authorization: `Bearer ${grant.token}`,
          });
          late.send({ type: "stop" });
          await late.closed;
          assert.equal(await status(grant.id), "ended");
        },
      );

      await t.test("an app that never returns is not waited for", async () => {
        const pc = await computer();
        const { grant, viewer, host } = await pc.open(randomUUID(), false);
        host.socket.terminate();
        await viewer.got("ended");
        assert.equal(await status(grant.id), "ended");
      });
    } finally {
      for (const socket of sockets) socket.terminate();
      await app.close();
      await pool.query("DELETE FROM accounts WHERE id=$1", [account]);
      await pool.end();
    }
  },
);

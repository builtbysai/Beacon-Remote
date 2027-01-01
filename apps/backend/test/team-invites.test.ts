import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { hash } from "@node-rs/argon2";
import { applyMigrations } from "../src/migrations.js";

const sha = (value: string) => createHash("sha256").update(value).digest("hex");

// Adding someone to a team must answer the same whether or not the address has a confirmed account, or the team
// page becomes a way to find out who uses Beacon Remote. An address without one gets a saved place that becomes a
// membership when it signs in to a confirmed account.
test(
  "adding a team member answers the same for any address, and a saved place joins on a confirmed sign-in",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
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
      PORT: 3024,
      SESSION_SECRET: randomBytes(32).toString("hex"),
    });
    await app.ready();
    const made: string[] = [];
    const owner = randomUUID();
    const token = randomBytes(32).toString("base64url");
    const headers = { origin, cookie: `remote_session=${token}` };
    const password = `team-${randomBytes(12).toString("hex")}`;
    const account = async (email: string, verified: boolean) => {
      const id = randomUUID();
      made.push(id);
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash,email_verified) VALUES ($1,$2,$3,$4)",
        [id, email, await hash(password), verified],
      );
      return id;
    };
    try {
      made.push(owner);
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'fixture')",
        [owner, `${owner}@example.test`],
      );
      await pool.query(
        "INSERT INTO browser_sessions VALUES ($1,$2,now()+interval '1 hour')",
        [sha(token), owner],
      );
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key) VALUES ($1,$2,'PC',$3)",
        [randomUUID(), owner, randomBytes(32)],
      );
      const add = (email: string) =>
        app.inject({
          method: "POST",
          url: "/api/team",
          headers,
          payload: { email, role: "viewer" },
        });

      const confirmed = `${randomUUID()}@example.test`;
      const unconfirmed = `${randomUUID()}@example.test`;
      const nobody = `${randomUUID()}@example.test`;
      await account(confirmed, true);
      const later = await account(unconfirmed, false);

      const answers = [];
      for (const email of [confirmed, unconfirmed, nobody]) {
        const answer = await add(email);
        answers.push({ status: answer.statusCode, body: answer.body });
      }
      assert.deepEqual(answers[1], answers[0]);
      assert.deepEqual(answers[2], answers[0]);
      assert.equal(answers[0]!.status, 200);

      // The owner's list shows the three the same way.
      const list = (
        await app.inject({ method: "GET", url: "/api/team", headers })
      ).json().members as Record<string, unknown>[];
      assert.equal(list.length, 3);
      const shape = (entry: Record<string, unknown>) => {
        const { id, email, addedAtMillis, ...rest } = entry;
        void id;
        void email;
        void addedAtMillis;
        return rest;
      };
      assert.deepEqual(shape(list[1]!), shape(list[0]!));
      assert.deepEqual(shape(list[2]!), shape(list[0]!));
      assert.equal(list[0]!.computers, 1);

      // Saving the same address again is a change, not a second entry, whichever kind it is.
      assert.equal((await add(nobody.toUpperCase())).statusCode, 200);
      assert.equal(
        (await app.inject({ method: "GET", url: "/api/team", headers })).json()
          .members.length,
        3,
      );

      // The unconfirmed account joins only once it is confirmed and signs in.
      const shares = async (helper: string) =>
        Number(
          (
            await pool.query(
              "SELECT count(*) FROM support_relationships WHERE helper_account_id=$1 AND revoked_at IS NULL",
              [helper],
            )
          ).rows[0].count,
        );
      assert.equal(await shares(later), 0);
      await pool.query("UPDATE accounts SET email_verified=true WHERE id=$1", [
        later,
      ]);
      const signedIn = await app.inject({
        method: "POST",
        url: "/api/login",
        headers: { origin },
        payload: { email: unconfirmed, password },
      });
      assert.equal(signedIn.statusCode, 200);
      assert.equal(await shares(later), 1);
      const after = (
        await app.inject({ method: "GET", url: "/api/team", headers })
      ).json().members as { email: string }[];
      assert.equal(after.length, 3);
      assert.equal(
        Number(
          (
            await pool.query(
              "SELECT count(*) FROM team_invites WHERE owner_account_id=$1",
              [owner],
            )
          ).rows[0].count,
        ),
        1,
      );

      // A saved place can be removed like a member.
      const place = (
        await app.inject({ method: "GET", url: "/api/team", headers })
      )
        .json()
        .members.find((entry: { email: string }) => entry.email === nobody);
      assert.ok(place);
      const removed = await app.inject({
        method: "POST",
        url: `/api/team/${place.id}/remove`,
        headers,
        payload: {},
      });
      assert.equal(removed.statusCode, 200);
      assert.equal(
        (await app.inject({ method: "GET", url: "/api/team", headers })).json()
          .members.length,
        2,
      );
    } finally {
      await app.close();
      for (const id of made)
        await pool.query("DELETE FROM accounts WHERE id=$1", [id]);
      await pool.end();
    }
  },
);

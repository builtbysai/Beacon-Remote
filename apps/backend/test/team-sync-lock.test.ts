import assert from "node:assert/strict";
import { randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { applyMigrations } from "../src/migrations.js";
import { syncTeam } from "../src/team.js";

// A reconcile that started before a member was removed must not put the member's share back after the removal.
// The test holds the owner's row as a removal would, starts a reconcile, removes the member, then lets go.
test(
  "team reconciles for one owner run one at a time, so a removal is not undone",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const [owner, member, machine, membership] = [
      randomUUID(),
      randomUUID(),
      randomUUID(),
      randomUUID(),
    ];
    const holder = await pool.connect();
    try {
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'x'),($3,$4,'x')",
        [owner, `${owner}@example.test`, member, `${member}@example.test`],
      );
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key) VALUES ($1,$2,'PC',$3)",
        [machine, owner, randomBytes(32)],
      );
      await pool.query(
        "INSERT INTO team_members(id,owner_account_id,member_account_id,role) VALUES ($1,$2,$3,'technician')",
        [membership, owner, member],
      );

      await holder.query("BEGIN");
      await holder.query("SELECT id FROM accounts WHERE id=$1 FOR UPDATE", [
        owner,
      ]);
      const racing = syncTeam(pool, owner);
      for (let i = 0; ; i++) {
        const waiting = await pool.query(
          "SELECT 1 FROM pg_stat_activity WHERE wait_event_type='Lock' AND query LIKE 'SELECT id FROM accounts WHERE id=$1 FOR UPDATE%'",
        );
        if (waiting.rowCount) break;
        assert.ok(i < 200, "the reconcile did not wait for the owner");
        await new Promise((resolve) => setTimeout(resolve, 25));
      }
      // The removal, as the team route makes it, while the reconcile waits.
      await holder.query(
        "UPDATE team_members SET removed_at=now() WHERE id=$1",
        [membership],
      );
      await syncTeam(holder, owner);
      await holder.query("COMMIT");
      await racing;

      const active = await pool.query(
        "SELECT 1 FROM support_relationships WHERE machine_id=$1 AND helper_account_id=$2 AND revoked_at IS NULL",
        [machine, member],
      );
      assert.equal(active.rowCount, 0);
    } finally {
      holder.release();
      await pool.query("DELETE FROM accounts WHERE id=ANY($1::uuid[])", [
        [owner, member],
      ]);
      await pool.end();
    }
  },
);

// Disconnect now, and uninstall and remove a computer (ADR 0039). Revoking (existing route) is the third action.
import type { FastifyInstance, FastifyRequest } from "fastify";
import type { Pool, PoolClient } from "pg";
import type { Push } from "./push.js";
import type { Tell } from "./account-notices.js";
import { z } from "zod";
import {
  POWER_ACTIONS,
  type PowerAction,
} from "../../../packages/protocol/src/index.js";
import {
  supportEndRequest,
  removalReceipt,
  receiptMessage,
  uninstallMessage,
} from "../../../packages/protocol/src/index.js";

const idParams = z.object({ id: z.uuid() });

export function registerDeviceRemoval(
  app: FastifyInstance,
  pool: Pool,
  owner: (request: FastifyRequest) => Promise<string | null>,
  sameOrigin: (request: FastifyRequest) => boolean,
  signedByMachine: (
    machineId: string,
    message: string,
    signature: string,
    leaving?: boolean | "receipt",
  ) => Promise<boolean>,
  wake: (machineId: string) => void,
  endMachineSessions: (machineId: string) => Promise<void>,
  endRelationshipSessions: (relationships: string[]) => Promise<void>,
  syncTeam: (pool: Pool, owner: string) => Promise<string[]>,
  tell: Tell,
  push: Push | null = null,
) {
  const limit = { config: { rateLimit: { max: 20, timeWindow: "1 minute" } } };

  // Ends every live session now. The computer stays enrolled and available for future authorised access.
  app.post("/api/machines/:id/disconnect", limit, async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = idParams.safeParse(request.params);
    if (!path.success)
      return reply.code(400).send({ error: "Invalid machine" });
    const mine = await pool.query(
      "SELECT 1 FROM machines WHERE id=$1 AND account_id=$2 AND revoked_at IS NULL",
      [path.data.id, account],
    );
    if (!mine.rowCount)
      return reply.code(404).send({ error: "Machine unavailable" });
    await endMachineSessions(path.data.id);
    await pool.query(
      "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,'machine.disconnected')",
      [account, path.data.id],
    );
    wake(path.data.id);
    return { ok: true };
  });

  // Wake-on-LAN (ADR 0042): another of the owner's online computers on the same network sends the magic packet. The
  // server cannot reach into a home network, so with no such neighbour there is nothing it can honestly do.
  app.post("/api/machines/:id/wake", limit, async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = idParams.safeParse(request.params);
    if (!path.success)
      return reply.code(400).send({ error: "Invalid machine" });
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      const target = await client.query<{
        macs: string[] | null;
        lan_key: string | null;
        public_ip_hash: string | null;
        online: boolean;
        push: boolean;
      }>(
        `SELECT macs,lan_key,public_ip_hash,COALESCE(last_seen_at>now()-interval '45 seconds',false) AS online,
           EXISTS (SELECT 1 FROM push_registrations p WHERE p.machine_id=machines.id) AS push
         FROM machines WHERE id=$1 AND account_id=$2 AND revoked_at IS NULL AND support_link_id IS NULL FOR UPDATE`,
        [path.data.id, account],
      );
      const row = target.rows[0];
      if (!row) {
        await client.query("ROLLBACK");
        return reply.code(404).send({ error: "Machine unavailable" });
      }
      if (row.online) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "Already online" });
      }
      const recent = await client.query(
        "SELECT 1 FROM wake_requests WHERE target_machine_id=$1 AND created_at>now()-interval '20 seconds'",
        [path.data.id],
      );
      if (recent.rowCount) {
        await client.query("ROLLBACK");
        return reply.code(429).send({ error: "Wake already requested" });
      }
      // A phone is woken through its push address, not by another computer on its network.
      if (push && row.push) {
        await client.query(
          "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,'machine.wake.requested')",
          [account, path.data.id],
        );
        await client.query("COMMIT");
        return (await push.wake(path.data.id))
          ? { ok: true, via: null }
          : reply.code(409).send({ error: "Could not reach it" });
      }
      const neighbour = row.macs?.length
        ? await client.query<{ id: string; name: string }>(
            `SELECT id,name FROM machines
             WHERE account_id=$1 AND id<>$2 AND revoked_at IS NULL AND support_link_id IS NULL
               AND lan_key=$3 AND public_ip_hash=$4 AND last_seen_at>now()-interval '45 seconds'
             ORDER BY last_seen_at DESC LIMIT 1`,
            [account, path.data.id, row.lan_key, row.public_ip_hash],
          )
        : null;
      const via = neighbour?.rows[0];
      if (!via) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "No computer on its network" });
      }
      for (const mac of row.macs!)
        await client.query(
          "INSERT INTO wake_requests(id,target_machine_id,via_machine_id,mac) VALUES (gen_random_uuid(),$1,$2,$3)",
          [path.data.id, via.id, mac],
        );
      await client.query(
        "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,'machine.wake.requested')",
        [account, path.data.id],
      );
      await client.query("COMMIT");
      wake(via.id);
      return { ok: true, via: via.name };
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
  });

  // Records one restart, or lock, sleep or sign-out (ADR 0102), for a computer its owner trusts with control (ADR 0043), delivered with its next heartbeat. The
  // computer checks its own setting again. `actor` is the person asking when that is not the owner (ADR 0083).
  const recordRestart = async (
    client: PoolClient,
    machine: string,
    account: string,
    actor: string | null,
    action: "restart" | PowerAction = "restart",
  ) => {
    const found = await client.query<{ host_instance_id: string | null }>(
      `SELECT m.host_instance_id FROM machines m JOIN machine_access a ON a.machine_id=m.id
       WHERE m.id=$1 AND m.account_id=$2 AND m.revoked_at IS NULL AND m.support_link_id IS NULL
         AND m.last_seen_at>now()-interval '45 seconds' AND a.mode='trusted' AND a.allow_control FOR UPDATE OF m`,
      [machine, account],
    );
    if (!found.rowCount)
      return { status: 409, error: "Not available" } as const;
    // One at a time, and nothing more while a restart counts down.
    const recent = await client.query(
      `SELECT 1 FROM machine_restarts WHERE machine_id=$1 AND created_at>now()-interval '2 minutes'
         AND (action='restart' OR delivered_at IS NULL)`,
      [machine],
    );
    if (recent.rowCount)
      return { status: 429, error: "Already requested" } as const;
    await client.query(
      "INSERT INTO machine_restarts(id,machine_id,by_helper,action) VALUES (gen_random_uuid(),$1,$2,$3)",
      [machine, actor !== null, action],
    );
    await client.query(
      "INSERT INTO audit_events(account_id,machine_id,action,actor_account_id) VALUES ($1,$2,$4,$3)",
      [account, machine, actor, `machine.${action}.requested`],
    );
    return {
      status: 200,
      hostInstanceId: found.rows[0]!.host_instance_id,
    } as const;
  };

  // Only the owner's own trusted-with-control policy permits it: a restart ends everything on the computer, and the
  // others end or stop what someone there is doing, so they need at least the authority of control.
  for (const action of ["restart", ...POWER_ACTIONS] as const)
    app.post(`/api/machines/:id/${action}`, limit, async (request, reply) => {
      if (!sameOrigin(request))
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      const path = idParams.safeParse(request.params);
      if (!path.success)
        return reply.code(400).send({ error: "Invalid machine" });
      const client = await pool.connect();
      try {
        await client.query("BEGIN");
        const done = await recordRestart(
          client,
          path.data.id,
          account,
          null,
          action,
        );
        if (done.status !== 200) {
          await client.query("ROLLBACK");
          return reply.code(done.status).send({ error: done.error });
        }
        await client.query("COMMIT");
        wake(path.data.id);
        return { ok: true, hostInstanceId: done.hostInstanceId };
      } catch (error) {
        await client.query("ROLLBACK");
        throw error;
      } finally {
        client.release();
      }
    });

  // A person the owner allowed to (ADR 0083), only from their own open connection and only while they drive.
  app.post("/api/sessions/:id/restart", limit, async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = idParams.safeParse(request.params);
    if (!path.success)
      return reply.code(400).send({ error: "Invalid session" });
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      const session = await client.query<{ machine_id: string; owner: string }>(
        `SELECT s.machine_id,m.account_id AS owner FROM view_sessions s
         JOIN support_relationships r ON r.id=s.relationship_id JOIN machines m ON m.id=s.machine_id
         WHERE s.id=$1 AND s.account_id=$2 AND s.status='active' AND s.expires_at>now()
           AND s.capability='desktop:control' AND s.driving
           AND r.helper_account_id=$2 AND r.machine_id=s.machine_id AND r.capability='desktop:control'
           AND r.may_restart AND r.revoked_at IS NULL AND r.expires_at>now()`,
        [path.data.id, account],
      );
      const asked = session.rows[0];
      if (!asked) {
        await client.query("ROLLBACK");
        return reply.code(403).send({ error: "Restart not allowed" });
      }
      const done = await recordRestart(
        client,
        asked.machine_id,
        asked.owner,
        account,
      );
      if (done.status !== 200) {
        await client.query("ROLLBACK");
        return reply.code(done.status).send({ error: done.error });
      }
      await client.query("COMMIT");
      wake(asked.machine_id);
      return { ok: true };
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
  });

  // Revokes the computer now (it can no longer start or join anything) and leaves one bounded instruction for its own
  // agent to remove itself if it ever reconnects. Nothing can reach into an unreachable computer.
  app.post("/api/machines/:id/uninstall", limit, async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = idParams.safeParse(request.params);
    if (!path.success)
      return reply.code(400).send({ error: "Invalid machine" });
    const result = await pool.query<{ online: boolean; name: string }>(
      `UPDATE machines SET revoked_at=COALESCE(revoked_at,now()),
         uninstall_requested_at=COALESCE(uninstall_requested_at,now())
       WHERE id=$1 AND account_id=$2 AND support_link_id IS NULL AND uninstalled_at IS NULL
       RETURNING name,(last_seen_at>now()-interval '45 seconds') AS online`,
      [path.data.id, account],
    );
    if (!result.rowCount)
      return reply.code(404).send({ error: "Machine unavailable" });
    await pool.query(
      "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,'machine.uninstall.requested')",
      [account, path.data.id],
    );
    await endMachineSessions(path.data.id);
    wake(path.data.id);
    await endRelationshipSessions(await syncTeam(pool, account));
    return { ok: true, online: result.rows[0]!.online === true };
  });

  // Only a receipt for this pairing and this order can advance owner removal.
  app.post("/api/agent/removal-receipt", limit, async (request, reply) => {
    const parsed = removalReceipt.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid request" });
    const r = parsed.data;
    if (
      Math.abs(Date.now() - r.timestamp) > 120_000 ||
      !(await signedByMachine(
        r.machineId,
        receiptMessage(r),
        r.signature,
        "receipt",
      ))
    )
      return reply.code(401).send({ error: "Rejected" });
    const result = await pool.query<{
      account_id: string;
      name: string;
      challenge: string | null;
      notice_id: string | null;
    }>(
      `WITH target AS (
        SELECT id,removal_stage,removal_challenge,removal_deadline FROM machines WHERE id=$1 AND revoked_at IS NOT NULL
        AND support_link_id IS NULL AND floor(extract(epoch FROM uninstall_requested_at)*1000)=$2
        AND (uninstalled_at IS NULL OR removal_stage='verified') FOR UPDATE
      ), advanced AS (
        UPDATE machines m SET removal_stage=$3,
          removal_challenge=CASE WHEN $3='finalizing' THEN gen_random_uuid() ELSE t.removal_challenge END,
          removal_deadline=CASE WHEN $3='finalizing' THEN now()+interval '120 seconds' ELSE t.removal_deadline END,
          uninstalled_at=CASE WHEN $3='verified' THEN now() ELSE NULL END
        FROM target t WHERE m.id=t.id AND (
          (t.removal_stage IS NULL AND $3='incomplete') OR
          (t.removal_stage='incomplete' AND $3='finalizing') OR
          (t.removal_stage='finalizing' AND $3='finalizing' AND t.removal_deadline<=now()) OR
          (t.removal_stage='finalizing' AND $3='verified' AND t.removal_challenge=$4::uuid AND t.removal_deadline>now()))
        RETURNING m.id,m.account_id,m.name,m.removal_challenge
      ), logged AS (
        INSERT INTO audit_events(account_id,machine_id,action)
        SELECT account_id,id,CASE WHEN $3='verified' THEN 'machine.uninstalled' ELSE 'machine.removal.' || $3 END FROM advanced
      ), notice AS (
        INSERT INTO account_notices(id,account_id,kind,detail)
        SELECT gen_random_uuid(),account_id,'computer-removed',
          ARRAY[left(regexp_replace(name,'[[:cntrl:]]','','g'),200),'Device reported successful removal.']
        FROM advanced WHERE $3='verified' RETURNING id
      )
      SELECT m.account_id,m.name,(SELECT id FROM notice) AS notice_id,
        CASE WHEN $3='finalizing' THEN coalesce(a.removal_challenge,t.removal_challenge) END AS challenge
      FROM target t JOIN machines m ON m.id=t.id
      LEFT JOIN advanced a ON a.id=t.id WHERE a.id IS NOT NULL
        OR (t.removal_stage=$3 AND ($3<>'verified' OR t.removal_challenge=$4::uuid))
        OR (t.removal_stage='finalizing' AND $3='incomplete')`,
      [r.machineId, r.requestedAt, r.stage, r.nonce],
    );
    const row = result.rows[0];
    if (!row) return reply.code(409).send({ error: "Order or stage mismatch" });
    if (row.notice_id)
      await tell(
        row.account_id,
        "computer-removed",
        [row.name, "Device reported successful removal."],
        undefined,
        row.notice_id,
      );
    return { ok: true, challenge: row.challenge };
  });

  // Legacy agents can call this before deleting anything. Keep owner orders pending.
  app.post(
    "/api/agent/uninstall-done",
    { config: { rateLimit: { max: 10, timeWindow: "1 minute" } } },
    async (request, reply) => {
      const body = supportEndRequest.safeParse(request.body);
      if (!body.success)
        return reply.code(400).send({ error: "Invalid request" });
      if (Math.abs(Date.now() - body.data.timestamp) > 30_000)
        return reply.code(401).send({ error: "Rejected" });
      if (
        !(await signedByMachine(
          body.data.machineId,
          uninstallMessage(
            body.data.machineId,
            body.data.timestamp,
            body.data.nonce,
          ),
          body.data.signature,
          true,
        ))
      )
        return reply.code(401).send({ error: "Rejected" });
      const id = body.data.machineId;
      const done = await pool.query<{
        account_id: string;
        name: string;
        left: boolean;
        support: boolean;
      }>(
        `UPDATE machines m SET uninstalled_at=now(),revoked_at=COALESCE(m.revoked_at,now())
         FROM (SELECT id,revoked_at IS NULL AS left,support_link_id FROM machines WHERE id=$1 FOR UPDATE) was
         WHERE m.id=was.id AND m.uninstall_requested_at IS NULL AND m.uninstalled_at IS NULL RETURNING m.account_id,m.name,was.left,was.support_link_id IS NOT NULL AS support`,
        [id],
      );
      const gone = done.rows[0];
      if (!gone) return { ok: true };
      await pool.query(
        "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,'machine.uninstalled')",
        [gone.account_id, id],
      );
      if (gone.left) {
        await endMachineSessions(id);
        await endRelationshipSessions(await syncTeam(pool, gone.account_id));
        if (!gone.support)
          void tell(gone.account_id, "computer-removed", [gone.name]);
      }
      return { ok: true };
    },
  );
}

// ADR 0078: the browsers of an account and their approvals. The computer decides whom it lets in; this only carries what
// approved browsers signed and what the owner removed. Nothing here can make an approval.
import { createHash, randomUUID } from "node:crypto";
import type { FastifyInstance, FastifyRequest } from "fastify";
import type { Pool, PoolClient } from "pg";
import { z } from "zod";
import {
  approvalBytes,
  hostViewersMessage,
  hostViewersProof,
  signinViewersMessage,
  signinViewersProof,
  viewerApprovalWire,
  viewerKeyWire,
} from "../../../packages/protocol/src/index.js";
import type { Tell } from "./account-notices.js";
import { machinePolling } from "./machine-polling.js";
import { consumeSigninNonce, signinValidSignature } from "./signin-shared.js";

const MAX_BROWSERS = 32;
const MAX_REMOVED = 1000;
const digest = (value: string) =>
  createHash("sha256").update(value).digest("hex");
const register = z.strictObject({
  viewerKey: viewerKeyWire,
  label: z.string().trim().min(1).max(80),
});
const approvals = z.strictObject({
  approvals: z
    .array(viewerApprovalWire.extend({ machineId: z.uuid() }))
    .min(1)
    .max(64),
});
/** Browsers of people who may answer administrator prompts on machine $1 now (ADR 0097). */
const peoplesBrowsers = `support_relationships r JOIN viewer_browsers v ON v.account_id=r.helper_account_id AND v.removed_at IS NULL
  WHERE r.machine_id=$1 AND r.may_admin AND r.revoked_at IS NULL AND r.expires_at>now()
    AND r.team_member_id IS NULL AND r.capability='desktop:control' AND r.tools IS NULL`;
const limit = (max: number) => ({
  config: { rateLimit: { max, timeWindow: "1 minute" } },
});

export function registerViewerBrowsers(
  app: FastifyInstance,
  pool: Pool,
  owner: (request: FastifyRequest) => Promise<string | null>,
  sameOrigin: (request: FastifyRequest) => boolean,
  stopLeases: (ids: string[]) => Promise<void>,
  tell: Tell,
  personAdministrator: boolean,
) {
  async function transaction<T>(work: (client: PoolClient) => Promise<T>) {
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      const result = await work(client);
      await client.query("COMMIT");
      return result;
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
  }

  // The browser says which key it uses. A removed key stays removed: the browser has to make a new one.
  app.put("/api/browsers/this", limit(30), async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const parsed = register.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid browser" });
    const { viewerKey, label } = parsed.data;
    const outcome = await transaction(async (client) => {
      await client.query("SELECT id FROM accounts WHERE id=$1 FOR UPDATE", [
        account,
      ]);
      const known = (
        await client.query<{ removed: boolean }>(
          "SELECT removed_at IS NOT NULL AS removed FROM viewer_browsers WHERE account_id=$1 AND viewer_key=$2",
          [account, viewerKey],
        )
      ).rows[0];
      if (known?.removed) return "removed" as const;
      if (!known) {
        const count = await client.query<{ n: number }>(
          "SELECT count(*)::int AS n FROM viewer_browsers WHERE account_id=$1 AND removed_at IS NULL",
          [account],
        );
        if (count.rows[0]!.n >= MAX_BROWSERS) return "full" as const;
      }
      await client.query(
        `INSERT INTO viewer_browsers(id,account_id,viewer_key,label) VALUES ($1,$2,$3,$4)
         ON CONFLICT (account_id,viewer_key) DO UPDATE SET last_used_at=now(),label=$4`,
        [randomUUID(), account, viewerKey, label],
      );
      await client.query(
        "UPDATE browser_sessions SET viewer_key=$2 WHERE token_hash=$1",
        [digest(request.cookies.remote_session ?? ""), viewerKey],
      );
      if (!known)
        await client.query(
          "INSERT INTO audit_events(account_id,action) VALUES ($1,'browser.added')",
          [account],
        );
      return known ? ("ok" as const) : ("new" as const);
    });
    if (outcome === "removed")
      return reply.code(410).send({ error: "This browser was removed" });
    if (outcome === "full")
      return reply
        .code(409)
        .send({ error: "Too many browsers; remove one first" });
    if (outcome === "new") {
      // Said once, and only where another browser is approved already: the first one is approved at the computer.
      const others = await pool.query(
        `SELECT 1 FROM machines m JOIN signin_endpoints e ON e.machine_id=m.id
         WHERE m.account_id=$1 AND m.revoked_at IS NULL AND m.support_link_id IS NULL AND e.enabled
           AND cardinality(e.approved_viewers)>0 LIMIT 1`,
        [account],
      );
      if (others.rowCount) void tell(account, "browser-waiting", [label]);
    }
    return { ok: true };
  });

  app.get("/api/browsers", limit(60), async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const browsers = await pool.query(
      `SELECT id,viewer_key AS "viewerKey",label,created_at AS "createdAt",last_used_at AS "lastUsedAt"
       FROM viewer_browsers WHERE account_id=$1 AND removed_at IS NULL ORDER BY last_used_at DESC,id`,
      [account],
    );
    // The binding lets the approving browser check the service's key against the computer it knows (ADR 0061), so a
    // hostile server cannot have it sign for a service of its own.
    const machines = await pool.query<{
      id: string;
      name: string;
      identity: Buffer;
      public_key: Buffer;
      binding_timestamp: string;
      binding_nonce: string;
      binding_signature: string;
      approved: string[];
    }>(
      `SELECT m.id,m.name,m.public_key AS identity,e.public_key,e.binding_timestamp,e.binding_nonce,e.binding_signature,
         COALESCE(e.approved_viewers,'{}') AS approved
       FROM machines m JOIN signin_endpoints e ON e.machine_id=m.id
       WHERE m.account_id=$1 AND m.revoked_at IS NULL AND m.support_link_id IS NULL AND e.enabled
         AND e.binding_timestamp IS NOT NULL AND e.binding_nonce IS NOT NULL AND e.binding_signature IS NOT NULL
       ORDER BY m.name,m.id`,
      [account],
    );
    // Somebody else's computers this person may administer (ADR 0097): only which of their own browsers it approved.
    const shared = personAdministrator
      ? await pool.query<{ id: string; approved: string[] }>(
          `SELECT m.id,ARRAY(SELECT v.viewer_key FROM viewer_browsers v WHERE v.account_id=$1 AND v.removed_at IS NULL
             AND v.viewer_key=ANY(COALESCE(e.person_viewers,'{}'))) AS approved
           FROM support_relationships r JOIN machines m ON m.id=r.machine_id JOIN signin_endpoints e ON e.machine_id=m.id
           WHERE r.helper_account_id=$1 AND r.may_admin AND r.revoked_at IS NULL AND r.expires_at>now()
             AND r.team_member_id IS NULL AND r.capability='desktop:control' AND r.tools IS NULL
             AND m.revoked_at IS NULL AND m.support_link_id IS NULL AND e.enabled`,
          [account],
        )
      : { rows: [] };
    reply.header("Cache-Control", "no-store");
    return {
      browsers: browsers.rows,
      shared: shared.rows,
      machines: machines.rows.map((row) => ({
        id: row.id,
        name: row.name,
        identityKey: row.identity.toString("base64url"),
        binding: {
          publicKey: row.public_key.toString("base64"),
          timestamp: Number(row.binding_timestamp),
          nonce: row.binding_nonce,
          signature: row.binding_signature,
        },
        approved: row.approved,
      })),
    };
  });

  app.post("/api/browsers/approvals", limit(20), async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const parsed = approvals.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid approval" });
    const accepted = await transaction(async (client) => {
      for (const approval of parsed.data.approvals) {
        const endpoint = (
          await client.query<{ public_key: Buffer }>(
            `SELECT e.public_key FROM machines m JOIN signin_endpoints e ON e.machine_id=m.id
             WHERE m.id=$1 AND m.account_id=$2 AND m.revoked_at IS NULL AND e.enabled FOR UPDATE OF m`,
            [approval.machineId, account],
          )
        ).rows[0];
        const known = await client.query(
          "SELECT 1 FROM viewer_browsers WHERE account_id=$1 AND viewer_key=ANY($2::text[]) AND removed_at IS NULL",
          [account, [approval.viewerKey, approval.approverKey]],
        );
        if (
          !endpoint ||
          approval.viewerKey === approval.approverKey ||
          known.rowCount !== 2
        )
          return false;
        const endpointKey = endpoint.public_key.toString("base64url");
        // The computer checks this itself; here it only keeps nonsense out and tells the person at once.
        if (
          !signinValidSignature(
            Buffer.from(approval.approverKey, "base64url"),
            Buffer.from(
              approvalBytes({
                endpointKey,
                viewerKey: approval.viewerKey,
                issuedAtMs: approval.issuedAtMs,
              }),
            ).toString(),
            approval.signature,
          )
        )
          return false;
        await client.query(
          `INSERT INTO viewer_approvals(machine_id,endpoint_key,viewer_key,approver_key,issued_at_ms,signature)
           VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (machine_id,endpoint_key,viewer_key)
           DO UPDATE SET approver_key=$4,issued_at_ms=$5,signature=$6`,
          [
            approval.machineId,
            endpointKey,
            approval.viewerKey,
            approval.approverKey,
            approval.issuedAtMs,
            approval.signature,
          ],
        );
        await client.query(
          "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,'browser.approved')",
          [account, approval.machineId],
        );
      }
      return true;
    });
    if (!accepted) return reply.code(400).send({ error: "Invalid approval" });
    // One email for each browser, however many computers it was approved on.
    const approved = await pool.query<{ label: string; computers: string[] }>(
      `SELECT v.label,array_agg(m.name ORDER BY m.name) AS computers
       FROM unnest($2::text[],$3::uuid[]) AS a(viewer_key,machine_id)
       JOIN viewer_browsers v ON v.account_id=$1 AND v.viewer_key=a.viewer_key
       JOIN machines m ON m.id=a.machine_id AND m.account_id=$1 GROUP BY v.id,v.label`,
      [
        account,
        parsed.data.approvals.map((approval) => approval.viewerKey),
        parsed.data.approvals.map((approval) => approval.machineId),
      ],
    );
    for (const { label, computers } of approved.rows)
      void tell(
        account,
        "browser-approved",
        [`New browser: ${label}`, `Computers: ${computers.join(", ")}`],
        request,
      );
    return { ok: true };
  });

  // Signs that browser out, ends its connections, and has every computer drop its key.
  app.delete("/api/browsers/:id", limit(20), async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const params = z.object({ id: z.uuid() }).safeParse(request.params);
    if (!params.success)
      return reply.code(404).send({ error: "Browser not found" });
    const ended = await transaction(async (client) => {
      const removed = (
        await client.query<{ viewer_key: string }>(
          "UPDATE viewer_browsers SET removed_at=now() WHERE id=$1 AND account_id=$2 AND removed_at IS NULL RETURNING viewer_key",
          [params.data.id, account],
        )
      ).rows[0];
      if (!removed) return null;
      await client.query(
        "DELETE FROM viewer_approvals a USING machines m WHERE m.id=a.machine_id AND m.account_id=$1 AND $2 IN (a.viewer_key,a.approver_key)",
        [account, removed.viewer_key],
      );
      const leases = await client.query<{ id: string }>(
        `UPDATE signin_leases s SET ended_at=now(),ended_reason='invalidated',handoff_expires_at=NULL
         FROM browser_sessions b WHERE b.token_hash=s.browser_token_hash AND b.account_id=$1 AND b.viewer_key=$2
           AND s.ended_at IS NULL RETURNING s.id`,
        [account, removed.viewer_key],
      );
      await client.query(
        "DELETE FROM browser_sessions WHERE account_id=$1 AND viewer_key=$2",
        [account, removed.viewer_key],
      );
      await client.query(
        "INSERT INTO audit_events(account_id,action) VALUES ($1,'browser.removed')",
        [account],
      );
      return leases.rows.map((row) => row.id);
    });
    if (!ended) return reply.code(404).send({ error: "Browser not found" });
    await stopLeases(ended);
    return { ok: true };
  });

  // The sign-in service: what this computer allows now, for what it should drop or may add.
  app.post("/api/signin/viewers", machinePolling, async (request, reply) => {
    const parsed = signinViewersProof.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid proof" });
    const proof = parsed.data;
    if (Math.abs(Date.now() - proof.timestamp) > 30_000)
      return reply.code(401).send({ error: "Proof rejected" });
    const result = await transaction(async (client) => {
      const endpoint = (
        await client.query<{ public_key: Buffer; account_id: string }>(
          `SELECT e.public_key,m.account_id FROM machines m JOIN signin_endpoints e ON e.machine_id=m.id
           WHERE m.id=$1 AND m.revoked_at IS NULL AND m.support_link_id IS NULL AND e.enabled FOR UPDATE OF m,e`,
          [proof.machineId],
        )
      ).rows[0];
      if (
        !endpoint ||
        !signinValidSignature(
          endpoint.public_key,
          signinViewersMessage(proof),
          proof.signature,
        )
      )
        return 401;
      if (!(await consumeSigninNonce(client, proof.machineId, proof.nonce)))
        return 409;
      await client.query(
        "UPDATE signin_endpoints SET approved_viewers=$2,person_viewers=$3 WHERE machine_id=$1",
        [proof.machineId, proof.approved, proof.people ?? []],
      );
      const allowed =
        proof.people?.length && personAdministrator
          ? (
              await client.query<{ viewer_key: string }>(
                `SELECT v.viewer_key FROM ${peoplesBrowsers} AND v.viewer_key=ANY($2::text[])`,
                [proof.machineId, proof.people],
              )
            ).rows.map((row) => row.viewer_key)
          : [];
      const waiting = await client.query(
        `SELECT a.viewer_key AS "viewerKey",a.approver_key AS "approverKey",a.issued_at_ms::float8 AS "issuedAtMs",a.signature
         FROM viewer_approvals a WHERE a.machine_id=$1 AND a.endpoint_key=$2 AND NOT (a.viewer_key=ANY($3::text[]))
         ORDER BY a.issued_at_ms LIMIT ${MAX_BROWSERS}`,
        [
          proof.machineId,
          endpoint.public_key.toString("base64url"),
          proof.approved,
        ],
      );
      const removed = await client.query<{ viewer_key: string }>(
        `SELECT viewer_key FROM viewer_browsers WHERE account_id=$1 AND removed_at IS NOT NULL
         ORDER BY removed_at DESC LIMIT ${MAX_REMOVED}`,
        [endpoint.account_id],
      );
      return {
        approvals: waiting.rows,
        removed: removed.rows.map((row) => row.viewer_key),
        ...(proof.people && {
          peopleRemoved: proof.people.filter((key) => !allowed.includes(key)),
        }),
      };
    });
    if (typeof result === "number")
      return reply.code(result).send({ error: "Proof rejected" });
    reply.header("Cache-Control", "no-store");
    return result;
  });

  // The signed-in host, for approving on the computer itself. The person compares the code made from the key there.
  app.post("/api/agent/browsers", machinePolling, async (request, reply) => {
    const parsed = hostViewersProof.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid proof" });
    const proof = parsed.data;
    if (Math.abs(Date.now() - proof.timestamp) > 30_000)
      return reply.code(401).send({ error: "Proof rejected" });
    const result = await transaction(async (client) => {
      const machine = (
        await client.query<{ public_key: Buffer; account_id: string }>(
          "SELECT public_key,account_id FROM machines WHERE id=$1 AND revoked_at IS NULL AND support_link_id IS NULL FOR NO KEY UPDATE",
          [proof.machineId],
        )
      ).rows[0];
      if (
        !machine ||
        !signinValidSignature(
          machine.public_key,
          hostViewersMessage(proof),
          proof.signature,
        )
      )
        return 401;
      if (!(await consumeSigninNonce(client, proof.machineId, proof.nonce)))
        return 409;
      const browsers = await client.query(
        `SELECT viewer_key AS "viewerKey",label,
                viewer_key=ANY(COALESCE((SELECT approved_viewers FROM signin_endpoints WHERE machine_id=$2),'{}')) AS approved
         FROM viewer_browsers
         WHERE account_id=$1 AND removed_at IS NULL ORDER BY last_used_at DESC LIMIT ${MAX_BROWSERS}`,
        [machine.account_id, proof.machineId],
      );
      const people = personAdministrator
        ? await client.query(
            `SELECT v.viewer_key AS "viewerKey",(SELECT email FROM accounts WHERE id=r.helper_account_id)||' · '||v.label AS label,
                    v.viewer_key=ANY(COALESCE((SELECT person_viewers FROM signin_endpoints WHERE machine_id=$1),'{}')) AS approved
             FROM ${peoplesBrowsers} ORDER BY v.last_used_at DESC LIMIT ${MAX_BROWSERS}`,
            [proof.machineId],
          )
        : { rows: [] };
      return { browsers: browsers.rows, people: people.rows };
    });
    if (typeof result === "number")
      return reply.code(result).send({ error: "Proof rejected" });
    reply.header("Cache-Control", "no-store");
    return result;
  });
}

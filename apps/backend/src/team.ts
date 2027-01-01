// Teams (ADR 0037): the owner names accounts that may help with all of their computers, or one group of them.
import type { FastifyInstance, FastifyRequest } from "fastify";
import type { Fresh } from "./fresh.js";
import type { Tell } from "./account-notices.js";
import { Pool, type PoolClient } from "pg";
import { z } from "zod";
import {
  personTool,
  personTools,
} from "../../../packages/protocol/src/session-permissions.js";

export const MAX_TEAM_MEMBERS = 15;
// Team shares carry no expiry of their own; they last until the member or the computer leaves the team's scope.
const NO_EXPIRY = "9999-12-31T00:00:00Z";

const role = z.enum(["viewer", "technician"]);
const memberBody = z
  .object({
    email: z.email().max(254),
    role,
    group: z.string().trim().min(1).max(40).nullable().optional(),
    tools: z.array(personTool).max(7).nullable().optional(),
    mayRestart: z.boolean().default(false),
  })
  .strict();
const memberParams = z.object({ id: z.uuid() });

/**
 * Makes the owner's support relationships match their team: one active share per member and computer in scope,
 * with the member's role as its capability. Shares that no longer match (member removed, computer moved out of
 * the group, role changed, computer revoked) are revoked; a share the owner made by hand is left alone.
 * Returns the shares revoked, so sessions that relied on them can be ended.
 */
export async function syncTeam(
  db: Pool | PoolClient,
  owner: string,
): Promise<string[]> {
  // One reconcile per owner at a time, so one that read the team before a removal cannot put a share back after it.
  if (db instanceof Pool) {
    const own = await db.connect();
    try {
      await own.query("BEGIN");
      const revoked = await syncTeam(own, owner);
      await own.query("COMMIT");
      return revoked;
    } catch (error) {
      await own.query("ROLLBACK").catch(() => undefined);
      throw error;
    } finally {
      own.release();
    }
  }
  const client = db;
  await client.query("SELECT id FROM accounts WHERE id=$1 FOR UPDATE", [owner]);
  const revoked = await client.query<{ id: string }>(
    `UPDATE support_relationships r SET revoked_at=now()
     WHERE r.team_member_id IS NOT NULL AND r.revoked_at IS NULL
       AND r.machine_id IN (SELECT id FROM machines WHERE account_id=$1)
       AND NOT EXISTS (
         SELECT 1 FROM team_members t JOIN machines m ON m.id=r.machine_id
         WHERE t.id=r.team_member_id AND t.removed_at IS NULL AND m.revoked_at IS NULL
           AND (t.group_name IS NULL OR m.group_name=t.group_name)
           AND r.tools IS NOT DISTINCT FROM t.tools
           AND r.may_restart = t.may_restart
           AND r.capability = CASE t.role WHEN 'technician' THEN 'desktop:control' ELSE 'desktop:view' END)
     RETURNING r.id`,
    [owner],
  );
  await client.query(
    `INSERT INTO support_relationships(id,machine_id,helper_account_id,capability,expires_at,team_member_id,tools,may_restart)
     SELECT gen_random_uuid(), m.id, t.member_account_id,
            CASE t.role WHEN 'technician' THEN 'desktop:control' ELSE 'desktop:view' END, $2::timestamptz, t.id, t.tools, t.may_restart
     FROM team_members t
     JOIN machines m ON m.account_id=t.owner_account_id AND m.revoked_at IS NULL AND m.support_link_id IS NULL
          AND (t.group_name IS NULL OR m.group_name=t.group_name)
     WHERE t.owner_account_id=$1 AND t.removed_at IS NULL
     ON CONFLICT (machine_id, helper_account_id) WHERE revoked_at IS NULL DO NOTHING`,
    [owner, NO_EXPIRY],
  );
  return revoked.rows.map((row) => row.id);
}

/**
 * Turns the team places saved for an account's address into memberships, once that address has a confirmed account.
 * Called when the account signs in. One owner at a time, taking the owner's row first as team changes do.
 * Returns the shares revoked, so sessions that relied on them can be ended.
 */
export async function claimTeamInvites(
  pool: Pool,
  accountId: string,
): Promise<string[]> {
  const waiting = await pool.query<{ owner_account_id: string }>(
    `SELECT DISTINCT i.owner_account_id FROM team_invites i JOIN accounts a ON lower(a.email)=lower(i.email)
     WHERE a.id=$1 AND a.email_verified AND a.guest_expires_at IS NULL AND i.owner_account_id<>a.id`,
    [accountId],
  );
  const revoked: string[] = [];
  for (const { owner_account_id: owner } of waiting.rows) {
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      await client.query("SELECT id FROM accounts WHERE id=$1 FOR UPDATE", [
        owner,
      ]);
      const places = await client.query<{
        id: string;
        role: string;
        group_name: string | null;
        tools: string[] | null;
        may_restart: boolean;
      }>(
        `DELETE FROM team_invites i USING accounts a
         WHERE i.owner_account_id=$1 AND a.id=$2 AND lower(i.email)=lower(a.email)
           AND a.email_verified AND a.guest_expires_at IS NULL
         RETURNING i.id,i.role,i.group_name,i.tools,i.may_restart`,
        [owner, accountId],
      );
      for (const place of places.rows)
        await client.query(
          `INSERT INTO team_members(id,owner_account_id,member_account_id,role,group_name,tools,may_restart)
           VALUES (gen_random_uuid(),$1,$2,$3,$4,$5,$6)
           ON CONFLICT (owner_account_id, member_account_id) WHERE removed_at IS NULL DO NOTHING`,
          [
            owner,
            accountId,
            place.role,
            place.group_name,
            place.tools,
            place.may_restart,
          ],
        );
      if (places.rowCount) {
        revoked.push(...(await syncTeam(client, owner)));
        await client.query(
          "INSERT INTO audit_events(account_id,action) VALUES ($1,'team.member.joined')",
          [owner],
        );
      }
      await client.query("COMMIT");
    } catch (error) {
      await client.query("ROLLBACK").catch(() => undefined);
      throw error;
    } finally {
      client.release();
    }
  }
  return revoked;
}

export function registerTeam(
  app: FastifyInstance,
  pool: Pool,
  owner: (request: FastifyRequest) => Promise<string | null>,
  sameOrigin: (request: FastifyRequest) => boolean,
  // Ends sessions that relied on revoked shares now, not at their next renewal.
  endRelationshipSessions: (relationships: string[]) => Promise<void>,
  tell: Tell,
  // Adding or changing a member is lasting access to every computer, so it needs a recent sign-in; removing does not.
  fresh: Fresh,
) {
  const limit = { config: { rateLimit: { max: 20, timeWindow: "1 minute" } } };

  app.get("/api/team", async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    // Members and places saved for addresses without a confirmed account look the same here, so the list does not
    // tell the owner which addresses have accounts. Computers counts those in the member's scope.
    const result = await pool.query(
      `WITH entries AS (
         SELECT t.id,a.email,t.role,t.tools,t.may_restart,t.group_name,t.created_at
         FROM team_members t JOIN accounts a ON a.id=t.member_account_id
         WHERE t.owner_account_id=$1 AND t.removed_at IS NULL
         UNION ALL
         SELECT i.id,i.email,i.role,i.tools,i.may_restart,i.group_name,i.created_at
         FROM team_invites i WHERE i.owner_account_id=$1
       )
       SELECT e.id,e.email,e.role,e.tools,e.may_restart AS "mayRestart",e.group_name AS "group",
              (extract(epoch FROM e.created_at)*1000)::bigint AS "addedAtMillis",
              (SELECT count(*)::int FROM machines m
                WHERE m.account_id=$1 AND m.revoked_at IS NULL AND m.support_link_id IS NULL
                  AND (e.group_name IS NULL OR m.group_name=e.group_name)) AS computers
       FROM entries e ORDER BY e.created_at, e.id`,
      [account],
    );
    return {
      members: result.rows.map((row) => ({
        ...row,
        addedAtMillis: Number(row.addedAtMillis),
      })),
    };
  });

  // Adds a member, or changes the role or group of an existing one.
  app.post("/api/team", limit, async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const body = memberBody.safeParse(request.body);
    if (!body.success)
      return reply.code(400).send({ error: "Invalid team member" });
    if (!(await fresh(request)))
      return reply.code(403).send({ error: "Sign in again first" });
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      // Serialises this owner's team changes with each other.
      await client.query("SELECT id FROM accounts WHERE id=$1 FOR UPDATE", [
        account,
      ]);
      const email = body.data.email.toLowerCase();
      const self = await client.query(
        "SELECT 1 FROM accounts WHERE id=$1 AND lower(email)=$2",
        [account, email],
      );
      if (self.rowCount) {
        await client.query("ROLLBACK");
        return reply.code(400).send({ error: "That is your own account" });
      }
      // Only a confirmed, non-guest account can join a team now: an unconfirmed address may have been
      // pre-registered by someone else, and membership would survive the real owner confirming it. Any other
      // address gets a saved place that becomes a membership when it signs in to a confirmed account. Both answer
      // the same, so adding someone does not tell the owner whether that address has an account.
      const person = await client.query<{ id: string }>(
        "SELECT id FROM accounts WHERE lower(email)=$1 AND email_verified AND guest_expires_at IS NULL",
        [email],
      );
      const group = body.data.group ?? null;
      const tools = personTools(body.data.tools);
      // Only someone who may control the computer can be allowed to restart it.
      const mayRestart =
        body.data.mayRestart && body.data.role === "technician";
      const member = person.rows[0]?.id ?? null;
      const existing = member
        ? await client.query<{ id: string }>(
            "SELECT id FROM team_members WHERE owner_account_id=$1 AND member_account_id=$2 AND removed_at IS NULL",
            [account, member],
          )
        : await client.query<{ id: string }>(
            "SELECT id FROM team_invites WHERE owner_account_id=$1 AND lower(email)=$2",
            [account, email],
          );
      // A place saved before the account was confirmed is replaced by the membership, and counts as a change.
      const replaced = member
        ? (
            await client.query(
              "DELETE FROM team_invites WHERE owner_account_id=$1 AND lower(email)=$2",
              [account, email],
            )
          ).rowCount
        : 0;
      const changed = Boolean(existing.rowCount || replaced);
      if (existing.rowCount) {
        await client.query(
          `UPDATE ${member ? "team_members" : "team_invites"} SET role=$2,group_name=$3,tools=$4,may_restart=$5 WHERE id=$1`,
          [existing.rows[0]!.id, body.data.role, group, tools, mayRestart],
        );
      } else {
        const count = await client.query(
          `SELECT (SELECT count(*) FROM team_members WHERE owner_account_id=$1 AND removed_at IS NULL)
                + (SELECT count(*) FROM team_invites WHERE owner_account_id=$1) AS n`,
          [account],
        );
        if (Number(count.rows[0].n) >= MAX_TEAM_MEMBERS) {
          await client.query("ROLLBACK");
          return reply.code(409).send({ error: "Too many team members" });
        }
        if (member)
          await client.query(
            "INSERT INTO team_members(id,owner_account_id,member_account_id,role,group_name,tools,may_restart) VALUES (gen_random_uuid(),$1,$2,$3,$4,$5,$6)",
            [account, member, body.data.role, group, tools, mayRestart],
          );
        else
          await client.query(
            "INSERT INTO team_invites(id,owner_account_id,email,role,group_name,tools,may_restart) VALUES (gen_random_uuid(),$1,$2,$3,$4,$5,$6)",
            [account, email, body.data.role, group, tools, mayRestart],
          );
      }
      const revoked = await syncTeam(client, account);
      await client.query(
        "INSERT INTO audit_events(account_id,action) VALUES ($1,$2)",
        [account, changed ? "team.member.changed" : "team.member.added"],
      );
      await client.query("COMMIT");
      await endRelationshipSessions(revoked);
      if (!changed)
        void tell(
          account,
          "helper-added",
          [
            body.data.email,
            `Can ${body.data.role === "technician" ? "see and control" : "see"} ${group ? `the computers in “${group}”` : "all your computers"}`,
          ],
          request,
        );
      return { ok: true };
    } catch {
      await client.query("ROLLBACK");
      return reply.code(409).send({ error: "Team change rejected" });
    } finally {
      client.release();
    }
  });

  app.post("/api/team/:id/remove", limit, async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = memberParams.safeParse(request.params);
    if (!path.success)
      return reply.code(400).send({ error: "Invalid team member" });
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      const removed = await client.query(
        "UPDATE team_members SET removed_at=now() WHERE id=$1 AND owner_account_id=$2 AND removed_at IS NULL RETURNING id",
        [path.data.id, account],
      );
      if (!removed.rowCount) {
        const place = await client.query(
          "DELETE FROM team_invites WHERE id=$1 AND owner_account_id=$2 RETURNING id",
          [path.data.id, account],
        );
        if (!place.rowCount) {
          await client.query("ROLLBACK");
          return reply.code(404).send({ error: "Team member unavailable" });
        }
      }
      const revoked = await syncTeam(client, account);
      await client.query(
        "INSERT INTO audit_events(account_id,action) VALUES ($1,'team.member.removed')",
        [account],
      );
      await client.query("COMMIT");
      await endRelationshipSessions(revoked);
      return { ok: true, ended: revoked.length };
    } catch {
      await client.query("ROLLBACK");
      return reply.code(409).send({ error: "Team change rejected" });
    } finally {
      client.release();
    }
  });
}

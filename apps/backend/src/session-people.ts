// Who is connected to a computer, who drives it, and moving control between them (ADR 0076).
import type { FastifyInstance, FastifyReply, FastifyRequest } from "fastify";
import type { Pool, PoolClient } from "pg";
import { z } from "zod";
import { viewerPolling } from "./machine-polling.js";

// A request for control is shown this long.
const ASK_SECONDS = 60;
const machineParams = z.object({ id: z.uuid() });
const personBody = z.object({ person: z.uuid() }).strict();

type Row = {
  id: string;
  account_id: string;
  owner_id: string;
  email: string;
  guest: boolean;
  capability: string;
  status: string;
  driving: boolean;
  asking: boolean;
  lease: boolean;
};
type Client = Pool | PoolClient;

/** Everyone with a live connection. The owner's unattended connection drives unless control was handed on. */
async function connected(client: Client, machine: string): Promise<Row[]> {
  const result = await client.query<Row>(
    `SELECT s.id,s.account_id,m.account_id AS owner_id,a.email,a.guest_expires_at IS NOT NULL AS guest,s.capability,s.status,
            s.driving,COALESCE(s.control_asked_at>now()-interval '${ASK_SECONDS} seconds',false) AS asking,false AS lease,s.created_at
     FROM view_sessions s JOIN machines m ON m.id=s.machine_id JOIN accounts a ON a.id=s.account_id
     WHERE s.machine_id=$1 AND m.revoked_at IS NULL AND s.status IN ('requested','connecting','active') AND s.expires_at>now()
     UNION ALL
     SELECT l.id,l.account_id,m.account_id,a.email,false,'desktop:control','active',
            NOT EXISTS (SELECT 1 FROM view_sessions d WHERE d.machine_id=m.id AND d.driving AND d.status IN ('requested','connecting','active')),
            false,true,l.created_at
     FROM signin_leases l JOIN machines m ON m.id=l.machine_id JOIN accounts a ON a.id=l.account_id
     WHERE l.machine_id=$1 AND m.revoked_at IS NULL AND l.ended_at IS NULL AND l.expires_at>now()
     ORDER BY created_at`,
    [machine],
  );
  return result.rows;
}

export function registerSessionPeople(
  app: FastifyInstance,
  pool: Pool,
  owner: (request: FastifyRequest) => Promise<string | null>,
  sameOrigin: (request: FastifyRequest) => boolean,
  hooks: {
    controlEnabled: boolean;
    // Tells the computer whether this connection's input counts. False when the computer cannot be told.
    tellDriver(
      person: { id: string; lease: boolean },
      driving: boolean,
    ): boolean;
    remove(person: { id: string; lease: boolean }): Promise<void>;
  },
) {
  const limit = { config: { rateLimit: { max: 60, timeWindow: "1 minute" } } };

  app.get("/api/machines/:id/people", viewerPolling, async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = machineParams.safeParse(request.params);
    if (!path.success)
      return reply.code(400).send({ error: "Invalid computer" });
    const people = await connected(pool, path.data.id);
    const mayManage = people[0]?.owner_id === account;
    // Only the owner and those connected may know who else is. To anyone else the computer does not exist.
    if (!mayManage && !people.some((person) => person.account_id === account)) {
      const own = await pool.query(
        "SELECT 1 FROM machines WHERE id=$1 AND account_id=$2 AND revoked_at IS NULL",
        [path.data.id, account],
      );
      if (!own.rowCount)
        return reply.code(404).send({ error: "Computer unavailable" });
    }
    reply.header("Cache-Control", "no-store");
    return {
      mayManage,
      people: people.map((person) => ({
        id: person.id,
        name: person.guest ? "Guest helper (no account)" : person.email,
        owner: person.account_id === person.owner_id,
        you: person.account_id === account,
        mayControl: person.capability === "desktop:control",
        connected: person.status === "active",
        driving: person.driving,
        asking: person.asking,
      })),
    };
  });

  // One change at a time for each computer: `work` runs under its row lock.
  async function change(
    request: FastifyRequest,
    reply: FastifyReply,
    work: (context: {
      client: PoolClient;
      machine: string;
      account: string;
      people: Row[];
      person: Row;
    }) => Promise<{ code?: number; error?: string; after?: () => unknown }>,
  ) {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = machineParams.safeParse(request.params);
    const body = personBody.safeParse(request.body);
    if (!path.success || !body.success)
      return reply.code(400).send({ error: "Invalid request" });
    const client = await pool.connect();
    let after: (() => unknown) | undefined;
    try {
      await client.query("BEGIN");
      await client.query("SELECT id FROM machines WHERE id=$1 FOR UPDATE", [
        path.data.id,
      ]);
      const people = await connected(client, path.data.id);
      const person = people.find((one) => one.id === body.data.person);
      const known =
        people[0]?.owner_id === account ||
        people.some((one) => one.account_id === account);
      const outcome =
        person && known
          ? await work({
              client,
              machine: path.data.id,
              account,
              people,
              person,
            })
          : { code: 404, error: "Not connected" };
      if (outcome.error) {
        await client.query("ROLLBACK");
        return reply.code(outcome.code ?? 403).send({ error: outcome.error });
      }
      await client.query("COMMIT");
      after = outcome.after;
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
    await after?.();
    return { ok: true };
  }
  const note = (
    client: PoolClient,
    machine: string,
    action: string,
    actor: string,
  ) =>
    client.query(
      `INSERT INTO audit_events(account_id,machine_id,action,actor_account_id)
       SELECT account_id,id,$2,CASE WHEN account_id<>$3 THEN $3::uuid END FROM machines WHERE id=$1`,
      [machine, action, actor],
    );

  // Gives control to someone connected. The owner may always; whoever drives may hand it on; anyone who may control
  // may take it for themselves while nobody drives.
  app.post("/api/machines/:id/driver", limit, (request, reply) =>
    change(
      request,
      reply,
      async ({ client, machine, account, people, person }) => {
        const driver = people.find((one) => one.driving);
        const allowed =
          person.owner_id === account ||
          driver?.account_id === account ||
          (!driver && person.account_id === account);
        if (!allowed) return { error: "Ask for control first" };
        if (!hooks.controlEnabled || person.capability !== "desktop:control")
          return { error: "This person may only watch" };
        if (person.status !== "active")
          return { code: 409, error: "Not connected yet" };
        if (driver?.id === person.id) return {};
        // The old driver's input stops before the new one's starts. If the computer cannot be told, nothing changes.
        if (driver && !hooks.tellDriver(driver, false))
          return { code: 409, error: "The computer did not answer" };
        await client.query(
          "UPDATE view_sessions SET driving=false WHERE machine_id=$1 AND driving",
          [machine],
        );
        if (!person.lease)
          await client.query(
            "UPDATE view_sessions SET driving=true,control_asked_at=NULL WHERE id=$1",
            [person.id],
          );
        await note(
          client,
          machine,
          "desktop.driver.changed",
          person.account_id,
        );
        return { after: () => hooks.tellDriver(person, true) };
      },
    ),
  );
  app.post("/api/machines/:id/driver/ask", limit, (request, reply) =>
    change(request, reply, async ({ client, account, person }) => {
      if (person.account_id !== account || person.lease)
        return { error: "Not your connection" };
      if (!hooks.controlEnabled || person.capability !== "desktop:control")
        return { error: "This person may only watch" };
      await client.query(
        "UPDATE view_sessions SET control_asked_at=now() WHERE id=$1",
        [person.id],
      );
      return {};
    }),
  );
  app.post("/api/machines/:id/people/remove", limit, (request, reply) =>
    change(request, reply, async ({ client, machine, account, person }) => {
      if (person.owner_id !== account)
        return { error: "Only the owner can remove someone" };
      await note(client, machine, "desktop.person.removed", person.account_id);
      return { after: () => hooks.remove(person) };
    }),
  );
}

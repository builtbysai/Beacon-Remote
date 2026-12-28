// Wakes a phone whose app is asleep, through Firebase Cloud Messaging (ADR 0091). A message says only "ask the server";
// it names nobody, carries no session and allows nothing. The phone then signs in with its own key as always.
import { createSign } from "node:crypto";
import type { FastifyInstance } from "fastify";
import type { Pool } from "pg";
import { z } from "zod";

const keyFile = z.object({
  type: z.literal("service_account"),
  project_id: z.string().regex(/^[a-z0-9-]{4,40}$/),
  client_email: z.email(),
  private_key: z.string().startsWith("-----BEGIN PRIVATE KEY-----"),
});
export type PushKey = z.infer<typeof keyFile>;
/** The service account file, base64, as PUSH_KEY holds it. Never says what was wrong with it: that could show the key. */
export function readPushKey(encoded: string): PushKey {
  try {
    return keyFile.parse(
      JSON.parse(Buffer.from(encoded, "base64").toString("utf8")),
    );
  } catch {
    throw new Error("PUSH_KEY is not a base64 service account file");
  }
}

export type Push = {
  /** Somebody asks for this phone now. */
  wake(machineId: string): Promise<boolean>;
  /** An alert waits for it (ADR 0094). */
  alert(machineId: string, urgent: boolean): Promise<boolean>;
};
type Knock = "ask" | "alerts" | "alerts-urgent";

export function createPush(
  pool: Pool,
  key: PushKey,
  failed: (reason: string) => void,
  http: typeof fetch = fetch,
  pause: (millis: number) => Promise<unknown> = (millis) =>
    new Promise((resolve) => setTimeout(resolve, millis)),
): Push {
  const underWay = new Map<string, Promise<boolean>>();
  let access: { token: string; until: number } | null = null;
  async function accessToken() {
    if (access && Date.now() < access.until) return access.token;
    const now = Math.floor(Date.now() / 1000);
    const part = (value: object) =>
      Buffer.from(JSON.stringify(value)).toString("base64url");
    const claim = `${part({ alg: "RS256", typ: "JWT" })}.${part({
      iss: key.client_email,
      scope: "https://www.googleapis.com/auth/firebase.messaging",
      aud: "https://oauth2.googleapis.com/token",
      iat: now,
      exp: now + 3600,
    })}`;
    const signed = createSign("RSA-SHA256")
      .update(claim)
      .sign(key.private_key, "base64url");
    const reply = await http("https://oauth2.googleapis.com/token", {
      method: "POST",
      signal: AbortSignal.timeout(8000),
      body: new URLSearchParams({
        grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer",
        assertion: `${claim}.${signed}`,
      }),
    });
    if (!reply.ok) throw new Error(`no access (${reply.status})`);
    const body = (await reply.json()) as {
      access_token: string;
      expires_in: number;
    };
    access = {
      token: body.access_token,
      until: Date.now() + (body.expires_in - 120) * 1000,
    };
    return access.token;
  }
  type Outcome = "sent" | "no" | { again: number };
  async function send(machineId: string, knock: Knock): Promise<Outcome> {
    try {
      const row = await pool.query<{ token: string }>(
        `SELECT p.token FROM push_registrations p JOIN machines m ON m.id=p.machine_id
           WHERE p.machine_id=$1 AND m.revoked_at IS NULL`,
        [machineId],
      );
      const token = row.rows[0]?.token;
      if (!token) return "no";
      const reply = await http(
        `https://fcm.googleapis.com/v1/projects/${key.project_id}/messages:send`,
        {
          method: "POST",
          signal: AbortSignal.timeout(8000),
          headers: {
            authorization: `Bearer ${await accessToken()}`,
            "content-type": "application/json",
          },
          body: JSON.stringify({
            message: {
              token,
              data: knock === "ask" ? { v: "1" } : { v: "1", k: "alerts" },
              // A request waits two minutes; later the message would only wake the phone for nothing. An alert is
              // still worth reading the next day, and only one about the account's safety interrupts a phone's sleep.
              android:
                knock === "ask"
                  ? { priority: "HIGH", ttl: "120s", collapse_key: "ask" }
                  : {
                      priority: knock === "alerts" ? "NORMAL" : "HIGH",
                      ttl: "86400s",
                      collapse_key: "alerts",
                    },
            },
          }),
        },
      );
      if (reply.ok) return "sent";
      if (reply.status === 401) access = null;
      // Google is busy or our access ran out: worth another try. Anything else would fail the same way.
      if ([401, 429].includes(reply.status) || reply.status >= 500) {
        failed(`push delayed (${reply.status})`);
        return {
          again: (Number(reply.headers.get("retry-after")) || 0) * 1000,
        };
      }
      // The app was removed or got a new address. Only this address goes: a newer one may already be there.
      if (reply.status === 404)
        await pool.query(
          "DELETE FROM push_registrations WHERE machine_id=$1 AND token=$2",
          [machineId, token],
        );
      failed(`push refused (${reply.status})`);
      return "no";
    } catch (error) {
      failed(
        error instanceof Error && error.message.startsWith("no access")
          ? error.message
          : "push did not go out",
      );
      return { again: 0 };
    }
  }
  /** Three tries within a few seconds. A person is waiting, and the request itself ends after two minutes. */
  async function deliver(machineId: string, knock: Knock) {
    for (const wait of [1000, 3000, 0]) {
      const outcome = await send(machineId, knock);
      if (typeof outcome === "string") return outcome === "sent";
      // Asked to stay away longer than that: do.
      if (!wait || outcome.again > 5000) return false;
      await pause(Math.max(wait, outcome.again));
    }
    return false;
  }
  // Resolves to whether a message went out. Never throws: a push is a help, not a condition. Asked twice at once, it
  // sends one: the phone asks the server for whatever is current.
  function once(machineId: string, knock: Knock) {
    const key = `${knock} ${machineId}`;
    const already = underWay.get(key);
    if (already) return already;
    const sending = deliver(machineId, knock).finally(() =>
      underWay.delete(key),
    );
    underWay.set(key, sending);
    return sending;
  }
  return {
    wake: (machineId) => once(machineId, "ask"),
    alert: (machineId, urgent) =>
      once(machineId, urgent ? "alerts-urgent" : "alerts"),
  };
}

const registration = z.strictObject({
  version: z.literal(1),
  machineId: z.uuid(),
  timestamp: z.number().int(),
  nonce: z.uuid(),
  /** Null takes the phone off the list. */
  token: z
    .string()
    .regex(/^[A-Za-z0-9_:-]{20,1024}$/)
    .nullable(),
  signature: z.string().max(128),
});
export const pushMessage = (
  machineId: string,
  timestamp: number,
  nonce: string,
  token: string | null,
) =>
  `beacon-remote:push:v1\n${machineId}\n${timestamp}\n${nonce}\n${token ?? ""}`;

export function registerPush(
  app: FastifyInstance,
  pool: Pool,
  signedByMachine: (
    machineId: string,
    message: string,
    signature: string,
  ) => Promise<boolean>,
) {
  app.post(
    "/api/agent/push",
    { config: { rateLimit: { max: 10, timeWindow: "1 minute" } } },
    async (request, reply) => {
      const parsed = registration.safeParse(request.body);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid registration" });
      const { machineId, timestamp, nonce, token, signature } = parsed.data;
      if (
        Math.abs(Date.now() - timestamp) > 30_000 ||
        !(await signedByMachine(
          machineId,
          pushMessage(machineId, timestamp, nonce, token),
          signature,
        ))
      )
        return reply.code(401).send({ error: "Registration rejected" });
      const client = await pool.connect();
      try {
        await client.query("BEGIN");
        const first = await client.query(
          "INSERT INTO heartbeat_nonces(machine_id,nonce) VALUES ($1,$2) ON CONFLICT DO NOTHING RETURNING nonce",
          [machineId, nonce],
        );
        if (!first.rowCount) {
          await client.query("ROLLBACK");
          return reply.code(409).send({ error: "Registration rejected" });
        }
        // A phone paired again keeps its address: it belongs to the newest pairing only.
        await client.query(
          "DELETE FROM push_registrations WHERE machine_id=$1 OR token=$2",
          [machineId, token],
        );
        if (token)
          await client.query(
            "INSERT INTO push_registrations(machine_id,token) VALUES ($1,$2)",
            [machineId, token],
          );
        await client.query("COMMIT");
      } catch (error) {
        await client.query("ROLLBACK");
        throw error;
      } finally {
        client.release();
      }
      return { ok: true };
    },
  );
}

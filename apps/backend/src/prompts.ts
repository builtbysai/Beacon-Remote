// A prompt that waits on a computer (ADR 0103). The computer says that one is up, its sign-in service for Windows' own
// and the owner's app for an ordinary program's, and what
// Windows says about the program; the owner's phones and the bell show it until it is gone. Nothing here answers it.
import type { FastifyInstance } from "fastify";
import type { Pool, PoolClient } from "pg";
import type { z } from "zod";
import {
  signinPromptMessage,
  signinPromptProof,
} from "../../../packages/protocol/src/index.js";
import { machinePolling } from "./machine-polling.js";
import {
  consumeSigninNonce as nonce,
  signinValidSignature as validSignature,
} from "./signin-shared.js";

/**
 * Open prompts `q` on computers `c`. Windows' own: the computer repeats one every ten seconds; silence means it is gone.
 * Beacon's own: somebody else asked to connect and waits for Allow, which has two minutes.
 */
export const openPrompts = `(SELECT id,machine_id,kind,program,publisher,opened_at FROM computer_prompts
    WHERE closed_at IS NULL AND seen_at>now()-interval '30 seconds'
  UNION ALL SELECT s.id,s.machine_id,'person',CASE WHEN h.guest_expires_at IS NOT NULL THEN 'Guest' ELSE h.email END,
      CASE WHEN s.capability='desktop:control' THEN 'See and control' ELSE 'See the screen' END,s.created_at
    FROM view_sessions s JOIN accounts h ON h.id=s.account_id
    WHERE s.status IN ('requested','connecting') AND s.approval<>'policy' AND s.account_id<>(SELECT account_id FROM machines WHERE id=s.machine_id)
      AND s.created_at>now()-interval '119 seconds' AND s.created_at<now()-interval '8 seconds'
  ) q JOIN machines c ON c.id=q.machine_id AND c.revoked_at IS NULL AND c.support_link_id IS NULL
  AND EXISTS (SELECT 1 FROM signin_endpoints s WHERE s.machine_id=c.id AND s.enabled)
  AND EXISTS (SELECT 1 FROM machine_access a WHERE a.machine_id=c.id AND a.mode='trusted' AND a.allow_control)`;

const plain = (text: string) => text.replace(/[\p{Cc}\p{Cf}]/gu, "").trim();

export function registerPrompts(
  app: FastifyInstance,
  pool: Pool,
  enabled: boolean,
  /** The account's open prompts changed. */
  changed: (account: string) => Promise<unknown>,
  signedByMachine: (
    machineId: string,
    message: string,
    signature: string,
  ) => Promise<boolean>,
) {
  /** Keeps the one prompt of this kind that is up, or that none is. Says whether that is news. */
  const keep = async (
    client: PoolClient,
    kind: "windows" | "program",
    { machineId, prompt }: z.infer<typeof signinPromptProof>,
    account: string,
  ) => {
    const closed = await client.query(
      "UPDATE computer_prompts SET closed_at=now() WHERE machine_id=$1 AND kind=$3 AND closed_at IS NULL AND id IS DISTINCT FROM $2",
      [machineId, prompt?.id ?? null, kind],
    );
    let opened = false;
    if (prompt) {
      // One that was closed, or belongs to another computer, does not come back.
      const kept = await client.query<{ fresh: boolean }>(
        `INSERT INTO computer_prompts(id,machine_id,program,publisher,kind) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (id) DO UPDATE SET seen_at=now()
           WHERE computer_prompts.machine_id=$2 AND computer_prompts.kind=$5 AND computer_prompts.closed_at IS NULL
         RETURNING (xmax=0) AS fresh`,
        [
          prompt.id,
          machineId,
          plain(prompt.program),
          plain(prompt.publisher),
          kind,
        ],
      );
      opened = Boolean(kept.rows[0]?.fresh);
    }
    if (opened)
      await client.query(
        "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,$3)",
        [
          account,
          machineId,
          kind === "windows"
            ? "windows.prompt.opened"
            : "program.question.opened",
        ],
      );
    return opened || Boolean(closed.rowCount);
  };

  // The owner's own app says it, under the computer's key: no sign-in service is involved, and nothing is granted.
  app.post("/api/agent/question", machinePolling, async (request, reply) => {
    const parsed = signinPromptProof.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid report" });
    const proof = parsed.data;
    if (
      Math.abs(Date.now() - proof.timestamp) > 30_000 ||
      !(await signedByMachine(
        proof.machineId,
        signinPromptMessage(proof, "program-question"),
        proof.signature,
      ))
    )
      return reply.code(401).send({ error: "Report rejected" });
    const client = await pool.connect();
    let news: string | null = null;
    try {
      await client.query("BEGIN");
      const account = (
        await client.query<{ account_id: string }>(
          "SELECT account_id FROM machines WHERE id=$1 AND revoked_at IS NULL AND support_link_id IS NULL FOR NO KEY UPDATE",
          [proof.machineId],
        )
      ).rows[0]?.account_id;
      const first =
        account &&
        (
          await client.query(
            "INSERT INTO heartbeat_nonces(machine_id,nonce) VALUES ($1,$2) ON CONFLICT DO NOTHING",
            [proof.machineId, proof.nonce],
          )
        ).rowCount;
      if (!account || !first) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "Report rejected" });
      }
      if (await keep(client, "program", proof, account)) news = account;
      await client.query("COMMIT");
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
    if (news) void changed(news).catch(() => undefined);
    return { ok: true };
  });

  app.post("/api/signin/prompt", machinePolling, async (request, reply) => {
    if (!enabled)
      return reply.code(503).send({ error: "Sign-in authority disabled" });
    const parsed = signinPromptProof.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid prompt report" });
    const proof = parsed.data;
    if (Math.abs(Date.now() - proof.timestamp) > 30_000)
      return reply.code(401).send({ error: "Prompt report rejected" });
    const client = await pool.connect();
    let news: string | null = null;
    try {
      await client.query("BEGIN");
      const endpoint = (
        await client.query<{ public_key: Buffer; account_id: string }>(
          `SELECT e.public_key,m.account_id FROM machines m JOIN signin_endpoints e ON e.machine_id=m.id
           WHERE m.id=$1 AND m.revoked_at IS NULL AND m.support_link_id IS NULL AND e.enabled
           FOR NO KEY UPDATE OF m`,
          [proof.machineId],
        )
      ).rows[0];
      if (
        !endpoint ||
        !validSignature(
          endpoint.public_key,
          signinPromptMessage(proof),
          proof.signature,
        )
      ) {
        await client.query("ROLLBACK");
        return reply.code(401).send({ error: "Prompt report rejected" });
      }
      if (!(await nonce(client, proof.machineId, proof.nonce))) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "Prompt report rejected" });
      }
      if (await keep(client, "windows", proof, endpoint.account_id))
        news = endpoint.account_id;
      await client.query("COMMIT");
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
    // The computer does not wait for the phones.
    if (news) void changed(news).catch(() => undefined);
    return { ok: true };
  });
}

export type OpenPrompt = {
  id: string;
  kind: "windows" | "program" | "person";
  machineId: string;
  name: string;
  program: string;
  publisher: string;
  at: Date;
};
export const promptFields = `q.id,q.kind,c.id AS "machineId",c.name,q.program,q.publisher,q.opened_at AS "at"`;

/** What the bell shows on top. */
export const promptsOf = async (pool: Pool, account: string) =>
  (
    await pool.query<OpenPrompt>(
      `SELECT ${promptFields} FROM ${openPrompts}
       WHERE c.account_id=$1 ORDER BY q.opened_at`,
      [account],
    )
  ).rows;

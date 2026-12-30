// Where two computers of one account meet (ADR 0119). Each comes under its own key and leaves messages for the other.
// Everything lives in memory for two minutes: no names, no paths, nothing kept. That the other is who the owner meant
// is decided by the computers, never here.
import { createHash } from "node:crypto";
import type { FastifyInstance } from "fastify";
import type { Pool } from "pg";
import {
  deviceLinkEnd,
  deviceLinkEndMessage,
  deviceLinkMessage,
  deviceLinkVisit,
} from "../../../packages/protocol/src/index.js";
import type { Tell } from "./account-notices.js";
import type { Config } from "./config.js";
import { machinePolling } from "./machine-polling.js";
import { relayCredentials, relayExpiry, stunServers } from "./relay.js";

const FORGET_MS = 2 * 60_000;
/** A computer has at most four copies going and 32 waiting. */
const LINKS_EACH = 40;
const MESSAGES = 64;

type Side = { visit: string; messages: string[]; seen: number };
type Meeting = {
  sides: Map<string, Side>;
  nonces: Map<string, number>;
  wake: Set<() => void>;
};

export function registerDeviceLinks(
  app: FastifyInstance,
  pool: Pool,
  config: Config,
  signedByMachine: (
    machineId: string,
    message: string,
    signature: string,
  ) => Promise<boolean>,
  tell: Tell,
) {
  const meetings = new Map<string, Meeting>();
  const forget = setInterval(() => {
    const old = Date.now() - FORGET_MS;
    for (const [key, meeting] of meetings) {
      for (const [machine, side] of meeting.sides)
        if (side.seen < old) meeting.sides.delete(machine);
      for (const [nonce, at] of meeting.nonces)
        if (at < old) meeting.nonces.delete(nonce);
      if (!meeting.sides.size && !meeting.wake.size) meetings.delete(key);
    }
  }, 15_000);
  forget.unref();
  let closing = false;
  app.addHook("preClose", async () => {
    closing = true;
    clearInterval(forget);
    for (const meeting of meetings.values())
      for (const wake of meeting.wake) wake();
  });

  /** Both still there, both the same person's own, neither removed nor lent out by a support link. */
  const together = async (machine: string, other: string) =>
    Boolean(
      (
        await pool.query(
          `SELECT 1 FROM machines a JOIN machines b ON b.account_id=a.account_id
           WHERE a.id=$1 AND b.id=$2 AND a.id<>b.id AND a.revoked_at IS NULL AND b.revoked_at IS NULL
             AND a.support_link_id IS NULL AND b.support_link_id IS NULL
             AND a.temporary_until IS NULL AND b.temporary_until IS NULL`,
          [machine, other],
        )
      ).rowCount,
    );
  const servers = (link: string, machine: string) => {
    if (!config.TURN_URLS || !config.TURN_SECRET) return stunServers(config);
    const { urls, username, credential } = relayCredentials(
      config,
      link,
      relayExpiry(new Date(Date.now() + 24 * 60 * 60_000)),
      machine.slice(0, 8),
    );
    return [...stunServers(config), { urls, username, credential }];
  };

  app.post("/api/agent/link/end", machinePolling, async (request, reply) => {
    const parsed = deviceLinkEnd.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid request" });
    const body = parsed.data;
    if (
      Math.abs(Date.now() - body.timestamp) > 30_000 ||
      !(await signedByMachine(
        body.machineId,
        deviceLinkEndMessage(body),
        body.signature,
      ))
    )
      return reply.code(401).send({ error: "Request rejected" });
    const first = await pool.query(
      "INSERT INTO heartbeat_nonces(machine_id,nonce) VALUES ($1,$2) ON CONFLICT DO NOTHING RETURNING nonce",
      [body.machineId, body.nonce],
    );
    if (!first.rowCount)
      return reply.code(409).send({ error: "Request rejected" });
    // The other one may be the very computer that was removed.
    const names = (
      await pool.query<{ account: string; mine: string; theirs: string }>(
        `SELECT a.account_id AS account,a.name AS mine,b.name AS theirs FROM machines a
         JOIN machines b ON b.account_id=a.account_id AND b.id=$2 WHERE a.id=$1 AND a.id<>b.id`,
        [body.machineId, body.other],
      )
    ).rows[0];
    if (!names) return reply.code(404).send({ error: "Not available" });
    await tell(names.account, body.done ? "copy-finished" : "copy-stopped", [
      `${names.mine}, with ${names.theirs}`,
    ]);
    return { ok: true };
  });

  app.post(
    "/api/agent/link",
    { ...machinePolling, bodyLimit: 300_000 },
    async (request, reply) => {
      const parsed = deviceLinkVisit.safeParse(request.body);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid visit" });
      const body = parsed.data;
      const digest = createHash("sha256")
        .update(body.say.join("\n"))
        .digest("hex");
      if (
        Math.abs(Date.now() - body.timestamp) > 30_000 ||
        !(await signedByMachine(
          body.machineId,
          deviceLinkMessage(body, digest),
          body.signature,
        ))
      )
        return reply.code(401).send({ error: "Visit rejected" });
      if (!(await together(body.machineId, body.other)))
        return reply.code(404).send({ error: "Not available" });

      // The two computers are part of the place: nobody else can come to it, not even with the same number.
      const key = [body.link, ...[body.machineId, body.other].sort()].join();
      let meeting = meetings.get(key);
      if (!meeting) {
        let mine = 0;
        for (const one of meetings.values())
          if (one.sides.has(body.machineId)) mine++;
        if (mine >= LINKS_EACH)
          return reply.code(429).send({ error: "Too many copies" });
        meeting = { sides: new Map(), nonces: new Map(), wake: new Set() };
        meetings.set(key, meeting);
      }
      if (meeting.nonces.has(body.nonce))
        return reply.code(409).send({ error: "Visit rejected" });
      meeting.nonces.set(body.nonce, Date.now());

      let me = meeting.sides.get(body.machineId);
      const news = me?.visit !== body.visit;
      if (!me || news) {
        me = { visit: body.visit, messages: [], seen: 0 };
        meeting.sides.set(body.machineId, me);
      }
      me.seen = Date.now();
      if (
        body.said > me.messages.length ||
        body.said + body.say.length > MESSAGES
      )
        return reply.code(409).send({ error: "Start over" });
      const fresh = body.say.slice(me.messages.length - body.said);
      me.messages.push(...fresh);
      if (news || fresh.length) for (const wake of meeting.wake) wake();

      const answer = () => {
        const them = meeting.sides.get(body.other);
        const there = them && them.seen > Date.now() - FORGET_MS;
        const heard = there && them.visit === body.of ? body.heard : 0;
        return {
          ok: true as const,
          visit: there ? them.visit : null,
          messages: there ? them.messages.slice(heard) : [],
        };
      };
      let now = answer();
      const until = Date.now() + body.waitMillis;
      while (
        !now.messages.length &&
        now.visit === body.of &&
        !closing &&
        Date.now() < until
      ) {
        await new Promise<void>((done) => {
          const timer = setTimeout(woken, until - Date.now());
          function woken() {
            clearTimeout(timer);
            meeting!.wake.delete(woken);
            done();
          }
          meeting!.wake.add(woken);
        });
        me.seen = Date.now();
        // This side started over meanwhile, or one of the two was removed.
        if (meeting.sides.get(body.machineId) !== me)
          return reply.code(409).send({ error: "Start over" });
        if (!(await together(body.machineId, body.other)))
          return reply.code(404).send({ error: "Not available" });
        now = answer();
      }
      return {
        ...now,
        // Only once both are there: whoever waits alone needs no relay.
        iceServers: now.visit ? servers(body.link, body.machineId) : [],
      };
    },
  );
}

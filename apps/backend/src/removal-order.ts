// Signs the order that makes a removed computer uninstall Beacon Remote (ADR 0081).
import { createPrivateKey, createPublicKey, sign } from "node:crypto";
import {
  removalOrderMessage,
  type RemovalComponent,
  type RemovalOrder,
} from "../../../packages/protocol/src/index.js";
import type { FastifyInstance } from "fastify";
import type { Config } from "./config.js";

/**
 * For servers on this computer only: programs accept it from no other address, so it is not a secret. Its public half is
 * in apps/windows-agent/src/removal.rs.
 */
const LOOPBACK_SEED_HEX = "6265616365".repeat(6) + "0181";

const seedFor = (config: Config) =>
  config.REMOVAL_SIGNING_KEY ??
  (["127.0.0.1", "localhost", "[::1]"].includes(
    new URL(config.WEB_ORIGIN).hostname,
  )
    ? LOOPBACK_SEED_HEX
    : undefined);

/** For computers of a self-hosted server, whose programs do not carry its key: they ask once and keep it. */
export function registerRemovalKey(app: FastifyInstance, config: Config) {
  const seed = seedFor(config);
  const publicKey = seed && removalPublicKey(seed);
  app.get("/api/removal-key", async (_request, reply) =>
    publicKey
      ? { publicKey }
      : reply.code(404).send({ error: "No removal key" }),
  );
}

export type SignRemoval = (request: {
  component: RemovalComponent;
  machineId: string;
  componentKey: Buffer;
  requestNonce: string;
  requestedAt: Date;
}) => RemovalOrder | undefined;

export function removalKey(seedHex: string) {
  return createPrivateKey({
    key: Buffer.concat([
      Buffer.from("302e020100300506032b657004220420", "hex"),
      Buffer.from(seedHex, "hex"),
    ]),
    format: "der",
    type: "pkcs8",
  });
}

export function removalPublicKey(seedHex: string): string {
  return (
    createPublicKey(removalKey(seedHex)).export({
      format: "der",
      type: "spki",
    }) as Buffer
  )
    .subarray(12)
    .toString("base64");
}

export function createRemovalSigner(config: Config): SignRemoval {
  const origin = new URL(config.WEB_ORIGIN);
  const seed = seedFor(config);
  if (!seed) return () => undefined;
  const key = removalKey(seed);
  return ({
    component,
    machineId,
    componentKey,
    requestNonce,
    requestedAt,
  }) => {
    const at = requestedAt.getTime();
    return {
      version: 1,
      requestedAt: at,
      signature: sign(
        null,
        Buffer.from(
          removalOrderMessage({
            origin: origin.origin,
            component,
            machineId,
            componentKey: componentKey.toString("base64"),
            requestNonce,
            requestedAt: at,
          }),
        ),
        key,
      ).toString("base64"),
    };
  };
}

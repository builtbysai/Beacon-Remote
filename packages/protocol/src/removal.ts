// The signed order that makes a computer remove Beacon Remote (ADR 0081). No HTTP status and no unsigned answer does.
// It is made for one request: the nonce is the one the computer just sent, so an order cannot be kept and sent again, and
// the component's own key ties it to that installation.
export type RemovalComponent = "host" | "signin" | "boot";

export function removalOrderMessage(order: {
  origin: string;
  component: RemovalComponent;
  machineId: string;
  /** The component's own Ed25519 public key, base64. */
  componentKey: string;
  /** The nonce of the signed request this answers. */
  requestNonce: string;
  /** When the owner asked, in milliseconds. */
  requestedAt: number;
}): string {
  return [
    "beacon-remote:removal-order:v1",
    order.origin,
    order.component,
    order.machineId,
    order.componentKey,
    order.requestNonce,
    order.requestedAt,
  ].join("\n");
}

export type RemovalOrder = {
  version: 1;
  requestedAt: number;
  signature: string;
};

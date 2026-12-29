// Small secrets kept in the database, encrypted under a key derived from SESSION_SECRET, one key for each use. A copy of
// the database alone does not reveal them.
import {
  createCipheriv,
  createDecipheriv,
  hkdfSync,
  randomBytes,
} from "node:crypto";

export const keyFor = (master: string, use: string) =>
  Buffer.from(hkdfSync("sha256", Buffer.from(master, "hex"), "", use, 32));

export function seal(key: Buffer, secret: Buffer): Buffer {
  const iv = randomBytes(12);
  const cipher = createCipheriv("aes-256-gcm", key, iv);
  const body = Buffer.concat([cipher.update(secret), cipher.final()]);
  return Buffer.concat([iv, cipher.getAuthTag(), body]);
}

export function unseal(key: Buffer, stored: Buffer): Buffer {
  const decipher = createDecipheriv("aes-256-gcm", key, stored.subarray(0, 12));
  decipher.setAuthTag(stored.subarray(12, 28));
  return Buffer.concat([
    decipher.update(stored.subarray(28)),
    decipher.final(),
  ]);
}

import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";

export default defineConfig({
  // The protocol package is part of this repository: use its source directly, so the dev server never serves a
  // stale pre-bundled copy after a schema change.
  resolve: {
    alias: {
      "@beacon-remote/protocol": fileURLToPath(
        new URL("../../packages/protocol/src/index.ts", import.meta.url),
      ),
    },
  },
  optimizeDeps: { exclude: ["@beacon-remote/protocol"] },
  server: {
    host: "127.0.0.1",
    port: 5174,
    strictPort: true,
    proxy: {
      "/api": {
        target: process.env.REMOTE_API_ORIGIN ?? "http://127.0.0.1:3010",
        ws: true,
      },
    },
  },
});

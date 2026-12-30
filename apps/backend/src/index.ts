import { parseConfig } from "./config.js";
import { createApp } from "./app.js";
import { endInterruptedSessions } from "./sessions.js";
import { acquireBackendOwnership } from "./backend-ownership.js";
import { openDatabase } from "./database.js";
import { recordError, serverFailure } from "./error-reports.js";

const config = parseConfig(process.env);
// Standing by there is nothing to close.
const leave = () => process.exit(0);
for (const signal of ["SIGTERM", "SIGINT"] as const)
  process.once(signal, leave);
const ownership = await acquireBackendOwnership(
  config.DATABASE_URL,
  () => {
    // Do not serve or wait for database-dependent cleanup after losing ownership.
    // Socket EOF stops peers; the replacement performs persisted-grant recovery.
    console.error("Backend database ownership lost; stopping");
    process.exit(1);
  },
  () => console.error("Another backend is running; standing by"),
);
for (const signal of ["SIGTERM", "SIGINT"] as const) process.off(signal, leave);
const pool = openDatabase(config.DATABASE_URL, "server");
// A failure nothing caught: keep it, then stop as before (the container starts again).
for (const event of ["uncaughtException", "unhandledRejection"] as const)
  process.once(event, (error: unknown) => {
    console.error("Backend stopped by an uncaught failure");
    const report = serverFailure(error, event);
    console.error(report.message, report.place);
    setTimeout(() => process.exit(1), 2000);
    void recordError(pool, { ...report, kind: "crash" })
      .catch(() => undefined)
      .finally(() => process.exit(1));
  });
let app: Awaited<ReturnType<typeof createApp>> | undefined;
let shutdownPromise: Promise<void> | undefined;
function shutdown() {
  return (shutdownPromise ??= (async () => {
    try {
      // Session shutdown hooks still need the request pool.
      await app?.close();
    } finally {
      try {
        await pool.end();
      } finally {
        await ownership.close();
      }
    }
  })());
}
try {
  app = await createApp(pool, config);
  await endInterruptedSessions(pool);
  for (const signal of ["SIGTERM", "SIGINT"] as const) {
    process.once(signal, () => {
      void shutdown().catch(() => {
        console.error("Backend shutdown failed");
        process.exit(1);
      });
    });
  }
  await app.listen({ host: config.HOST, port: config.PORT });
} catch (error) {
  await shutdown();
  throw error;
}

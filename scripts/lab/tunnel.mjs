import { spawn } from "node:child_process";
import { setTimeout as pause } from "node:timers/promises";

const endpoint = "127.0.0.1:3012";
const health = `http://${endpoint}/health`;
const hosts = process.env.LAB_HOST
  ? [process.env.LAB_HOST]
  : ["beacon-surfiena-link", "beacon-surfiena"];
const sshOptions = [
  "-o",
  "BatchMode=yes",
  "-o",
  "StrictHostKeyChecking=yes",
  "-o",
  "ConnectTimeout=3",
];
const command = process.argv[2] ?? "status";
if (
  !["status", "keep"].includes(command) ||
  process.argv.length > 3 ||
  !hosts.every((host) => /^[a-z0-9][a-z0-9.-]*$/i.test(host))
) {
  console.error(
    "Usage: node scripts/lab/tunnel.mjs status|keep (LAB_HOST can select an SSH alias)",
  );
  process.exit(2);
}

const stop = new AbortController();
process.once("SIGINT", () => stop.abort());
process.once("SIGTERM", () => stop.abort());

function ssh(args) {
  if (stop.signal.aborted) return Promise.resolve(false);
  return new Promise((resolve) => {
    const child = spawn("ssh", [...sshOptions, ...args], {
      signal: stop.signal,
      stdio: "ignore",
      windowsHide: true,
    });
    child.once("error", () => resolve(false));
    child.once("close", (code) => resolve(code === 0));
  });
}

const remoteHealth = (host) =>
  ssh([host, `curl.exe -fsS --max-time 3 -o NUL ${health}`]);
const localHealth = () =>
  fetch(health, { signal: AbortSignal.timeout(2000) })
    .then((response) => response.ok)
    .catch(() => false);

if (command === "status") {
  const [backend, ...routes] = await Promise.all([
    localHealth(),
    ...hosts.map(remoteHealth),
  ]);
  console.log(`Lab backend: ${backend ? "healthy" : "unreachable"}`);
  for (const [index, host] of hosts.entries())
    console.log(
      `${host}: ${routes[index] ? "backend reachable from laptop" : "backend unreachable from laptop"}`,
    );
  process.exitCode = backend && routes.some(Boolean) ? 0 : 1;
} else {
  let previous;
  const tell = (message) => {
    if (message === previous) return;
    previous = message;
    console.log(message);
  };
  console.log("Keeping the lab tunnel available. Press Ctrl+C to stop.");
  try {
    while (!stop.signal.aborted) {
      if (!(await localHealth())) {
        tell("Waiting for the local lab backend.");
      } else {
        let reachedLaptop = false;
        for (const host of hosts) {
          if (await remoteHealth(host)) {
            reachedLaptop = true;
            tell(`The lab tunnel is already working (checked over ${host}).`);
            break;
          }
          const reachable = await ssh([host, "exit"]);
          if (!reachable || stop.signal.aborted) continue;
          reachedLaptop = true;
          tell(`Opening the lab tunnel through ${host}.`);
          await ssh([
            "-o",
            "ExitOnForwardFailure=yes",
            "-o",
            "ServerAliveInterval=5",
            "-o",
            "ServerAliveCountMax=2",
            "-N",
            "-R",
            `${endpoint}:${endpoint}`,
            host,
          ]);
          if (!stop.signal.aborted) tell("Lab tunnel closed. Trying again.");
        }
        if (!reachedLaptop && !stop.signal.aborted)
          tell("Waiting for the laptop's SSH connection.");
      }
      await pause(3000, undefined, { signal: stop.signal });
    }
  } catch (error) {
    if (!stop.signal.aborted) throw error;
  }
}

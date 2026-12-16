import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const supervisedServers = new WeakSet();
const supervisor = fileURLToPath(new URL("./e2e-server-supervisor.mjs", import.meta.url));

export const spawnServer = (command, args, options) => {
  const detached = process.platform !== "win32";
  const spawnOptions = { stdio: "inherit", ...options, detached };
  if (!detached) return spawn(command, args, spawnOptions);

  const server = spawn(process.execPath, [supervisor, command, ...args], spawnOptions);
  supervisedServers.add(server);
  return server;
};

// Detached servers no longer receive terminal signals directly.
export const cleanupOnSignals = (cleanup, signals) => {
  if (process.platform === "win32") return;
  for (const signal of signals) {
    process.once(signal, () => {
      cleanup(signal)
        .catch(console.error)
        .finally(() => process.kill(process.pid, signal));
    });
  }
};

// Lines of "pid ppid" from Linux's procfs, for when `ps` is missing or fails.
const procTable = () =>
  readdirSync("/proc")
    .filter((entry) => /^\d+$/.test(entry))
    .map((pid) => {
      try {
        const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
        // The command name in parentheses can hold spaces; the parent PID is the
        // second field after it.
        return `${pid} ${stat.slice(stat.lastIndexOf(")") + 2).split(" ")[1]}`;
      } catch {
        return ""; // It exited, or its stat file is unreadable.
      }
    })
    .join("\n");

const descendantsOf = (pid, platform) => {
  let table;
  try {
    table = execFileSync("ps", ["-A", "-o", "pid=", "-o", "ppid="], { encoding: "utf8" });
  } catch {
    if (platform !== "linux") return null;
    try {
      table = procTable();
      if (!table.trim()) return null;
    } catch {
      return null;
    }
  }
  const childrenOf = new Map();
  for (const line of table.split("\n")) {
    if (!line.trim()) continue;
    const [child, parent] = line.trim().split(/\s+/).map(Number);
    childrenOf.set(parent, [...(childrenOf.get(parent) ?? []), child]);
  }
  const descendants = [];
  const queue = [pid];
  while (queue.length > 0) {
    for (const child of childrenOf.get(queue.shift()) ?? []) {
      descendants.push(child);
      queue.push(child);
    }
  }
  return descendants;
};

// Signals the server and, on Linux and macOS, every process under it.
// Signalling only the direct child can leave the runner waiting forever: a pnpm
// that hands off to the `packageManager` version waits for it synchronously and
// doesn't pass the signal on (pnpm/pnpm#9948).
export const stopServer = async (server, signal, platform = process.platform) => {
  if (server.exitCode !== null || server.signalCode !== null) {
    return;
  }
  const descendants = platform === "win32" ? [] : descendantsOf(server.pid, platform);
  const exited = once(server, "exit");
  // The supervisor stays alive until the launcher exits. It forwards the signal
  // to its group when discovery cannot supply descendants to signal directly.
  if (!supervisedServers.has(server) || !descendants?.length) server.kill(signal);
  for (const pid of descendants ?? []) {
    try {
      process.kill(pid, signal);
    } catch {
      // It exited after `ps` listed it.
    }
  }
  await exited;
};

import { spawn } from "node:child_process";
import { once } from "node:events";

export const spawnServer = (command, args, options) =>
  spawn(command, args, { stdio: "inherit", ...options, detached: process.platform !== "win32" });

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

const stopServerOnce = async (server, signal, platform) => {
  const running = server.exitCode === null && server.signalCode === null;
  if (platform === "win32") {
    if (!running) return;
    const exited = once(server, "exit");
    server.kill(signal);
    await exited;
    return;
  }

  if (!(server.pid > 1)) return;
  // The group can outlive its launcher, but a delayed first cleanup can hit a reused group ID.
  try {
    process.kill(-server.pid, signal);
  } catch (error) {
    if (error.code !== "ESRCH") throw error;
  }
  if (running) await once(server, "exit");
};

const serverStops = new WeakMap();

export const stopServer = (server, signal, platform = process.platform) => {
  let stopped = serverStops.get(server);
  if (!stopped) {
    stopped = stopServerOnce(server, signal, platform);
    serverStops.set(server, stopped);
  }
  return stopped;
};

import { spawn } from "node:child_process";

// The supervisor is still alive, so its process-group ID cannot be reused.
const signalGroup = (signal) => process.kill(-process.pid, signal);

const groupSignals = new Set();
const stopGroup = (signal) => {
  if (groupSignals.has(signal)) return;
  groupSignals.add(signal);
  signalGroup(signal);
};

for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) {
  process.on(signal, () => stopGroup(signal));
}

const [command, ...args] = process.argv.slice(2);
const launcher = spawn(command, args, { stdio: "inherit" });
launcher.once("exit", (code) => {
  signalGroup("SIGTERM");
  process.exit(code ?? 1);
});
launcher.once("error", (error) => {
  console.error(error);
  process.exit(1);
});

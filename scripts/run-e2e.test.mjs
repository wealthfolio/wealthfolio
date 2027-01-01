import assert from "node:assert/strict";
import { EventEmitter, once } from "node:events";
import test from "node:test";
import { setTimeout } from "node:timers/promises";
import { spawnServer, stopServer } from "./e2e-server.mjs";
import { splitWorkersArg, waitForBackend, waitForServer } from "./run-e2e.mjs";

const BACKEND_URL = "http://127.0.0.1:8188";
const runningServer = { exitCode: null };

// A backend without a web build: the API answers, `/` has no index.html.
const withBackendWithoutWebBuild = async (callback) => {
  const originalFetch = globalThis.fetch;
  const requested = [];
  globalThis.fetch = async (url) => {
    requested.push(url);
    return { ok: url === `${BACKEND_URL}/api/v1/healthz` };
  };
  try {
    await callback(requested);
  } finally {
    globalThis.fetch = originalFetch;
  }
};

test("the backend counts as ready without a web build", async () => {
  await withBackendWithoutWebBuild(async (requested) => {
    for (const url of [BACKEND_URL, `${BACKEND_URL}/`]) {
      await waitForBackend(url, runningServer, { timeout: 100, interval: 1 });
    }
    assert.deepEqual(requested, [`${BACKEND_URL}/api/v1/healthz`, `${BACKEND_URL}/api/v1/healthz`]);
  });
});

test("a timeout names the URL that was polled", async () => {
  await withBackendWithoutWebBuild(async () => {
    await assert.rejects(waitForServer(BACKEND_URL, runningServer, { timeout: 20, interval: 1 }), {
      message: `Timed out waiting for ${BACKEND_URL}/`,
    });
  });
});

// Like a pnpm that hands off to the pinned version: it waits on its child
// synchronously and doesn't pass a signal on.
const handoff = (childScript) => `
  process.on("SIGINT", () => {});
  process.on("SIGTERM", () => {});
  require("node:child_process").spawnSync(process.execPath, [
    "-e",
    ${JSON.stringify(childScript)},
  ], { stdio: "inherit" });
`;

const cleanupFixture = (server) => {
  try {
    // Killing the whole group also reaches children that have not reported their PID.
    if (server.pid > 1 && server.exitCode === null && server.signalCode === null) {
      process.kill(-server.pid, "SIGKILL");
    }
  } catch (error) {
    if (error.code !== "ESRCH") throw error;
  } finally {
    server.stdin?.destroy();
  }
};

test(
  "stopping a server reaches a child its launcher doesn't signal",
  { skip: process.platform === "win32", timeout: 10_000 },
  async (t) => {
    const childScript = `
      process.stdin.on("end", () => process.exit(0)).resume();
      console.log(String(process.pid));
    `;
    const server = spawnServer(process.execPath, ["-e", handoff(childScript)], {
      stdio: ["pipe", "pipe", "inherit"],
    });
    try {
      const [output] = await once(server.stdout, "data", { signal: t.signal });
      const childPid = Number(String(output).trim());
      assert.ok(Number.isInteger(childPid) && childPid > 1);
      const stopped = await Promise.race([
        stopServer(server, "SIGINT").then(() => true),
        setTimeout(5000, false, { ref: false }),
      ]);
      assert.equal(stopped, true, "server cleanup hung");
      assert.throws(() => process.kill(childPid, 0), { code: "ESRCH" });
    } finally {
      cleanupFixture(server);
    }
  },
);

test(
  "stopping a server reaches the group after its launcher exits",
  { skip: process.platform === "win32", timeout: 10_000 },
  async (t) => {
    const childScript = `
      process.on("SIGTERM", () => process.stdout.write("stopped\\n", () => process.exit(0)));
      console.log(String(process.pid));
      setTimeout(() => process.exit(1), 15000);
    `;
    const server = spawnServer(process.execPath, ["-e", handoff(childScript)], {
      stdio: ["ignore", "pipe", "inherit"],
    });
    let childPid;
    try {
      const [ready] = await once(server.stdout, "data", { signal: t.signal });
      const pid = Number(String(ready).trim());
      assert.ok(Number.isInteger(pid) && pid > 1);
      childPid = pid;
      const exited = once(server, "exit", { signal: t.signal });
      server.kill("SIGKILL");
      assert.deepEqual(await exited, [null, "SIGKILL"]);
      process.kill(childPid, 0);

      const [[output]] = await Promise.all([
        once(server.stdout, "data", { signal: t.signal }),
        stopServer(server, "SIGTERM"),
      ]);
      assert.equal(String(output).trim(), "stopped");
      childPid = undefined;
    } finally {
      if (childPid) {
        try {
          process.kill(childPid, "SIGKILL");
        } catch (error) {
          if (error.code !== "ESRCH") throw error;
        }
      }
      cleanupFixture(server);
    }
  },
);

test("repeated POSIX cleanup shares the first promise and signals the group once", async (t) => {
  const server = new EventEmitter();
  server.pid = 12345;
  server.exitCode = null;
  server.signalCode = null;
  const kill = t.mock.method(process, "kill", () => true);

  const first = stopServer(server, "SIGINT", "linux");
  const second = stopServer(server, "SIGTERM", "linux");
  assert.equal(second, first);
  assert.equal(kill.mock.callCount(), 1);
  assert.deepEqual(kill.mock.calls[0].arguments, [-server.pid, "SIGINT"]);

  server.exitCode = 0;
  server.emit("exit", 0, null);
  await first;
  assert.equal(stopServer(server, "SIGTERM", "linux"), first);
  assert.equal(kill.mock.callCount(), 1);
});

test("Windows cleanup signals the direct child and waits for its exit", async (t) => {
  const server = new EventEmitter();
  server.exitCode = null;
  server.signalCode = null;
  const kill = t.mock.fn();
  server.kill = kill;

  const stopped = stopServer(server, "SIGTERM", "win32");
  assert.equal(kill.mock.callCount(), 1);
  assert.deepEqual(kill.mock.calls[0].arguments, ["SIGTERM"]);
  const finished = await Promise.race([stopped.then(() => true), setTimeout(0, false)]);
  assert.equal(finished, false);

  server.exitCode = 0;
  server.emit("exit", 0, null);
  await stopped;
  await stopServer(server, "SIGTERM", "win32");
  assert.equal(kill.mock.callCount(), 1);
});

test("a --workers argument sets the server count and leaves the rest", () => {
  assert.deepEqual(splitWorkersArg(["--workers", "2", "e2e/a.spec.ts"]), {
    workers: 2,
    rest: ["e2e/a.spec.ts"],
  });
  assert.deepEqual(splitWorkersArg(["--workers=3", "--headed"]), {
    workers: 3,
    rest: ["--headed"],
  });
  assert.deepEqual(splitWorkersArg(["-j", "1"]), { workers: 1, rest: [] });
  assert.deepEqual(splitWorkersArg(["--ui"]), { workers: undefined, rest: ["--ui"] });
});

test("a worker count that isn't a whole number is rejected", () => {
  for (const args of [["--workers=50%"], ["--workers", "50%"], ["-j", "2.5"], ["--workers"]]) {
    assert.throws(() => splitWorkersArg(args), /--workers takes a whole number of workers/);
  }
});

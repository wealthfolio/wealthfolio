import assert from "node:assert/strict";
import { once } from "node:events";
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
const handoff = (childScript, separateGroup = false) => `
  process.on("SIGINT", () => {});
  process.on("SIGTERM", () => {});
  require("node:child_process").spawnSync(process.execPath, [
    "-e",
    ${JSON.stringify(childScript)},
  ], { stdio: "inherit", detached: ${separateGroup} });
`;

const killFixtureProcess = (pid) => {
  try {
    process.kill(pid, "SIGKILL");
  } catch (error) {
    if (error.code !== "ESRCH") throw error;
  }
};

const cleanupFixture = (server, childPid) => {
  try {
    // Killing just the supervisor leaves the launcher blocked in spawnSync.
    if (server.pid > 1 && server.exitCode === null && server.signalCode === null) {
      killFixtureProcess(-server.pid);
    }
    if (childPid) killFixtureProcess(childPid);
  } finally {
    // A child in a separate process group can outlive the group kill before it reports its PID.
    server.stdin?.destroy();
  }
};

const stopsTheChild = async (t, { separateGroup = true, signal = "SIGINT", platform } = {}) => {
  const childScript = `
    process.stdin.on("end", () => process.exit(0)).resume();
    console.log(process.pid);
  `;
  const server = spawnServer(process.execPath, ["-e", handoff(childScript, separateGroup)], {
    stdio: ["pipe", "pipe", "inherit"],
  });
  let childPid;
  try {
    const [output] = await once(server.stdout, "data", { signal: t.signal });
    childPid = Number(String(output).trim());
    const stopped = await Promise.race([
      stopServer(server, signal, platform).then(() => true),
      setTimeout(5000, false, { ref: false }),
    ]);
    assert.equal(stopped, true);
    assert.throws(() => process.kill(childPid, 0), { code: "ESRCH" });
    childPid = undefined;
  } finally {
    cleanupFixture(server, childPid);
  }
};

test(
  "stopping a server reaches a child its launcher doesn't signal",
  { skip: process.platform === "win32", timeout: 10_000 },
  stopsTheChild,
);

const withoutPs = (run) => async (t) => {
  const path = process.env.PATH;
  // An empty PATH leaves `ps` unfound; the server is spawned by absolute path.
  process.env.PATH = "";
  try {
    await run(t);
  } finally {
    if (path === undefined) delete process.env.PATH;
    else process.env.PATH = path;
  }
};

test(
  "stopping a server reaches that child on Linux without ps",
  { skip: process.platform !== "linux", timeout: 10_000 },
  withoutPs(stopsTheChild),
);

test(
  "stopping a server reaches that child without ps or procfs",
  { skip: process.platform === "win32", timeout: 10_000 },
  withoutPs((t) =>
    stopsTheChild(t, { separateGroup: false, signal: "SIGTERM", platform: "darwin" }),
  ),
);

test(
  "cleanup reaches a surviving child after fallback SIGINT and launcher death",
  { skip: process.platform === "win32", timeout: 10_000 },
  withoutPs(async (t) => {
    const childScript = `
      const launcherPid = process.ppid;
      process.on("SIGINT", () => console.log("interrupted"));
      process.on("SIGTERM", () => {
        const status = process.ppid === launcherPid ? "launcher alive" : "launcher exited";
        process.stdout.write(status + "\\n", () => process.exit(0));
      });
      console.log(process.pid, launcherPid);
      setInterval(() => {}, 1000);
    `;
    const server = spawnServer(process.execPath, ["-e", handoff(childScript)], {
      stdio: ["ignore", "pipe", "inherit"],
    });
    let childPid;
    try {
      const [ready] = await once(server.stdout, "data", { signal: t.signal });
      const [pid, launcherPid] = String(ready).trim().split(" ").map(Number);
      assert.ok(Number.isInteger(pid) && pid > 1);
      childPid = pid;
      assert.ok(Number.isInteger(launcherPid) && launcherPid > 1);
      const interrupted = once(server.stdout, "data", { signal: t.signal });
      await Promise.all([
        stopServer(server, "SIGINT", "darwin"),
        interrupted.then(async ([output]) => {
          assert.equal(String(output).trim(), "interrupted");
          const [[stopped]] = await Promise.all([
            once(server.stdout, "data", { signal: t.signal }),
            Promise.resolve().then(() => process.kill(launcherPid, "SIGKILL")),
          ]);
          assert.equal(String(stopped).trim(), "launcher exited");
        }),
      ]);
      childPid = undefined;
    } finally {
      cleanupFixture(server, childPid);
    }
  }),
);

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

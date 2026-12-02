// @vitest-environment jsdom
import { expect, it, vi } from "vitest";

const { profileFetchMock } = vi.hoisted(() => ({ profileFetchMock: vi.fn() }));

vi.mock("./core", () => ({ logger: { warn: vi.fn() }, EVENTS_ENDPOINT: "/api/v1/events/stream" }));
vi.mock("@/features/profiles/session", () => ({
  profileScope: () => "scope",
  matchesProfileScope: () => true,
  profileFetch: profileFetchMock,
}));

interface OpenStream {
  response: Response;
  enqueue: (chunk: string) => void;
  fail: (error: unknown) => void;
  close: () => void;
}

/** A Response whose body the test drives, aborted when the fetch signal fires. */
function openStream(status = 200): OpenStream {
  let controller!: ReadableStreamDefaultController<Uint8Array>;
  const stream = new ReadableStream<Uint8Array>({
    start(c) {
      controller = c;
    },
  });
  const encoder = new TextEncoder();
  return {
    response: new Response(stream, { status }),
    enqueue: (chunk: string) => controller.enqueue(encoder.encode(chunk)),
    fail: (error: unknown) => controller.error(error),
    close: () => controller.close(),
  };
}

function mockStreamResponse(stream: OpenStream, init?: RequestInit): Response {
  const signal = (init?.signal ?? null) as AbortSignal | null;
  if (signal) {
    if (signal.aborted) stream.fail(new DOMException("Aborted", "AbortError"));
    else
      signal.addEventListener(
        "abort",
        () => stream.fail(new DOMException("Aborted", "AbortError")),
        { once: true },
      );
  }
  return stream.response;
}

it("announces recovery after an interrupted event stream, without announcing the initial connection", async () => {
  vi.useFakeTimers();
  const reconnected = vi.fn();
  const errored = vi.fn();
  window.addEventListener("wealthfolio:event-stream-reconnected", reconnected);
  window.addEventListener("wealthfolio:event-stream-error", errored);
  const first = openStream();
  const second = openStream();
  profileFetchMock
    .mockImplementationOnce((_url: string, init?: RequestInit) =>
      Promise.resolve(mockStreamResponse(first, init)),
    )
    .mockImplementationOnce((_url: string, init?: RequestInit) =>
      Promise.resolve(mockStreamResponse(second, init)),
    );
  try {
    const { listenPortfolioUpdateStart } = await import("./events");
    const unlisten = await listenPortfolioUpdateStart(() => {});
    await vi.advanceTimersByTimeAsync(0);
    expect(reconnected).not.toHaveBeenCalled();
    expect(errored).not.toHaveBeenCalled();
    first.fail(new Error("boom"));
    await vi.advanceTimersByTimeAsync(0);
    expect(errored).toHaveBeenCalledOnce();
    // The 1s backoff fires the retry, whose open announces the recovery.
    await vi.advanceTimersByTimeAsync(1100);
    expect(reconnected).toHaveBeenCalledOnce();
    expect(profileFetchMock).toHaveBeenCalledTimes(2);
    await unlisten();
  } finally {
    window.removeEventListener("wealthfolio:event-stream-reconnected", reconnected);
    window.removeEventListener("wealthfolio:event-stream-error", errored);
    vi.useRealTimers();
    profileFetchMock.mockReset();
  }
});

it("forwards goal summary IDs through the fetch-based SSE bridge", async () => {
  const stream = openStream();
  profileFetchMock.mockImplementation((_url: string, init?: RequestInit) =>
    Promise.resolve(mockStreamResponse(stream, init)),
  );
  try {
    const { listenGoalSummariesUpdated } = await import("./events");
    const handler = vi.fn();
    const unlisten = await listenGoalSummariesUpdated(handler);
    await Promise.resolve();
    // Keep-alive comments carry no event and must not dispatch.
    stream.enqueue(": keep-alive\n\n");
    stream.enqueue(
      'event: goal:summaries-updated\ndata: {"goalIds":["goal-1"],"inputsChanged":false}\n\n',
    );
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(handler).toHaveBeenCalledWith(
      expect.objectContaining({ payload: { goalIds: ["goal-1"], inputsChanged: false } }),
    );
    expect(handler).toHaveBeenCalledTimes(1);
    expect(profileFetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/api/v1/events/stream?profileScope=scope"),
      expect.objectContaining({ signal: expect.any(AbortSignal) }),
    );
    await unlisten();
  } finally {
    profileFetchMock.mockReset();
  }
});

it("announces an auth failure once and retries silently instead of looping refetches", async () => {
  vi.useFakeTimers();
  const errored = vi.fn();
  window.addEventListener("wealthfolio:event-stream-error", errored);
  profileFetchMock.mockResolvedValue(new Response("unauthorized", { status: 401 }));
  try {
    const { listenPortfolioUpdateStart } = await import("./events");
    const unlisten = await listenPortfolioUpdateStart(() => {});
    await vi.advanceTimersByTimeAsync(0);
    expect(errored).toHaveBeenCalledOnce();
    // Backoff 1s then 2s: two more attempts, both 401, neither re-announced.
    await vi.advanceTimersByTimeAsync(3500);
    expect(profileFetchMock.mock.calls.length).toBeGreaterThanOrEqual(3);
    expect(errored).toHaveBeenCalledOnce();
    await unlisten();
  } finally {
    window.removeEventListener("wealthfolio:event-stream-error", errored);
    vi.useRealTimers();
    profileFetchMock.mockReset();
  }
});

it("grows the reconnect delay when the server keeps closing the stream at once", async () => {
  vi.useFakeTimers();
  // Every attempt answers HTTP 200 and then closes the body at once.
  profileFetchMock.mockImplementation((_url: string, init?: RequestInit) => {
    const stream = openStream();
    stream.close();
    return Promise.resolve(mockStreamResponse(stream, init));
  });
  try {
    const { listenPortfolioUpdateStart } = await import("./events");
    const unlisten = await listenPortfolioUpdateStart(() => {});
    await vi.advanceTimersByTimeAsync(0);
    // Attempts at t=0 (1s delay), t=1s (2s delay), t=3s (4s delay): 3 calls
    // in 3.5s. Resetting on headers alone would give 1s delays and 4 calls.
    await vi.advanceTimersByTimeAsync(3500);
    expect(profileFetchMock.mock.calls.length).toBe(3);
    await unlisten();
  } finally {
    vi.useRealTimers();
    profileFetchMock.mockReset();
  }
});

it("restores the initial reconnect delay after a stable connection", async () => {
  vi.useFakeTimers();
  const shortLived = openStream();
  const stable = openStream();
  const next = openStream();
  profileFetchMock
    .mockImplementationOnce((_url: string, init?: RequestInit) =>
      Promise.resolve(mockStreamResponse(shortLived, init)),
    )
    .mockImplementationOnce((_url: string, init?: RequestInit) =>
      Promise.resolve(mockStreamResponse(stable, init)),
    )
    .mockImplementationOnce((_url: string, init?: RequestInit) =>
      Promise.resolve(mockStreamResponse(next, init)),
    );
  try {
    const { listenPortfolioUpdateStart } = await import("./events");
    const unlisten = await listenPortfolioUpdateStart(() => {});
    await vi.advanceTimersByTimeAsync(0);
    // Close the first stream quickly: the retry is scheduled after the
    // initial 1s delay and the backoff grows to 2s.
    shortLived.close();
    await vi.advanceTimersByTimeAsync(1100);
    expect(profileFetchMock.mock.calls.length).toBe(2);
    // The second stream stays open for 31s: a stable connection, so the
    // backoff resets to the initial 1s delay.
    await vi.advanceTimersByTimeAsync(31000);
    stable.close();
    // The next request starts after the reset 1s delay — before the grown
    // 2s backoff would expire. Without the reset this assertion fails.
    await vi.advanceTimersByTimeAsync(1100);
    expect(profileFetchMock.mock.calls.length).toBe(3);
    await unlisten();
  } finally {
    vi.useRealTimers();
    profileFetchMock.mockReset();
  }
});

it("does not dispatch buffered frames to a replacement listener after teardown", async () => {
  const stream = openStream();
  profileFetchMock.mockImplementation((_url: string, init?: RequestInit) =>
    Promise.resolve(mockStreamResponse(stream, init)),
  );
  let unlistenReplacement: (() => Promise<void>) | undefined;
  try {
    const { listenPortfolioUpdateStart } = await import("./events");
    const first = vi.fn();
    const replacement = vi.fn();
    let unlistenFirst!: () => Promise<void>;
    unlistenFirst = await listenPortfolioUpdateStart(() => {
      first();
      void unlistenFirst();
      void listenPortfolioUpdateStart(replacement).then((unlisten) => {
        unlistenReplacement = unlisten;
      });
    });
    await Promise.resolve();
    // One chunk carrying two frames: the first unsubscribes and subscribes
    // the replacement, the second must never reach it.
    stream.enqueue(
      "event: portfolio:update-start\ndata: 1\n\nevent: portfolio:update-start\ndata: 2\n\n",
    );
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(first).toHaveBeenCalledTimes(1);
    expect(replacement).not.toHaveBeenCalled();
  } finally {
    await unlistenReplacement?.();
    profileFetchMock.mockReset();
  }
});

it("announces a PROFILE_AUTH_REQUIRED fetch failure once and retries silently", async () => {
  vi.useFakeTimers();
  const errored = vi.fn();
  window.addEventListener("wealthfolio:event-stream-error", errored);
  profileFetchMock.mockRejectedValue(new Error("PROFILE_AUTH_REQUIRED"));
  try {
    const { listenPortfolioUpdateStart } = await import("./events");
    const unlisten = await listenPortfolioUpdateStart(() => {});
    await vi.advanceTimersByTimeAsync(0);
    expect(errored).toHaveBeenCalledOnce();
    // Backoff 1s then 2s: two more attempts, both rejected, neither re-announced.
    await vi.advanceTimersByTimeAsync(3500);
    expect(profileFetchMock.mock.calls.length).toBeGreaterThanOrEqual(3);
    expect(errored).toHaveBeenCalledOnce();
    await unlisten();
  } finally {
    window.removeEventListener("wealthfolio:event-stream-error", errored);
    vi.useRealTimers();
    profileFetchMock.mockReset();
  }
});

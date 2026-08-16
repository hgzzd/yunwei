import { describe, expect, it, vi } from "vitest";
import type { InputObservationV3, PointerSessionAckV3, PointerSessionCloseV3, PointerSessionOpenV3 } from "./runtime-protocol";
import { PointerSessionController, type PointerSessionPoint } from "./pointer-session-controller";
import fixture from "../tests/fixtures/protocol/activity-interaction-v3.json";

function accepted(open: PointerSessionOpenV3): PointerSessionAckV3 {
  return {
    protocolVersion: 3, sequence: open.sequence + 1, sessionId: open.sessionId,
    accepted: true, sessionEpoch: 9, dragThresholdXLogical: 4,
    dragThresholdYLogical: 5, outcome: "accepted",
  };
}

it("keeps only the latest pre-ack move and emits one session-bound drag start", async () => {
  let resolveAck!: (ack: PointerSessionAckV3) => void;
  const opens: PointerSessionOpenV3[] = [];
  const observations: InputObservationV3[] = [];
  const controller = new PointerSessionController({
    open: (request) => {
      opens.push(request);
      return new Promise((resolve) => { resolveAck = resolve; });
    },
    observe: async (observation) => { observations.push(observation); },
    close: async () => undefined,
  });

  const opening = controller.pointerDown({ pointerId: 7, xLogical: 10, yLogical: 10, occurredAtMs: 100 });
  controller.pointerMove({ pointerId: 7, xLogical: 12, yLogical: 12, occurredAtMs: 110 });
  controller.pointerMove({ pointerId: 7, xLogical: 18, yLogical: 16, occurredAtMs: 120 });
  resolveAck(accepted(opens[0]!));
  await opening;

  expect(observations).toEqual([{
    protocolVersion: 3, sequence: 3, kind: "dragStarted", sessionId: 1,
    pointerId: 7, sessionSequence: 1, metrics: null,
  }]);
  controller.pointerMove({ pointerId: 7, xLogical: 30, yLogical: 30, occurredAtMs: 130 });
  expect(observations).toHaveLength(1);
});

it("serializes drag start before a same-turn close", async () => {
  let releaseObservation!: () => void;
  const calls: string[] = [];
  const controller = new PointerSessionController({
    open: async (request) => accepted(request),
    observe: async () => {
      calls.push("dragStarted");
      await new Promise<void>((resolve) => { releaseObservation = resolve; });
    },
    close: async () => { calls.push("close"); },
  });
  await controller.pointerDown({ pointerId: 11, xLogical: 0, yLogical: 0, occurredAtMs: 1 });
  controller.pointerMove({ pointerId: 11, xLogical: 10, yLogical: 0, occurredAtMs: 2 });
  controller.pointerUp({ pointerId: 11, xLogical: 10, yLogical: 0, occurredAtMs: 3 });
  await Promise.resolve();

  expect(calls).toEqual(["dragStarted"]);
  expect(controller.isActive()).toBe(true);
  releaseObservation();
  await Promise.resolve();
  await Promise.resolve();
  expect(calls).toEqual(["dragStarted", "close"]);
  expect(controller.isActive()).toBe(true);
});

it("cancels and clears a drag when required DragStarted delivery fails", async () => {
  const closes: PointerSessionCloseV3[] = [];
  const ended: number[] = [];
  const controller = new PointerSessionController({
    open: async (request) => accepted(request),
    observe: async () => { throw new Error("bridge unavailable"); },
    close: async (close) => { closes.push(close); },
  }, { ended: (pointerId) => { ended.push(pointerId); } });

  await controller.pointerDown({ pointerId: 12, xLogical: 0, yLogical: 0, occurredAtMs: 1 });
  controller.pointerMove({ pointerId: 12, xLogical: 10, yLogical: 0, occurredAtMs: 2 });
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();

  expect(controller.isActive()).toBe(false);
  expect(closes).toHaveLength(1);
  expect(closes[0]?.reason).toBe("cancelled");
  expect(ended).toEqual([12]);
});

it("preserves a pre-ack release and closes instead of starting a drag", async () => {
  const testCase = fixture.pointerSession.adversarialCases.find(
    (candidate) => candidate.name === "quick-release-before-ack",
  )! as { pointerId: number; down: number[]; up: number[]; expectedCloseReason: "released" };
  let resolveAck!: (ack: PointerSessionAckV3) => void;
  const closes: PointerSessionCloseV3[] = [];
  let request!: PointerSessionOpenV3;
  const controller = new PointerSessionController({
    open: (open) => {
      request = open;
      return new Promise((resolve) => { resolveAck = resolve; });
    },
    observe: async () => undefined,
    close: async (close) => { closes.push(close); },
  });

  const [downX, downY, downAt] = testCase.down!;
  const [upX, upY, upAt] = testCase.up!;
  const opening = controller.pointerDown({ pointerId: testCase.pointerId!, xLogical: downX!, yLogical: downY!, occurredAtMs: downAt! });
  controller.pointerUp({ pointerId: testCase.pointerId!, xLogical: upX!, yLogical: upY!, occurredAtMs: upAt! });
  resolveAck(accepted(request));
  await opening;

  expect(closes).toEqual([{
    protocolVersion: 3, sequence: 3, sessionId: 1, pointerId: testCase.pointerId,
    reason: testCase.expectedCloseReason,
  }]);
});

it("resolves a pre-ack release as a click only after Rust thresholds are known", async () => {
  let resolveAck!: (ack: PointerSessionAckV3) => void;
  let request!: PointerSessionOpenV3;
  const clicks: Array<{ downX: number; upX: number }> = [];
  const controller = new PointerSessionController({
    open: (open) => {
      request = open;
      return new Promise((resolve) => { resolveAck = resolve; });
    },
    observe: async () => undefined,
    close: async () => undefined,
  }, {
    click: (down, up) => { clicks.push({ downX: down.xLogical, upX: up.xLogical }); },
  });

  const opening = controller.pointerDown({ pointerId: 8, xLogical: 10, yLogical: 10, occurredAtMs: 10 });
  controller.pointerUp({ pointerId: 8, xLogical: 12, yLogical: 13, occurredAtMs: 20 });
  expect(clicks).toEqual([]);
  resolveAck(accepted(request));
  await opening;
  await Promise.resolve();

  expect(clicks).toEqual([{ downX: 10, upX: 12 }]);
});

it("delivers a click only after Rust has closed the authoritative session", async () => {
  let releaseClose!: () => void;
  const calls: string[] = [];
  const controller = new PointerSessionController({
    open: async (request) => accepted(request),
    observe: async () => undefined,
    close: async () => {
      calls.push("close-start");
      await new Promise<void>((resolve) => { releaseClose = resolve; });
      calls.push("close-done");
    },
  }, { click: () => { calls.push("click"); } });

  await controller.pointerDown({ pointerId: 30, xLogical: 10, yLogical: 10, occurredAtMs: 1 });
  controller.pointerUp({ pointerId: 30, xLogical: 11, yLogical: 11, occurredAtMs: 2 });
  await Promise.resolve();
  expect(calls).toEqual(["close-start"]);
  expect(controller.isActive()).toBe(true);

  releaseClose();
  await Promise.resolve();
  await Promise.resolve();
  expect(calls).toEqual(["close-start", "close-done", "click"]);
  expect(controller.isActive()).toBe(false);
});

it("never resolves a released gesture beyond the Rust threshold as a click", async () => {
  const clicks: PointerSessionPoint[] = [];
  const controller = new PointerSessionController({
    open: async (request) => accepted(request),
    observe: async () => undefined,
    close: async () => undefined,
  }, {
    click: (_down, up) => { clicks.push(up); },
  });

  await controller.pointerDown({ pointerId: 9, xLogical: 10, yLogical: 10, occurredAtMs: 10 });
  controller.pointerUp({ pointerId: 9, xLogical: 30, yLogical: 10, occurredAtMs: 20 });

  expect(clicks).toEqual([]);
});

it("rejects invalid or late acknowledgements and never treats bridge failure as success", async () => {
  const observations: InputObservationV3[] = [];
  const rejected = new PointerSessionController({
    open: async (request) => ({
      protocolVersion: 3, sequence: request.sequence + 1, sessionId: request.sessionId,
      accepted: false, outcome: "timeout",
    }),
    observe: async (observation) => { observations.push(observation); },
    close: async () => undefined,
  });
  await rejected.pointerDown({ pointerId: 1, xLogical: 0, yLogical: 0, occurredAtMs: 1 });
  rejected.pointerMove({ pointerId: 1, xLogical: 20, yLogical: 20, occurredAtMs: 2 });

  const failed = new PointerSessionController({
    open: async () => { throw new Error("bridge unavailable"); },
    observe: async (observation) => { observations.push(observation); },
    close: async () => undefined,
  });
  await expect(failed.pointerDown({ pointerId: 2, xLogical: 0, yLogical: 0, occurredAtMs: 3 }))
    .resolves.toBeUndefined();
  failed.pointerMove({ pointerId: 2, xLogical: 20, yLogical: 20, occurredAtMs: 4 });

  expect(observations).toEqual([]);
  expect(rejected.isActive()).toBe(false);
  expect(failed.isActive()).toBe(false);
});

it("ends at the 250ms client deadline and closes a later accepted Rust session", async () => {
  vi.useFakeTimers();
  try {
    let resolveAck!: (ack: PointerSessionAckV3) => void;
    let request!: PointerSessionOpenV3;
    const closes: PointerSessionCloseV3[] = [];
    const controller = new PointerSessionController({
      open: (open) => {
        request = open;
        return new Promise((resolve) => { resolveAck = resolve; });
      },
      observe: async () => undefined,
      close: async (close) => { closes.push(close); },
    });

    const opening = controller.pointerDown({
      pointerId: 31, xLogical: 10, yLogical: 10, occurredAtMs: 1,
    });
    await vi.advanceTimersByTimeAsync(249);
    expect(controller.isActive()).toBe(true);

    await vi.advanceTimersByTimeAsync(1);
    await opening;
    expect(controller.isActive()).toBe(false);
    expect(closes).toEqual([]);

    resolveAck(accepted(request));
    await Promise.resolve();
    await Promise.resolve();
    expect(closes).toEqual([{
      protocolVersion: 3,
      sequence: 3,
      sessionId: 1,
      pointerId: 31,
      reason: "timeout",
    }]);
  } finally {
    vi.useRealTimers();
  }
});

describe("lost capture", () => {
  it("does not cancel an accepted drag", async () => {
    const closes: PointerSessionCloseV3[] = [];
    const controller = new PointerSessionController({
      open: async (request) => accepted(request),
      observe: async () => undefined,
      close: async (close) => { closes.push(close); },
    });
    await controller.pointerDown({ pointerId: 5, xLogical: 0, yLogical: 0, occurredAtMs: 1 });
    controller.pointerMove({ pointerId: 5, xLogical: 10, yLogical: 10, occurredAtMs: 2 });
    controller.lostPointerCapture(5);
    expect(controller.isDragging()).toBe(true);
    expect(closes).toEqual([]);
  });

  it("clears a captured drag only when Rust reports the matching native release", async () => {
    const ended: number[] = [];
    const controller = new PointerSessionController({
      open: async (request) => accepted(request),
      observe: async () => undefined,
      close: async () => undefined,
    }, { ended: (pointerId) => { ended.push(pointerId); } });
    await controller.pointerDown({ pointerId: 6, xLogical: 0, yLogical: 0, occurredAtMs: 1 });
    controller.pointerMove({ pointerId: 6, xLogical: 10, yLogical: 10, occurredAtMs: 2 });

    controller.authoritativeEnd(999, 6, 9);
    expect(controller.isActive()).toBe(true);
    controller.authoritativeEnd(1, 6, 8);
    expect(controller.isActive()).toBe(true);
    controller.authoritativeEnd(1, 6, 9);

    expect(controller.isActive()).toBe(false);
    expect(ended).toEqual([6]);
  });
});

it("accepts a matching authoritative end for an accepted pending session", async () => {
  const ended: number[] = [];
  const controller = new PointerSessionController({
    open: async (request) => accepted(request),
    observe: async () => undefined,
    close: async () => undefined,
  }, { ended: (pointerId) => { ended.push(pointerId); } });

  await controller.pointerDown({ pointerId: 21, xLogical: 1, yLogical: 1, occurredAtMs: 1 });
  controller.authoritativeEnd(1, 21, 9);

  expect(controller.isActive()).toBe(false);
  expect(ended).toEqual([21]);
});

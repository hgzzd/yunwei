import { describe, expect, it } from "vitest";
import { InputObservationSampler, type RawPointerFact } from "./input-observation-sampler";

const pointer = (
  kind: RawPointerFact["kind"],
  occurredAtMs: number,
  x: number,
  y: number,
  pointerId = 1,
  buttons = 0,
): RawPointerFact => ({ kind, occurredAtMs, pointerId, screenX: x, screenY: y, buttons });

describe("InputObservationSampler", () => {
  it("emits one delayed single click after the repeat window closes", () => {
    const sampler = new InputObservationSampler();

    expect(sampler.observe({ kind: "visibilityChanged", occurredAtMs: 0, visible: true })).toEqual([]);
    expect(sampler.observe(pointer("pointerDown", 10, 20, 30, 1, 1))).toEqual([]);
    expect(sampler.observe(pointer("pointerUp", 40, 20, 30))).toEqual([]);
    expect(sampler.observe({ kind: "tick", occurredAtMs: 389 })).toEqual([]);
    expect(sampler.observe({ kind: "tick", occurredAtMs: 390 })).toEqual([
      { kind: "singleClick", occurredAtMs: 40 },
    ]);
  });

  it("normalizes fractional DOM timestamps to protocol-safe milliseconds", () => {
    const sampler = new InputObservationSampler();
    sampler.observe({ kind: "visibilityChanged", occurredAtMs: 0.2, visible: true });
    sampler.observe(pointer("pointerDown", 10.4, 20, 30, 1, 1));
    sampler.observe(pointer("pointerUp", 20.9, 20, 30));
    expect(sampler.observe({ kind: "tick", occurredAtMs: 370.1 })).toEqual([
      { kind: "singleClick", occurredAtMs: 20 },
    ]);
  });

  it("turns nearby rapid clicks into a capped repeated-click fact", () => {
    const sampler = new InputObservationSampler();
    sampler.observe({ kind: "visibilityChanged", occurredAtMs: 0, visible: true });

    sampler.observe(pointer("pointerDown", 10, 20, 30, 1, 1));
    sampler.observe(pointer("pointerUp", 30, 20, 30));
    sampler.observe(pointer("pointerDown", 180, 28, 34, 1, 1));
    expect(sampler.observe(pointer("pointerUp", 220, 28, 34))).toEqual([
      { kind: "repeatedClick", occurredAtMs: 220, count: 2, durationMs: 190 },
    ]);

    for (let count = 3; count <= 9; count += 1) {
      const at = 220 + (count - 1) * 40;
      sampler.observe(pointer("pointerDown", at - 10, 28, 34, 1, 1));
      expect(sampler.observe(pointer("pointerUp", at, 28, 34))).toEqual([
        { kind: "repeatedClick", occurredAtMs: at, count: Math.min(count, 8), durationMs: at - 30 },
      ]);
    }
  });

  it("keeps spatially separate clicks as two single-click facts", () => {
    const sampler = new InputObservationSampler();
    sampler.observe({ kind: "visibilityChanged", occurredAtMs: 0, visible: true });
    sampler.observe(pointer("pointerDown", 10, 0, 0, 1, 1));
    sampler.observe(pointer("pointerUp", 20, 0, 0));
    sampler.observe(pointer("pointerDown", 100, 30, 0, 1, 1));
    expect(sampler.observe(pointer("pointerUp", 120, 30, 0))).toEqual([
      { kind: "singleClick", occurredAtMs: 20 },
    ]);
    expect(sampler.observe({ kind: "tick", occurredAtMs: 470 })).toEqual([
      { kind: "singleClick", occurredAtMs: 120 },
    ]);
  });

  it("reports hover only after staying within eight pixels for 1200ms", () => {
    const sampler = new InputObservationSampler();
    sampler.observe({ kind: "visibilityChanged", occurredAtMs: 0, visible: true });

    sampler.observe(pointer("pointerMove", 100, 40, 50));
    sampler.observe(pointer("pointerMove", 700, 45, 54));
    expect(sampler.observe({ kind: "tick", occurredAtMs: 1299 })).toEqual([]);
    expect(sampler.observe({ kind: "tick", occurredAtMs: 1300 })).toEqual([
      { kind: "hover", occurredAtMs: 1300, durationMs: 1200 },
    ]);
    expect(sampler.observe({ kind: "tick", occurredAtMs: 1600 })).toEqual([]);

    sampler.observe(pointer("pointerMove", 1700, 60, 54));
    expect(sampler.observe({ kind: "tick", occurredAtMs: 2899 })).toEqual([]);
    expect(sampler.observe({ kind: "tick", occurredAtMs: 2900 })).toEqual([
      { kind: "hover", occurredAtMs: 2900, durationMs: 1200 },
    ]);
  });

  it("cancels hover and petting candidates when the pointer leaves", () => {
    const sampler = new InputObservationSampler();
    sampler.observe({ kind: "visibilityChanged", occurredAtMs: 0, visible: true });
    sampler.observe(pointer("pointerMove", 100, 10, 10));
    sampler.observe(pointer("pointerMove", 300, 50, 10));
    sampler.observe(pointer("pointerLeave", 400, 50, 10));
    expect(sampler.observe({ kind: "tick", occurredAtMs: 1500 })).toEqual([]);
    expect(sampler.observe(pointer("pointerMove", 1600, 10, 10))).toEqual([]);
    expect(sampler.observe(pointer("pointerMove", 1800, 50, 10))).toEqual([]);
    expect(sampler.observe(pointer("pointerMove", 2000, 10, 10))).toEqual([]);
  });

  it("recognizes a slow back-and-forth no-button stroke as petting", () => {
    const sampler = new InputObservationSampler();
    sampler.observe({ kind: "visibilityChanged", occurredAtMs: 0, visible: true });

    expect(sampler.observe(pointer("pointerMove", 100, 10, 10))).toEqual([]);
    expect(sampler.observe(pointer("pointerMove", 300, 50, 10))).toEqual([]);
    expect(sampler.observe(pointer("pointerMove", 500, 10, 10))).toEqual([]);
    expect(sampler.observe(pointer("pointerMove", 700, 50, 10))).toEqual([
      { kind: "petting", occurredAtMs: 700, durationMs: 600, pathLength: 120 },
    ]);
  });

  it("reports one drag start, coalesced moves, and a non-cancelled end", () => {
    const sampler = new InputObservationSampler();
    sampler.observe({ kind: "visibilityChanged", occurredAtMs: 0, visible: true });

    sampler.observe(pointer("pointerDown", 10, 100, 200, 7, 1));
    expect(sampler.observe(pointer("pointerMove", 20, 105, 200, 7, 1))).toEqual([]);
    expect(sampler.observe(pointer("pointerMove", 30, 106, 200, 7, 1))).toEqual([
      { kind: "dragStarted", occurredAtMs: 10, pointerXPhysical: 100, pointerYPhysical: 200 },
    ]);
    expect(sampler.observe(pointer("pointerMove", 40, 120, 215, 7, 1))).toEqual([]);
    expect(sampler.observe(pointer("pointerMove", 45, 125, 218, 8, 1))).toEqual([]);
    expect(sampler.flushDragMove()).toEqual([
      { kind: "dragMoved", occurredAtMs: 40, pointerXPhysical: 120, pointerYPhysical: 215 },
    ]);
    expect(sampler.observe(pointer("pointerUp", 60, 130, 220, 7))).toEqual([
      { kind: "dragEnded", occurredAtMs: 60, pointerXPhysical: 130, pointerYPhysical: 220, cancelled: false },
    ]);
    expect(sampler.flushDragMove()).toEqual([]);
  });

  it("keeps the threshold-crossing move for the first animation frame", () => {
    const sampler = new InputObservationSampler();
    sampler.observe({ kind: "visibilityChanged", occurredAtMs: 0, visible: true });
    sampler.observe(pointer("pointerDown", 10, 100, 200, 7, 1));
    sampler.observe(pointer("pointerMove", 30, 107, 200, 7, 1));

    expect(sampler.flushDragMove()).toEqual([
      { kind: "dragMoved", occurredAtMs: 30, pointerXPhysical: 107, pointerYPhysical: 200 },
    ]);
  });

  it("ignores other pointers and marks pointer cancellation without inventing clicks", () => {
    const sampler = new InputObservationSampler();
    sampler.observe({ kind: "visibilityChanged", occurredAtMs: 0, visible: true });
    sampler.observe(pointer("pointerDown", 10, 10, 10, 1, 1));
    expect(sampler.observe(pointer("pointerDown", 15, 50, 50, 2, 1))).toEqual([]);
    expect(sampler.observe(pointer("pointerMove", 20, 30, 30, 2, 1))).toEqual([]);
    expect(sampler.observe(pointer("pointerCancel", 25, 10, 10, 2))).toEqual([]);
    expect(sampler.observe(pointer("pointerMove", 30, 20, 10, 1, 1))).toEqual([
      { kind: "dragStarted", occurredAtMs: 10, pointerXPhysical: 10, pointerYPhysical: 10 },
    ]);
    expect(sampler.observe(pointer("pointerCancel", 40, 22, 12, 1))).toEqual([
      { kind: "dragEnded", occurredAtMs: 40, pointerXPhysical: 22, pointerYPhysical: 12, cancelled: true },
    ]);

    sampler.observe(pointer("pointerDown", 50, 5, 5, 1, 1));
    expect(sampler.observe(pointer("pointerCancel", 60, 5, 5, 1))).toEqual([]);
    expect(sampler.observe({ kind: "tick", occurredAtMs: 1000 })).toEqual([]);
  });

  it("cancels an active drag exactly once when hidden and drops a late rAF move", () => {
    const sampler = new InputObservationSampler();
    sampler.observe({ kind: "visibilityChanged", occurredAtMs: 0, visible: true });
    sampler.observe(pointer("pointerDown", 10, 10, 10, 1, 1));
    sampler.observe(pointer("pointerMove", 20, 20, 10, 1, 1));
    sampler.observe(pointer("pointerMove", 30, 30, 15, 1, 1));

    expect(sampler.observe({ kind: "visibilityChanged", occurredAtMs: 40, visible: false })).toEqual([
      { kind: "dragEnded", occurredAtMs: 40, pointerXPhysical: 30, pointerYPhysical: 15, cancelled: true },
    ]);
    expect(sampler.observe({ kind: "visibilityChanged", occurredAtMs: 50, visible: false })).toEqual([]);
    expect(sampler.flushDragMove()).toEqual([]);
    expect(sampler.observe(pointer("pointerUp", 60, 30, 15, 1))).toEqual([]);
  });

  it("does not recognize gestures before a visible snapshot or while hidden", () => {
    const sampler = new InputObservationSampler();
    sampler.observe(pointer("pointerDown", 10, 1, 1, 1, 1));
    sampler.observe(pointer("pointerUp", 20, 1, 1));
    expect(sampler.observe({ kind: "tick", occurredAtMs: 1000 })).toEqual([]);

    sampler.observe({ kind: "visibilityChanged", occurredAtMs: 1100, visible: true });
    sampler.observe(pointer("pointerMove", 1200, 10, 10));
    sampler.observe({ kind: "visibilityChanged", occurredAtMs: 1300, visible: false });
    expect(sampler.observe({ kind: "tick", occurredAtMs: 3000 })).toEqual([]);
  });

  it("rejects straight, too-fast, and discontinuous movement as petting", () => {
    const sampler = new InputObservationSampler();
    sampler.observe({ kind: "visibilityChanged", occurredAtMs: 0, visible: true });
    sampler.observe(pointer("pointerMove", 100, 0, 0));
    sampler.observe(pointer("pointerMove", 300, 100, 0));
    expect(sampler.observe(pointer("pointerMove", 700, 200, 0))).toEqual([]);
    sampler.observe(pointer("pointerMove", 800, 0, 0));
    sampler.observe(pointer("pointerMove", 900, 50, 0));
    expect(sampler.observe(pointer("pointerMove", 1000, 0, 0))).toEqual([]);
  });
});

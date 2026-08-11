import { describe, expect, it } from "vitest";
import {
  parseBubbleDirective,
  parseBubbleExpiredObservation,
  parseTutorialBubbleDirective,
  parseInputObservation,
  parseMotionPlan,
  parseRendererReadyObservation,
  parseRuntimeSnapshot,
  isRuntimeVisible,
  normalizeRenderState,
} from "./pet-model";
import startupSnapshot from "../tests/fixtures/protocol/m1-startup-snapshot.json";
import invalidFacing from "../tests/fixtures/protocol/m1-invalid-facing.json";
import m2DualMonitor from "../tests/fixtures/protocol/m2-dual-monitor-150.json";

describe("native payload normalization", () => {
  it("accepts only a non-transparent, sized renderer-ready acknowledgement", () => {
    const ready = { protocolVersion: 2, rendererEpoch: 1, sequence: 1, width: 300, height: 300, opaquePixelCount: 800 };
    expect(parseRendererReadyObservation(ready)).toEqual(ready);
    expect(parseRendererReadyObservation({ ...ready, width: 1, height: 1, opaquePixelCount: 1 })).toBeNull();
    expect(parseRendererReadyObservation({ ...ready, opaquePixelCount: 0 })).toBeNull();
    expect(parseRendererReadyObservation({ ...ready, rendererEpoch: 0 })).toBeNull();
    expect(parseRendererReadyObservation({ ...ready, untrusted: true })).toBeNull();
  });
  it("accepts only strict versioned bubble directives and expiry observations", () => {
    const directive = {
      protocolVersion: 2, sequence: 4, id: 9, category: "click", text: "轻点，我又不是刷新按钮。",
      anchor: "abovePet", issuedAtMs: 1_000, durationMs: 2_800, replacePolicy: "replaceCurrent",
    };
    expect(parseBubbleDirective(directive)).toEqual(directive);
    expect(parseBubbleDirective({ ...directive, protocolVersion: 1 })).toBeNull();
    expect(parseBubbleDirective({ ...directive, category: "future" })).toBeNull();
    expect(parseBubbleDirective({ ...directive, durationMs: 999 })).toBeNull();
    expect(parseBubbleDirective({ ...directive, durationMs: 10_001 })).toBeNull();
    expect(parseBubbleDirective({ ...directive, sequence: Number.MAX_SAFE_INTEGER + 1 })).toBeNull();
    expect(parseBubbleDirective({ ...directive, localDecision: true })).toBeNull();

    const expired = { protocolVersion: 2, sequence: 4, id: 9, kind: "expired" };
    expect(parseBubbleExpiredObservation(expired)).toEqual(expired);
    expect(parseBubbleExpiredObservation({ ...expired, sequence: 0 })).toBeNull();
    expect(parseBubbleExpiredObservation({ ...expired, kind: "closed" })).toBeNull();
  });
  it("accepts only a timestamped single-click observation", () => {
    expect(parseInputObservation({ kind: "singleClick", occurredAtMs: 120 }))
      .toEqual({ kind: "singleClick", occurredAtMs: 120 });
    expect(parseInputObservation({ kind: "singleClick" })).toBeNull();
  });

  it("accepts a bounded repeated-click observation", () => {
    expect(parseInputObservation({ kind: "repeatedClick", occurredAtMs: 500, count: 3, durationMs: 240 }))
      .toEqual({ kind: "repeatedClick", occurredAtMs: 500, count: 3, durationMs: 240 });
    expect(parseInputObservation({ kind: "repeatedClick", occurredAtMs: 500, count: 1, durationMs: 240 })).toBeNull();
    expect(parseInputObservation({ kind: "repeatedClick", occurredAtMs: 500, count: 9, durationMs: 240 })).toBeNull();
  });

  it("accepts a bounded hover observation", () => {
    expect(parseInputObservation({ kind: "hover", occurredAtMs: 1_500, durationMs: 1_200 }))
      .toEqual({ kind: "hover", occurredAtMs: 1_500, durationMs: 1_200 });
    expect(parseInputObservation({ kind: "hover", occurredAtMs: 1_500, durationMs: 0 })).toBeNull();
    expect(parseInputObservation({ kind: "hover", occurredAtMs: 1_500, durationMs: 1_200, text: "local" })).toBeNull();
  });

  it("accepts a measured petting observation", () => {
    expect(parseInputObservation({ kind: "petting", occurredAtMs: 2_000, durationMs: 700, pathLength: 123.5 }))
      .toEqual({ kind: "petting", occurredAtMs: 2_000, durationMs: 700, pathLength: 123.5 });
    expect(parseInputObservation({ kind: "petting", occurredAtMs: 2_000, durationMs: 700, pathLength: 0 })).toBeNull();
    expect(parseInputObservation({ kind: "petting", occurredAtMs: 2_000, durationMs: -1, pathLength: 100 })).toBeNull();
  });

  it("accepts only timestamped drag observations and requires cancellation on drag end", () => {
    expect(parseInputObservation({ kind: "dragStarted", occurredAtMs: 10, pointerXPhysical: 20, pointerYPhysical: 30 }))
      .toEqual({ kind: "dragStarted", occurredAtMs: 10, pointerXPhysical: 20, pointerYPhysical: 30 });
    expect(parseInputObservation({ kind: "dragMoved", occurredAtMs: 11, pointerXPhysical: 21, pointerYPhysical: 31 }))
      .toEqual({ kind: "dragMoved", occurredAtMs: 11, pointerXPhysical: 21, pointerYPhysical: 31 });
    expect(parseInputObservation({ kind: "dragEnded", occurredAtMs: 12, pointerXPhysical: 22, pointerYPhysical: 32, cancelled: true }))
      .toEqual({ kind: "dragEnded", occurredAtMs: 12, pointerXPhysical: 22, pointerYPhysical: 32, cancelled: true });
    expect(parseInputObservation({ kind: "dragStarted", pointerXPhysical: 20, pointerYPhysical: 30 })).toBeNull();
    expect(parseInputObservation({ kind: "dragEnded", occurredAtMs: 12, pointerXPhysical: 22, pointerYPhysical: 32 })).toBeNull();
  });

  it("accepts Rust state aliases and rejects malformed values", () => {
    expect(normalizeRenderState({ state: "sleeping", facing: "left", frame: 2.8 })).toEqual({
      state: "sleeping",
      facing: "left",
      frame: 2,
    });
    expect(normalizeRenderState({ state: "unknown", facing: "up" })).toEqual({
      state: "idle",
      facing: "right",
    });
  });

  it("accepts only complete Rust-issued tutorial directives", () => {
    expect(parseTutorialBubbleDirective({ protocolVersion: 2, sequence: 1, id: 1, visible: true, text: "点我一下？" }))
      .toEqual({ protocolVersion: 2, sequence: 1, id: 1, visible: true, text: "点我一下？" });
    expect(parseTutorialBubbleDirective({ protocolVersion: 2, sequence: 1, id: 1, visible: false, text: "本地文本" })).toBeNull();
    expect(parseTutorialBubbleDirective({ protocolVersion: 1, sequence: 1, id: 1, visible: true, text: "旧协议" })).toBeNull();
  });

  it("accepts only complete versioned motion plans", () => {
    const plan = {
      protocolVersion: 2, sequence: 1, id: 1, kind: "walk", startedAtMs: 0, durationMs: 100,
      from: { monitorId: "primary", xLogical: 0, yLogical: 10 }, to: { monitorId: "primary", xLogical: 10, yLogical: 10 }, facing: "right",
      phaseSchedule: [{ phase: "walkCycle", startOffsetMs: 0, durationMs: 100 }],
    };
    expect(parseMotionPlan(plan)?.kind).toBe("walk");
    expect(parseMotionPlan({ ...plan, protocolVersion: 1 })).toBeNull();
    expect(parseMotionPlan({ ...plan, localFallback: true })).toBeNull();
    expect(parseMotionPlan({ ...plan, phaseSchedule: [{ phase: "bad", startOffsetMs: 0, durationMs: 100 }] })).toBeNull();
  });

  it("accepts complete snapshots and rejects an invalid plan facing", () => {
    const plan = {
      protocolVersion: 2, sequence: 7, id: 7, kind: "walk", startedAtMs: 0, durationMs: 100,
      from: { monitorId: "primary", xLogical: 100, yLogical: 420 }, to: { monitorId: "primary", xLogical: 120, yLogical: 420 }, facing: "right",
      phaseSchedule: [{ phase: "walkCycle", startOffsetMs: 0, durationMs: 100 }],
    };
    const snapshot = {
      protocolVersion: 2, sequence: 8, behavior: "walking",
      position: { monitorId: "primary", xLogical: 110, yLogical: 420 },
      footing: { id: "desktop", monitorId: "primary", topYLogical: 420, minXLogical: 0, maxXLogical: 500, source: "desktopWorkArea" },
      displayMode: "aboveNormalWindows",
      manuallyHidden: false,
      visibilityReason: null,
      activePlan: plan,
    };
    expect(parseRuntimeSnapshot(snapshot)?.position).toEqual(snapshot.position);
    expect(parseRuntimeSnapshot({ ...snapshot, frontendVisibility: true })).toBeNull();
    expect(parseRuntimeSnapshot({ ...snapshot, activePlan: { ...plan, facing: "up" } })).toBeNull();
    expect(parseRuntimeSnapshot(startupSnapshot)).not.toBeNull();
    expect(parseRuntimeSnapshot(invalidFacing)).toBeNull();
    expect(parseRuntimeSnapshot(m2DualMonitor)?.footing.source).toBe("foregroundWindowTop");
  });

  it("rejects legacy and unknown-environment snapshots", () => {
    const legacy = {
      protocolVersion: 1, sequence: 8, behavior: "idle",
      position: { monitorId: "primary", xLogical: 110, yLogical: 420 },
      footing: { id: "top", monitorId: "primary", topYLogical: 420, minXLogical: 0, maxXLogical: 500, source: "foregroundWindowTop" },
    };
    expect(parseRuntimeSnapshot(legacy)).toBeNull();
    const unknown = { ...legacy, protocolVersion: 2, displayMode: "aboveNormalWindows", manuallyHidden: false, visibilityReason: "futureReason" };
    expect(parseRuntimeSnapshot(unknown)).toBeNull();
    expect(isRuntimeVisible(null)).toBe(true);
  });
});

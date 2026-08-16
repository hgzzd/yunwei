import { describe, expect, it } from "vitest";
import fixture from "../tests/fixtures/protocol/activity-interaction-v3.json";
import { PresentationPlayerV3 } from "./presentation-player-v3";

const motionSnapshot = (sequence: number) => ({
  ...fixture.snapshot,
  sequence,
  behavior: "walking" as const,
  activeMotionPlan: {
    ...fixture.motion.walkingMidpoint.plan,
    elapsedAtDispatchMs: 0,
  },
  bubbleRuntimeState: {
    stage: "vacant" as const,
    directive: null,
    rendererEpoch: null,
    deliveryRemainingMs: null,
    visibleRemainingMs: null,
  },
});

const actionDirective = {
  ...fixture.inPlaceAction.directive,
  maxDurationMs: 1_200,
};

const actionSnapshot = (sequence: number, remainingMs: number) => ({
  ...fixture.snapshot,
  sequence,
  behavior: "idle" as const,
  activeMotionPlan: null,
  activeInPlaceAction: actionDirective,
  activeInPlaceActionRemainingMs: remainingMs,
});

describe("PresentationPlayerV3", () => {
  it("uses one snapshot sequence gate and samples motion from local receipt time", () => {
    const player = new PresentationPlayerV3(() => ({ durationMs: 1_000 }));

    expect(player.acceptSnapshot(motionSnapshot(30), 1_000)).toMatchObject({
      sequence: 30,
      visible: true,
      actionEffects: [],
    });
    expect(player.sample(1_500)?.position).toEqual({
      monitorId: "primary",
      xLogical: 150,
      yLogical: 400,
    });

    expect(player.acceptSnapshot({
      ...motionSnapshot(29),
      appliedPosition: { monitorId: "primary", xLogical: 999, yLogical: 400 },
    }, 2_000)).toBeNull();
    expect(player.sample(1_500)?.snapshotSequence).toBe(30);
  });

  it("coordinates action timing and visibility from the accepted snapshot without mutating directives", () => {
    const player = new PresentationPlayerV3(() => ({ durationMs: 900 }));
    const directiveBefore = structuredClone(actionDirective);

    const started = player.acceptSnapshot(actionSnapshot(31, 400), 100);
    expect(started?.actionEffects).toEqual([
      {
        kind: "start",
        directive: actionDirective,
        resource: { durationMs: 900 },
        remainingMs: 400,
        elapsedMs: 800,
      },
    ]);
    expect(actionDirective).toEqual(directiveBefore);
    expect(player.advance(199)).toEqual([]);
    expect(player.advance(200)).toEqual([
      { kind: "clear", directiveId: actionDirective.id },
      { kind: "observe", directiveId: actionDirective.id, result: "completed" },
    ]);

    player.acceptSnapshot(actionSnapshot(32, 300), 600);
    const hidden = player.acceptSnapshot({
      ...fixture.snapshot,
      sequence: 33,
      visibility: "hidden" as const,
      behavior: "idle" as const,
      activeMotionPlan: null,
      activeInPlaceAction: null,
      activeInPlaceActionRemainingMs: null,
      bubbleRuntimeState: {
        stage: "vacant" as const,
        directive: null,
        rendererEpoch: null,
        deliveryRemainingMs: null,
        visibleRemainingMs: null,
      },
    }, 650);
    expect(hidden).toMatchObject({ visible: false });
    expect(hidden?.actionEffects).toEqual([
      { kind: "clear", directiveId: actionDirective.id },
    ]);
    expect(player.sample(700)).toBeNull();
  });

  it("rehydrates the same immutable action id without restarting it", () => {
    const player = new PresentationPlayerV3(() => ({ durationMs: 900 }));
    player.acceptSnapshot(actionSnapshot(31, 700), 100);

    expect(player.acceptSnapshot(actionSnapshot(32, 250), 300)?.actionEffects).toEqual([]);
    expect(player.advance(499)).toEqual([]);
    expect(player.advance(500)).toEqual([
      { kind: "clear", directiveId: actionDirective.id },
      { kind: "observe", directiveId: actionDirective.id, result: "completed" },
    ]);
  });
});

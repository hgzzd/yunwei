import { describe, expect, it } from "vitest";
import fixture from "../tests/fixtures/protocol/activity-interaction-v3.json";
import {
  parseBubbleCommitV3,
  parseBubbleDirectiveV3,
  parseBubbleElapsedV3,
  parseBubblePresentationAcceptedV3,
  parseBubblePresentedV3,
  parseBubblePreparedV3,
  parseBubbleRendererReadyAckV3,
  parseBubbleRendererReadyV3,
  parseInPlaceActionDirectiveV3,
  parseInPlaceActionObservationV3,
  parseInputObservationV3,
  parseMotionPlanV3,
  parsePointerSessionAckV3,
  parsePointerSessionCloseV3,
  parsePointerSessionEndedV3,
  parsePointerSessionOpenV3,
  parseRuntimeSnapshotV3,
  RUNTIME_PROTOCOL_VERSION,
  RuntimeSnapshotReceiverV3,
  sampleMotionPlanV3,
} from "./runtime-protocol";

describe("runtime protocol v3", () => {
  it("uses relative elapsed time and rejects v2 or absolute Rust timestamps", () => {
    const value = fixture.motion.walkingMidpoint.plan;

    expect(parseMotionPlanV3(value)).toEqual(value);
    expect(RUNTIME_PROTOCOL_VERSION).toBe(3);
    expect(parseMotionPlanV3({ ...value, protocolVersion: 2 })).toBeNull();
    expect(parseMotionPlanV3({ ...value, startedAtMs: 1_000 })).toBeNull();
  });

  it("continues a motion plan from relative elapsed time at local receipt", () => {
    const motion = fixture.motion.walkingMidpoint;
    const plan = parseMotionPlanV3(motion.plan);

    expect(plan).not.toBeNull();
    expect(sampleMotionPlanV3(plan!, motion.atElapsedMs).position).toEqual(motion.expectedPosition);
  });

  it("strictly parses every v3 runtime family from the shared fixture", () => {
    expect(parsePointerSessionOpenV3(fixture.pointerSession.open)).toEqual(fixture.pointerSession.open);
    expect(parsePointerSessionAckV3(fixture.pointerSession.ack)).toEqual(fixture.pointerSession.ack);
    expect(parseInputObservationV3(fixture.pointerSession.observation)).toEqual(fixture.pointerSession.observation);
    expect(parseInputObservationV3({
      protocolVersion: 3,
      sequence: 5,
      kind: "hover",
      metrics: { durationMs: 800 },
    })).not.toBeNull();
    expect(parsePointerSessionCloseV3(fixture.pointerSession.close)).toEqual(fixture.pointerSession.close);
    expect(parsePointerSessionEndedV3(fixture.pointerSession.ended)).toEqual(fixture.pointerSession.ended);
    expect(fixture.pointerSession.adversarialCases.map((testCase) => testCase.name)).toEqual([
      "quick-release-before-ack", "stale-ended-epoch", "lost-capture-native-release",
      "stale-hit-test-generation", "cross-monitor-dpi", "latest-drag-target",
      "terminal-window-failure", "terminal-compensation-failure", "terminal-hide-failure",
    ]);
    expect(parsePointerSessionEndedV3({
      ...fixture.pointerSession.ended, extra: true,
    })).toBeNull();
    expect(parseInPlaceActionDirectiveV3(fixture.inPlaceAction.directive)).toEqual(fixture.inPlaceAction.directive);
    expect(parseInPlaceActionObservationV3(fixture.inPlaceAction.observation)).toEqual(fixture.inPlaceAction.observation);
    expect(parseBubbleDirectiveV3(fixture.bubble.directive)).toEqual(fixture.bubble.directive);
    expect(parseBubbleRendererReadyV3(fixture.bubble.rendererReady)).toEqual(fixture.bubble.rendererReady);
    expect(parseBubbleRendererReadyAckV3(fixture.bubble.rendererReadyAck)).toEqual(fixture.bubble.rendererReadyAck);
    expect(parseBubblePreparedV3(fixture.bubble.prepared)).toEqual(fixture.bubble.prepared);
    expect(parseBubbleCommitV3(fixture.bubble.commit)).toEqual(fixture.bubble.commit);
    expect(parseBubblePresentedV3(fixture.bubble.presented)).toEqual(fixture.bubble.presented);
    expect(parseBubblePresentationAcceptedV3(fixture.bubble.presentationAccepted)).toEqual(fixture.bubble.presentationAccepted);
    expect(parseBubbleElapsedV3(fixture.bubble.elapsed)).toEqual(fixture.bubble.elapsed);
    expect(parseRuntimeSnapshotV3(fixture.snapshot)).toEqual(fixture.snapshot);
    expect(parseRuntimeSnapshotV3({ ...fixture.snapshot, frontendBehavior: "idle" })).toBeNull();
    expect(parseRuntimeSnapshotV3({ ...fixture.snapshot, protocolVersion: 2 })).toBeNull();
    const { activeInPlaceActionRemainingMs: _remaining, ...missingRemaining } = fixture.snapshot;
    expect(parseRuntimeSnapshotV3(missingRemaining)).toBeNull();
    expect(parseRuntimeSnapshotV3({
      ...fixture.snapshot,
      activeInPlaceActionRemainingMs: 100,
    })).toBeNull();
    expect(parseRuntimeSnapshotV3({
      ...fixture.snapshot,
      homeAnchor: { ...fixture.snapshot.homeAnchor, normalizedAnchorX: 1.01 },
    })).toBeNull();
    expect(parseRuntimeSnapshotV3({
      ...fixture.snapshot,
      homeAnchor: { ...fixture.snapshot.homeAnchor, monitorId: "" },
    })).toBeNull();

    const receiver = new RuntimeSnapshotReceiverV3();
    expect(receiver.accept(fixture.snapshot)).toBe(true);
    expect(receiver.accept({ ...fixture.snapshot, sequence: fixture.snapshot.sequence - 1 })).toBe(false);
  });

  it("rejects simultaneous motion/action, hidden actions and illegal held playback", () => {
    expect(parseRuntimeSnapshotV3({
      ...fixture.snapshot,
      activeMotionPlan: fixture.motion.walkingMidpoint.plan,
      activeInPlaceAction: fixture.inPlaceAction.directive,
    })).toBeNull();
    expect(parseRuntimeSnapshotV3({
      ...fixture.snapshot,
      visibility: "hidden",
      activeInPlaceAction: fixture.inPlaceAction.directive,
    })).toBeNull();
    expect(parseRuntimeSnapshotV3({
      ...fixture.snapshot,
      visibility: "hidden",
      activeMotionPlan: fixture.motion.walkingMidpoint.plan,
    })).toBeNull();
    expect(parseInPlaceActionDirectiveV3({
      ...fixture.inPlaceAction.directive,
      playback: "held",
    })).toBeNull();
    expect(parseRuntimeSnapshotV3({
      ...fixture.snapshot,
      behavior: "idle",
      activeMotionPlan: null,
      activeInPlaceAction: fixture.inPlaceAction.directive,
      activeInPlaceActionRemainingMs: 99,
    })).toBeNull();
  });

  it("rejects impossible bubble delivery stages and cross-session directives", () => {
    const bubble = fixture.snapshot.bubbleRuntimeState;
    expect(parseRuntimeSnapshotV3({
      ...fixture.snapshot,
      bubbleRuntimeState: { ...bubble, stage: "vacant" },
    })).toBeNull();
    expect(parseRuntimeSnapshotV3({
      ...fixture.snapshot,
      bubbleRuntimeState: { ...bubble, stage: "pending", rendererEpoch: null, visibleRemainingMs: null },
    })).toBeNull();
    expect(parseRuntimeSnapshotV3({
      ...fixture.snapshot,
      bubbleRuntimeState: { ...bubble, stage: "prepared", deliveryRemainingMs: null, visibleRemainingMs: null },
    })).toBeNull();
    expect(parseRuntimeSnapshotV3({
      ...fixture.snapshot,
      bubbleRuntimeState: {
        ...bubble,
        directive: { ...bubble.directive, visibleSessionEpoch: fixture.snapshot.visibleSessionEpoch + 1 },
      },
    })).toBeNull();
    expect(parseRuntimeSnapshotV3({
      ...fixture.snapshot,
      bubbleRuntimeState: {
        ...bubble,
        directive: { ...bubble.directive, sequence: fixture.snapshot.sequence },
      },
    })).toBeNull();
    expect(parseRuntimeSnapshotV3({
      ...fixture.snapshot,
      visibility: "hidden",
      activeMotionPlan: null,
      bubbleRuntimeState: bubble,
    })).toBeNull();
  });
});

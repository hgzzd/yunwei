import {
  parseRuntimeSnapshotV3,
  sampleMotionPlanV3,
  type InPlaceActionDirectiveV3,
  type MotionPlanSampleV3,
  type RuntimeSnapshotV3,
  type WorldPointV3,
} from "./runtime-protocol";
import {
  InPlaceActionPlayer,
  type InPlaceActionEffect,
  type InPlaceActionResource,
} from "./in-place-action-player";

export interface PresentationAcceptanceV3 {
  sequence: number;
  visible: boolean;
  actionEffects: InPlaceActionEffect[];
}

export interface PresentationSampleV3 {
  snapshotSequence: number;
  visibleSessionEpoch: number;
  behavior: RuntimeSnapshotV3["behavior"];
  position: WorldPointV3;
  motion: MotionPlanSampleV3 | null;
  activeInPlaceAction: InPlaceActionDirectiveV3 | null;
}

/**
 * Owns the single ordering gate for pet presentation. Motion, visibility and
 * in-place actions can therefore never be reconciled from different snapshots.
 */
export class PresentationPlayerV3 {
  private lastSequence = 0;
  private currentSnapshot: RuntimeSnapshotV3 | null = null;
  private motionReceivedAtMs = 0;
  private readonly actions: InPlaceActionPlayer;

  constructor(
    resolveAction: (action: InPlaceActionDirectiveV3["action"]) => InPlaceActionResource | null,
  ) {
    this.actions = new InPlaceActionPlayer(resolveAction);
  }

  acceptSnapshot(payload: unknown, receivedAtMs: number): PresentationAcceptanceV3 | null {
    const snapshot = parseRuntimeSnapshotV3(payload);
    if (!snapshot || snapshot.sequence <= this.lastSequence) return null;

    this.lastSequence = snapshot.sequence;
    this.currentSnapshot = snapshot;
    this.motionReceivedAtMs = receivedAtMs;
    const actionEffects = this.actions.reconcileSnapshot({
      visibleSessionEpoch: snapshot.visibleSessionEpoch,
      visibility: snapshot.visibility,
      activeAction: snapshot.activeInPlaceAction,
      activeActionRemainingMs: snapshot.activeInPlaceActionRemainingMs,
    }, receivedAtMs);
    return {
      sequence: snapshot.sequence,
      visible: snapshot.visibility === "visible",
      actionEffects,
    };
  }

  snapshot(): RuntimeSnapshotV3 | null {
    return this.currentSnapshot;
  }

  sample(nowMs: number): PresentationSampleV3 | null {
    const snapshot = this.currentSnapshot;
    if (!snapshot || snapshot.visibility === "hidden") return null;
    const motion = snapshot.activeMotionPlan
      ? sampleMotionPlanV3(snapshot.activeMotionPlan, Math.max(0, nowMs - this.motionReceivedAtMs))
      : null;
    return {
      snapshotSequence: snapshot.sequence,
      visibleSessionEpoch: snapshot.visibleSessionEpoch,
      behavior: snapshot.behavior,
      position: motion?.position ?? snapshot.appliedPosition,
      motion,
      activeInPlaceAction: snapshot.activeInPlaceAction,
    };
  }

  advance(nowMs: number): InPlaceActionEffect[] {
    return this.actions.advance(nowMs);
  }

  completeAction(directiveId: number, nowMs: number): InPlaceActionEffect[] {
    return this.actions.complete(directiveId, nowMs);
  }

  needsAnimation(nowMs: number): boolean {
    if (this.actions.needsAnimation()) return true;
    const snapshot = this.currentSnapshot;
    if (!snapshot || snapshot.visibility === "hidden" || !snapshot.activeMotionPlan) return false;
    return snapshot.activeMotionPlan.elapsedAtDispatchMs
      + Math.max(0, nowMs - this.motionReceivedAtMs) < snapshot.activeMotionPlan.durationMs;
  }
}

import type { InPlaceActionDirectiveV3 } from "./runtime-protocol";

export interface InPlaceActionResource {
  durationMs: number;
}

export type InPlaceActionEffect =
  | {
    kind: "start";
    directive: InPlaceActionDirectiveV3;
    resource: InPlaceActionResource;
    remainingMs: number;
    elapsedMs: number;
  }
  | { kind: "clear"; directiveId: number }
  | { kind: "observe"; directiveId: number; result: "completed" | "cancelled" | "failed" };

interface ActiveAction {
  directive: InPlaceActionDirectiveV3;
  naturalEndAtMs: number;
  watchdogAtMs: number;
}

export class InPlaceActionPlayer {
  private currentEpoch = 0;
  private active: ActiveAction | null = null;

  constructor(
    private readonly resolve: (action: InPlaceActionDirectiveV3["action"]) => InPlaceActionResource | null,
  ) {}

  reconcileSnapshot(
    state: {
      visibleSessionEpoch: number;
      visibility: "visible" | "hidden";
      activeAction: InPlaceActionDirectiveV3 | null;
      activeActionRemainingMs: number | null;
    },
    receivedAtMs: number,
  ): InPlaceActionEffect[] {
    if (state.visibility === "hidden") {
      this.currentEpoch = state.visibleSessionEpoch;
      return this.clearWithoutObservation();
    }

    const epochChanged = state.visibleSessionEpoch !== this.currentEpoch;
    this.currentEpoch = state.visibleSessionEpoch;
    const effects = epochChanged ? this.clearWithoutObservation() : [];
    const next = state.activeAction;
    if (!next) return effects.length > 0 ? effects : this.clearWithoutObservation();
    if (next.visibleSessionEpoch !== state.visibleSessionEpoch) {
      return effects.length > 0 ? effects : this.clearWithoutObservation();
    }
    const remainingMs = state.activeActionRemainingMs;
    if (remainingMs === null) return effects;
    if (!epochChanged && this.active?.directive.id === next.id) {
      this.active.watchdogAtMs = receivedAtMs + remainingMs;
      return [];
    }

    if (this.active) {
      const oldId = this.active.directive.id;
      this.active = null;
      effects.push(
        { kind: "clear", directiveId: oldId },
        { kind: "observe", directiveId: oldId, result: "cancelled" },
      );
    }
    const resource = this.resolve(next.action);
    if (!resource || !Number.isFinite(resource.durationMs) || resource.durationMs <= 0) {
      effects.push({ kind: "observe", directiveId: next.id, result: "failed" });
      return effects;
    }
    const elapsedMs = Math.max(0, next.maxDurationMs - remainingMs);
    const naturalRemainingMs = Math.max(0, resource.durationMs - elapsedMs);
    this.active = {
      directive: next,
      naturalEndAtMs: receivedAtMs + naturalRemainingMs,
      watchdogAtMs: receivedAtMs + remainingMs,
    };
    effects.push({ kind: "start", directive: next, resource, remainingMs, elapsedMs });
    return effects;
  }

  advance(nowMs: number): InPlaceActionEffect[] {
    const active = this.active;
    if (!active) return [];
    if (nowMs >= active.watchdogAtMs && active.watchdogAtMs < active.naturalEndAtMs) {
      return this.finish(active.directive.id, "failed");
    }
    if (nowMs >= active.naturalEndAtMs) {
      return this.finish(active.directive.id, "completed");
    }
    return [];
  }

  complete(directiveId: number, _nowMs: number): InPlaceActionEffect[] {
    if (this.active?.directive.id !== directiveId) return [];
    return this.finish(directiveId, "completed");
  }

  activeDirectiveId(): number | null {
    return this.active?.directive.id ?? null;
  }

  needsAnimation(): boolean {
    return this.active !== null;
  }

  private clearWithoutObservation(): InPlaceActionEffect[] {
    if (!this.active) return [];
    const directiveId = this.active.directive.id;
    this.active = null;
    return [{ kind: "clear", directiveId }];
  }

  private finish(
    directiveId: number,
    result: "completed" | "failed",
  ): InPlaceActionEffect[] {
    if (this.active?.directive.id !== directiveId) return [];
    this.active = null;
    return [
      { kind: "clear", directiveId },
      { kind: "observe", directiveId, result },
    ];
  }
}

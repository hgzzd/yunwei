import { describe, expect, it } from "vitest";
import { InPlaceActionPlayer } from "./in-place-action-player";

const directive = (id: number, sequence = id, epoch = 1) => ({
  protocolVersion: 3 as const,
  sequence,
  id,
  visibleSessionEpoch: epoch,
  action: "blink" as const,
  source: "liveness" as const,
  playback: "oneShot" as const,
  maxDurationMs: 650,
});

const runtime = (activeAction: ReturnType<typeof directive> | null, epoch = 1) => ({
  visibleSessionEpoch: epoch,
  visibility: "visible" as const,
  activeAction,
  activeActionRemainingMs: activeAction?.maxDurationMs ?? null,
});

describe("InPlaceActionPlayer", () => {
  it("rejects old epoch directives", () => {
    const player = new InPlaceActionPlayer(() => ({ durationMs: 300 }));
    expect(player.reconcileSnapshot(runtime(directive(2, 2, 2), 1), 0)).toEqual([]);
    expect(player.reconcileSnapshot(runtime(directive(2)), 0).map((effect) => effect.kind)).toEqual(["start"]);
  });

  it("clears the previous epoch before rejecting a mismatched directive", () => {
    const player = new InPlaceActionPlayer(() => ({ durationMs: 300 }));
    player.reconcileSnapshot(runtime(directive(1)), 0);

    expect(player.reconcileSnapshot(runtime(directive(2, 2, 1), 2), 100)).toEqual([
      { kind: "clear", directiveId: 1 },
    ]);
    expect(player.complete(1, 150)).toEqual([]);
    expect(player.activeDirectiveId()).toBeNull();
  });

  it("replaces the old action and stale completion cannot clear the new one", () => {
    const player = new InPlaceActionPlayer(() => ({ durationMs: 300 }));
    player.reconcileSnapshot(runtime(directive(1)), 0);
    const effects = player.reconcileSnapshot(runtime(directive(2)), 100);
    expect(effects.map((effect) => effect.kind)).toEqual(["clear", "observe", "start"]);
    expect(effects.find((effect) => effect.kind === "observe")).toMatchObject({
      directiveId: 1, result: "cancelled",
    });
    expect(player.complete(1, 150)).toEqual([]);
    expect(player.activeDirectiveId()).toBe(2);
  });

  it("reports missing resources once and remains static", () => {
    const player = new InPlaceActionPlayer(() => null);
    expect(player.reconcileSnapshot(runtime(directive(1)), 0)).toEqual([
      { kind: "observe", directiveId: 1, result: "failed" },
    ]);
    expect(player.advance(1_000)).toEqual([]);
    expect(player.activeDirectiveId()).toBeNull();
  });

  it("completes naturally once and watchdog failure is distinct", () => {
    const completed = new InPlaceActionPlayer(() => ({ durationMs: 300 }));
    completed.reconcileSnapshot(runtime(directive(1)), 0);
    expect(completed.advance(299)).toEqual([]);
    expect(completed.advance(300)).toEqual([
      { kind: "clear", directiveId: 1 },
      { kind: "observe", directiveId: 1, result: "completed" },
    ]);
    expect(completed.advance(301)).toEqual([]);

    const failed = new InPlaceActionPlayer(() => ({ durationMs: 900 }));
    failed.reconcileSnapshot(runtime(directive(1)), 0);
    expect(failed.advance(650)).toEqual([
      { kind: "clear", directiveId: 1 },
      { kind: "observe", directiveId: 1, result: "failed" },
    ]);
  });

  it("hidden and new epochs clear the old action and reject its late callback", () => {
    const player = new InPlaceActionPlayer(() => ({ durationMs: 300 }));
    player.reconcileSnapshot(runtime(directive(1)), 0);
    expect(player.reconcileSnapshot({ ...runtime(null), visibility: "hidden" }, 50)).toEqual([
      { kind: "clear", directiveId: 1 },
    ]);
    expect(player.complete(1, 100)).toEqual([]);
    expect(player.reconcileSnapshot(runtime(directive(2, 2, 2), 2), 100).map((effect) => effect.kind)).toEqual(["start"]);
  });
});

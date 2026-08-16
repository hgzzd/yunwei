import { describe, expect, it } from "vitest";
import { BubblePresenter, type BubbleScheduler } from "./bubble-presenter";

const directive = (sequence = 20, id = 81, visibleSessionEpoch = 5) => ({
  protocolVersion: 3,
  sequence,
  id,
  visibleSessionEpoch,
  source: "interaction",
  priority: 2,
  category: "click",
  text: "收到，别戳穿屏幕。",
  anchor: "abovePet",
  deliveryTimeoutMs: 500,
  durationMs: 3_200,
  replacement: "replaceCurrent",
});

const snapshot = (
  sequence: number,
  stage: "vacant" | "pending" | "prepared" | "windowShown" | "presented" | "closed",
  options: { rendererEpoch?: number | null; visible?: boolean; id?: number; visibleRemainingMs?: number | null } = {},
) => {
  const visible = options.visible ?? true;
  const active = stage !== "vacant" && stage !== "closed";
  return {
    protocolVersion: 3,
    sequence,
    visibleSessionEpoch: 5,
    visibility: visible ? "visible" : "hidden",
    behavior: "idle",
    appliedPosition: { monitorId: "primary", xLogical: 10, yLogical: 20 },
    footing: {
      id: "desktop",
      monitorId: "primary",
      topYLogical: 20,
      minXLogical: 0,
      maxXLogical: 100,
      source: "desktopWorkArea",
    },
    homeAnchor: null,
    provisionalDrop: null,
    activeMotionPlan: null,
    activeInPlaceAction: null,
    activeInPlaceActionRemainingMs: null,
    bubbleRuntimeState: {
      stage,
      directive: active ? directive(20, options.id ?? 81) : null,
      rendererEpoch: active ? (options.rendererEpoch ?? 4) : null,
      deliveryRemainingMs: stage === "pending" || stage === "prepared" || stage === "windowShown" ? 400 : null,
      visibleRemainingMs: stage === "presented" ? (options.visibleRemainingMs ?? 2_600) : null,
    },
    pointerPresentation: null,
  };
};

class ManualScheduler implements BubbleScheduler {
  readonly tasks: Array<{ delayMs: number; callback: () => void; cancelled: boolean }> = [];

  schedule(delayMs: number, callback: () => void): () => void {
    const task = { delayMs, callback, cancelled: false };
    this.tasks.push(task);
    return () => { task.cancelled = true; };
  }

  run(index: number): void {
    // Deliberately run cancelled callbacks too: stale timers must be harmless by identity.
    this.tasks[index]?.callback();
  }
}

function sequenceSource(start = 100): () => number {
  let sequence = start;
  return () => ++sequence;
}

describe("BubblePresenter v3", () => {
  it("prepares pending snapshot content while keeping the bubble hidden", () => {
    const presenter = new BubblePresenter(4, new ManualScheduler(), () => undefined, sequenceSource());

    expect(presenter.acceptRuntimeSnapshot(snapshot(30, "pending"))).toEqual({
      protocolVersion: 3,
      sequence: 101,
      id: 81,
      rendererEpoch: 4,
    });
    expect(presenter.current()).toEqual({
      visible: false,
      text: "收到，别戳穿屏幕。",
      id: 81,
      source: "interaction",
    });
    expect(presenter.acceptRuntimeSnapshot(snapshot(31, "prepared"))).toBeNull();
  });

  it("reports presented only on the first visible frame after a matching commit", () => {
    const presenter = new BubblePresenter(4, new ManualScheduler(), () => undefined, sequenceSource());
    presenter.acceptRuntimeSnapshot(snapshot(30, "windowShown"));

    expect(presenter.visibleFramePresented()).toBeNull();
    expect(presenter.acceptCommit({ protocolVersion: 3, sequence: 40, id: 81, rendererEpoch: 4 })).toBe(true);
    expect(presenter.current().visible).toBe(true);
    expect(presenter.visibleFramePresented()).toEqual({
      protocolVersion: 3,
      sequence: 101,
      id: 81,
      rendererEpoch: 4,
    });
    expect(presenter.visibleFramePresented()).toBeNull();
  });

  it("starts elapsed reporting only after acceptance and never clears local content", () => {
    const scheduler = new ManualScheduler();
    const elapsed: unknown[] = [];
    const presenter = new BubblePresenter(4, scheduler, (value) => elapsed.push(value), sequenceSource());
    presenter.acceptRuntimeSnapshot(snapshot(30, "windowShown"));
    presenter.acceptCommit({ protocolVersion: 3, sequence: 40, id: 81, rendererEpoch: 4 });
    presenter.visibleFramePresented();

    expect(scheduler.tasks).toEqual([]);
    expect(presenter.acceptPresentationAccepted({
      protocolVersion: 3,
      sequence: 41,
      id: 81,
      rendererEpoch: 4,
      durationMs: 3_200,
    })).toBe(true);
    expect(scheduler.tasks.map(({ delayMs }) => delayMs)).toEqual([3_200]);

    scheduler.run(0);
    expect(elapsed).toEqual([{ protocolVersion: 3, sequence: 102, id: 81 }]);
    scheduler.run(0);
    expect(elapsed).toEqual([{ protocolVersion: 3, sequence: 102, id: 81 }]);
    expect(presenter.current()).toEqual({
      visible: true,
      text: "收到，别戳穿屏幕。",
      id: 81,
      source: "interaction",
    });
  });

  it("uses an authoritative presented snapshot to recover content and remaining lifetime", () => {
    const scheduler = new ManualScheduler();
    const elapsed: unknown[] = [];
    const presenter = new BubblePresenter(4, scheduler, (value) => elapsed.push(value), sequenceSource());

    expect(presenter.acceptRuntimeSnapshot(snapshot(30, "presented", { visibleRemainingMs: 700 }))).toBeNull();
    expect(presenter.current()).toEqual({
      visible: true,
      text: "收到，别戳穿屏幕。",
      id: 81,
      source: "interaction",
    });
    expect(scheduler.tasks.map(({ delayMs }) => delayMs)).toEqual([700]);
    scheduler.run(0);
    expect(elapsed).toEqual([{ protocolVersion: 3, sequence: 101, id: 81 }]);
  });

  it("ignores stale sequence, wrong id, and wrong renderer epoch", () => {
    const scheduler = new ManualScheduler();
    const presenter = new BubblePresenter(4, scheduler, () => undefined, sequenceSource());
    presenter.acceptRuntimeSnapshot(snapshot(30, "windowShown"));

    expect(presenter.acceptRuntimeSnapshot(snapshot(29, "vacant"))).toBeNull();
    expect(presenter.current().id).toBe(81);
    expect(presenter.acceptCommit({ protocolVersion: 3, sequence: 40, id: 82, rendererEpoch: 4 })).toBe(false);
    expect(presenter.acceptCommit({ protocolVersion: 3, sequence: 41, id: 81, rendererEpoch: 3 })).toBe(false);
    expect(presenter.acceptCommit({ protocolVersion: 3, sequence: 39, id: 81, rendererEpoch: 4 })).toBe(false);
    expect(presenter.current().visible).toBe(false);
    expect(presenter.acceptPresentationAccepted({
      protocolVersion: 3,
      sequence: 42,
      id: 82,
      rendererEpoch: 4,
      durationMs: 3_200,
    })).toBe(false);
    expect(scheduler.tasks).toEqual([]);
  });

  it("does not replay a control message that arrived before its snapshot", () => {
    const presenter = new BubblePresenter(4, new ManualScheduler(), () => undefined, sequenceSource());
    const earlyCommit = { protocolVersion: 3, sequence: 40, id: 81, rendererEpoch: 4 };

    expect(presenter.acceptCommit(earlyCommit)).toBe(false);
    presenter.acceptRuntimeSnapshot(snapshot(30, "windowShown"));
    expect(presenter.acceptCommit(earlyCommit)).toBe(false);
    expect(presenter.current().visible).toBe(false);
  });

  it("clears content on hidden and vacant snapshots without a local hide timer", () => {
    const scheduler = new ManualScheduler();
    const presenter = new BubblePresenter(4, scheduler, () => undefined, sequenceSource());
    presenter.acceptRuntimeSnapshot(snapshot(30, "presented"));

    expect(presenter.acceptRuntimeSnapshot(snapshot(31, "vacant", { visible: false }))).toBeNull();
    expect(presenter.current()).toEqual({ visible: false, text: "", id: null, source: null });
    expect(scheduler.tasks[0]?.cancelled).toBe(true);

    presenter.acceptRuntimeSnapshot(snapshot(32, "pending"));
    expect(presenter.current().text).not.toBe("");
    presenter.acceptRuntimeSnapshot(snapshot(33, "vacant"));
    expect(presenter.current()).toEqual({ visible: false, text: "", id: null, source: null });
  });

  it("makes a cancelled old elapsed callback harmless after authoritative replacement", () => {
    const scheduler = new ManualScheduler();
    const elapsed: unknown[] = [];
    const presenter = new BubblePresenter(4, scheduler, (value) => elapsed.push(value), sequenceSource());
    presenter.acceptRuntimeSnapshot(snapshot(30, "presented", { id: 81 }));
    presenter.acceptRuntimeSnapshot(snapshot(31, "presented", { id: 82 }));

    expect(scheduler.tasks[0]?.cancelled).toBe(true);
    scheduler.run(0);
    expect(elapsed).toEqual([]);
    expect(presenter.current().id).toBe(82);
    scheduler.run(1);
    expect(elapsed).toEqual([{ protocolVersion: 3, sequence: 101, id: 82 }]);
    expect(presenter.current().id).toBe(82);
  });
});

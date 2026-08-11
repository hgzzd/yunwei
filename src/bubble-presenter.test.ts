import { describe, expect, it } from "vitest";
import { BubblePresenter, type BubbleScheduler } from "./bubble-presenter";
import protocolFixture from "../tests/fixtures/protocol/m3-personality-interaction.json";

const visibleSnapshot = (sequence: number) => ({
  protocolVersion: 2,
  sequence,
  behavior: "idle",
  position: { monitorId: "primary", xLogical: 10, yLogical: 20 },
  footing: {
    id: "desktop",
    monitorId: "primary",
    topYLogical: 20,
    minXLogical: 0,
    maxXLogical: 100,
    source: "desktopWorkArea",
  },
  displayMode: "aboveNormalWindows",
  manuallyHidden: false,
  visibilityReason: null,
});

const hiddenSnapshot = (sequence: number) => ({
  ...visibleSnapshot(sequence),
  manuallyHidden: true,
});

const regularDirective = (sequence: number, id: number, text = "轻点，我又不是刷新按钮。") => ({
  protocolVersion: 2,
  sequence,
  id,
  category: "click",
  text,
  anchor: "abovePet",
  issuedAtMs: 100,
  durationMs: 2_800,
  replacePolicy: "replaceCurrent",
});

class ManualScheduler implements BubbleScheduler {
  readonly tasks: Array<{ delayMs: number; callback: () => void; cancelled: boolean }> = [];

  schedule(delayMs: number, callback: () => void): () => void {
    const task = { delayMs, callback, cancelled: false };
    this.tasks.push(task);
    return () => { task.cancelled = true; };
  }

  run(index: number): void {
    this.tasks[index]?.callback();
  }
}

describe("BubblePresenter", () => {
  it("uses the Rust issue time so startup recovery cannot extend a bubble lifetime", () => {
    const scheduler = new ManualScheduler();
    const presenter = new BubblePresenter(scheduler, () => undefined, () => 2_000);
    presenter.acceptRuntimeSnapshot(visibleSnapshot(1));

    presenter.acceptRegularDirective({ ...regularDirective(1, 11), issuedAtMs: 1_000 });

    expect(scheduler.tasks.map(({ delayMs }) => delayMs)).toEqual([1_800]);
  });

  it("does not render a Rust directive before the first visible runtime snapshot", () => {
    const presenter = new BubblePresenter(new ManualScheduler(), () => undefined, () => 100);

    expect(presenter.acceptRegularDirective(regularDirective(1, 11))).toEqual({
      visible: false,
      text: "",
      id: null,
      source: null,
    });
    expect(presenter.acceptRuntimeSnapshot(visibleSnapshot(1))).toEqual({
      visible: true,
      text: "轻点，我又不是刷新按钮。",
      id: 11,
      source: "regular",
    });
  });

  it("replaces regular content only when the Rust replacement policy permits it", () => {
    const presenter = new BubblePresenter(new ManualScheduler(), () => undefined, () => 100);
    presenter.acceptRuntimeSnapshot(visibleSnapshot(1));
    presenter.acceptRegularDirective(regularDirective(1, 11));

    expect(presenter.acceptRegularDirective({
      ...regularDirective(2, 12, "环境音不应覆盖互动。"),
      replacePolicy: "onlyIfVacant",
    })).toEqual({
      visible: true,
      text: "轻点，我又不是刷新按钮。",
      id: 11,
      source: "regular",
    });
    expect(presenter.acceptRegularDirective(regularDirective(3, 13, "新互动覆盖旧互动。"))).toEqual({
      visible: true,
      text: "新互动覆盖旧互动。",
      id: 13,
      source: "regular",
    });
    expect(presenter.acceptRegularDirective(regularDirective(2, 12, "迟到指令"))).toBeNull();
  });

  it("gives Rust tutorial directives priority over regular personality speech", () => {
    const presenter = new BubblePresenter(new ManualScheduler(), () => undefined, () => 100);
    presenter.acceptRuntimeSnapshot(visibleSnapshot(1));
    presenter.acceptRegularDirective(regularDirective(1, 11));

    expect(presenter.acceptTutorialDirective({
      protocolVersion: 2,
      sequence: 1,
      id: 21,
      visible: true,
      text: "先完成引导。",
    })).toEqual({ visible: true, text: "先完成引导。", id: 21, source: "tutorial" });
    expect(presenter.acceptTutorialDirective({
      protocolVersion: 2,
      sequence: 2,
      id: 22,
      visible: false,
      text: null,
    })).toEqual({
      visible: true,
      text: "轻点，我又不是刷新按钮。",
      id: 11,
      source: "regular",
    });
  });

  it("clears regular speech while hidden and does not restore it on recovery", () => {
    const presenter = new BubblePresenter(new ManualScheduler(), () => undefined, () => 100);
    presenter.acceptRuntimeSnapshot(visibleSnapshot(1));
    presenter.acceptRegularDirective(regularDirective(1, 11));

    expect(presenter.acceptRuntimeSnapshot(hiddenSnapshot(2))).toEqual({
      visible: false,
      text: "",
      id: null,
      source: null,
    });
    expect(presenter.acceptRuntimeSnapshot(visibleSnapshot(3))).toEqual({
      visible: false,
      text: "",
      id: null,
      source: null,
    });
  });

  it("does not retain a late regular directive received during a hidden snapshot", () => {
    const presenter = new BubblePresenter(new ManualScheduler(), () => undefined, () => 100);
    presenter.acceptRuntimeSnapshot(hiddenSnapshot(1));

    expect(presenter.acceptRegularDirective(regularDirective(1, 11))).toEqual({
      visible: false,
      text: "",
      id: null,
      source: null,
    });
    expect(presenter.acceptRuntimeSnapshot(visibleSnapshot(2))).toEqual({
      visible: false,
      text: "",
      id: null,
      source: null,
    });
  });

  it("expires only the matching directive and reports the Rust-authorized expiry fact", () => {
    const scheduler = new ManualScheduler();
    const expiries: unknown[] = [];
    const presenter = new BubblePresenter(scheduler, (observation) => expiries.push(observation), () => 100);
    presenter.acceptRuntimeSnapshot(visibleSnapshot(1));
    presenter.acceptRegularDirective(regularDirective(1, 11));
    presenter.acceptRegularDirective(regularDirective(2, 12, "新气泡"));

    expect(scheduler.tasks.map(({ delayMs }) => delayMs)).toEqual([2_800, 2_800]);
    expect(protocolFixture.expiryCases[1]?.observation).toMatchObject({ sequence: 10, id: 10 });
    scheduler.run(0);
    expect(presenter.current()).toEqual({ visible: true, text: "新气泡", id: 12, source: "regular" });
    expect(expiries).toEqual([]);

    scheduler.run(1);
    expect(presenter.current()).toEqual({ visible: false, text: "", id: null, source: null });
    expect(expiries).toEqual([{ protocolVersion: 2, sequence: 2, id: 12, kind: "expired" }]);
  });

  it("safely ignores invalid protocol, category, duration, and stale sequences", () => {
    const presenter = new BubblePresenter(new ManualScheduler(), () => undefined, () => 100);
    presenter.acceptRuntimeSnapshot(visibleSnapshot(1));
    presenter.acceptRegularDirective(regularDirective(3, 13));

    expect(presenter.acceptRegularDirective({ ...regularDirective(4, 14), protocolVersion: 1 })).toBeNull();
    expect(presenter.acceptRegularDirective({ ...regularDirective(4, 14), category: "chat" })).toBeNull();
    expect(presenter.acceptRegularDirective({ ...regularDirective(4, 14), durationMs: 999 })).toBeNull();
    expect(presenter.acceptRegularDirective(regularDirective(2, 12))).toBeNull();
    expect(presenter.current()).toEqual({
      visible: true,
      text: "轻点，我又不是刷新按钮。",
      id: 13,
      source: "regular",
    });
  });

  it("consumes the shared ambient/replacement fixture and ignores its invalid or stale directives", () => {
    const scheduler = new ManualScheduler();
    const expiries: unknown[] = [];
    const presenter = new BubblePresenter(scheduler, (observation) => expiries.push(observation), () => 100);
    presenter.acceptRuntimeSnapshot(visibleSnapshot(1));
    const [ambient, replacement] = protocolFixture.bubbleCases;

    expect(presenter.acceptRegularDirective(ambient?.directive)).toEqual({
      visible: true,
      text: "你忙你的，我负责把空气坐热。",
      id: 10,
      source: "regular",
    });
    expect(presenter.acceptRegularDirective(replacement?.directive)).toEqual({
      visible: true,
      text: "轻点，我又不是刷新按钮。",
      id: 11,
      source: "regular",
    });
    for (const fixtureCase of protocolFixture.staleAndInvalid) {
      expect(presenter.acceptRegularDirective(fixtureCase.directive), fixtureCase.name).toBeNull();
    }
    expect(presenter.current()).toEqual({
      visible: true,
      text: "轻点，我又不是刷新按钮。",
      id: 11,
      source: "regular",
    });
    scheduler.run(0);
    expect(presenter.current().id).toBe(11);
    expect(expiries).toEqual([]);
    scheduler.run(1);
    expect(expiries).toEqual([protocolFixture.expiryCases[0]?.observation]);
  });
});

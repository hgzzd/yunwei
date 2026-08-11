import { describe, expect, it } from "vitest";
import type { InputObservation } from "./pet-model";
import { InputObservationDispatchQueue } from "./input-observation-dispatch-queue";

const dragStarted: InputObservation = {
  kind: "dragStarted", occurredAtMs: 10, pointerXPhysical: 100, pointerYPhysical: 200,
};
const dragMoved: InputObservation = {
  kind: "dragMoved", occurredAtMs: 20, pointerXPhysical: 110, pointerYPhysical: 205,
};
const dragEnded: InputObservation = {
  kind: "dragEnded", occurredAtMs: 30, pointerXPhysical: 120, pointerYPhysical: 210, cancelled: false,
};

describe("InputObservationDispatchQueue", () => {
  it("does not submit a drag move or end before Rust has accepted drag start", async () => {
    const submitted: InputObservation[] = [];
    let releaseStart!: () => void;
    const startAccepted = new Promise<void>((resolve) => { releaseStart = resolve; });
    const queue = new InputObservationDispatchQueue(async (observation) => {
      submitted.push(observation);
      if (observation.kind === "dragStarted") await startAccepted;
    });

    void queue.report(dragStarted);
    void queue.report(dragMoved);
    void queue.report(dragEnded);
    await Promise.resolve();

    expect(submitted).toEqual([dragStarted]);
    releaseStart();
    await queue.flush();
    expect(submitted).toEqual([dragStarted, dragMoved, dragEnded]);
  });

  it("continues with later facts after one bridge delivery fails", async () => {
    const submitted: InputObservation[] = [];
    const queue = new InputObservationDispatchQueue(async (observation) => {
      submitted.push(observation);
      if (observation.kind === "dragStarted") throw new Error("bridge unavailable");
    });

    void queue.report(dragStarted);
    void queue.report(dragEnded);
    await queue.flush();

    expect(submitted).toEqual([dragStarted, dragEnded]);
  });
});

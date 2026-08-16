import { describe, expect, it } from "vitest";
import type { InputObservation } from "./pet-model";
import { InputObservationDispatchQueue } from "./input-observation-dispatch-queue";

const first: InputObservation = { kind: "singleClick", occurredAtMs: 10 };
const second: InputObservation = { kind: "hover", occurredAtMs: 20, durationMs: 1200 };
const third: InputObservation = { kind: "petting", occurredAtMs: 30, durationMs: 700, pathLength: 100 };

describe("InputObservationDispatchQueue", () => {
  it("preserves serial delivery for non-drag interaction facts", async () => {
    const submitted: InputObservation[] = [];
    let releaseStart!: () => void;
    const startAccepted = new Promise<void>((resolve) => { releaseStart = resolve; });
    const queue = new InputObservationDispatchQueue(async (observation) => {
      submitted.push(observation);
      if (observation.kind === "singleClick") await startAccepted;
    });

    void queue.report(first);
    void queue.report(second);
    void queue.report(third);
    await Promise.resolve();

    expect(submitted).toEqual([first]);
    releaseStart();
    await queue.flush();
    expect(submitted).toEqual([first, second, third]);
  });

  it("continues with later facts after one bridge delivery fails", async () => {
    const submitted: InputObservation[] = [];
    const queue = new InputObservationDispatchQueue(async (observation) => {
      submitted.push(observation);
      if (observation.kind === "singleClick") throw new Error("bridge unavailable");
    });

    void queue.report(first);
    void queue.report(third);
    await queue.flush();

    expect(submitted).toEqual([first, third]);
  });
});

import type { InputObservation } from "./pet-model";

export type InputObservationSubmitter = (observation: InputObservation) => Promise<unknown>;

/**
 * Serializes factual input delivery without interpreting the fact. Rust still
 * decides whether a fact starts a drag or changes any higher-level state.
 */
export class InputObservationDispatchQueue {
  private tail: Promise<void> = Promise.resolve();

  constructor(private readonly submit: InputObservationSubmitter) {}

  report(observation: InputObservation): Promise<void> {
    const delivery = this.tail.then(async () => {
      await this.submit(observation);
    });
    // A failed IPC must not make every later factual observation disappear.
    this.tail = delivery.catch(() => undefined);
    return this.tail;
  }

  flush(): Promise<void> {
    return this.tail;
  }
}

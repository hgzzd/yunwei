import {
  parseBubbleDirective,
  parseTutorialBubbleDirective,
  type BubbleDirective,
  type BubbleExpiredObservation,
  type TutorialBubbleDirective,
} from "./pet-model";
import { RuntimeSnapshotReceiver } from "./runtime-snapshot-receiver";

export interface BubbleView {
  visible: boolean;
  text: string;
  id: number | null;
  source: "regular" | "tutorial" | null;
}

export interface BubbleScheduler {
  schedule(delayMs: number, callback: () => void): () => void;
}

export type BubbleExpirySink = (observation: BubbleExpiredObservation) => void;

/** Presents Rust-authorized bubble state; it does not choose copy or decide when to speak. */
export class BubblePresenter {
  private regular: BubbleDirective | null = null;
  private tutorial: TutorialBubbleDirective | null = null;
  private lastRegularSequence = 0;
  private readonly snapshots = new RuntimeSnapshotReceiver();

  constructor(
    private readonly scheduler: BubbleScheduler,
    private readonly reportExpiry: BubbleExpirySink,
    private readonly nowMs: () => number = Date.now,
  ) {}

  acceptRegularDirective(payload: unknown): BubbleView | null {
    const directive = parseBubbleDirective(payload);
    if (!directive || directive.sequence <= this.lastRegularSequence) return null;
    this.lastRegularSequence = directive.sequence;
    if (this.snapshots.current()?.visible === false) return this.current();
    if (directive.replacePolicy === "onlyIfVacant" && (this.regular || this.tutorial?.visible)) {
      return this.current();
    }
    this.regular = directive;
    const remainingMs = directive.issuedAtMs + directive.durationMs - this.nowMs();
    if (remainingMs <= 0) {
      this.expireRegular(directive);
      return this.current();
    }
    this.scheduler.schedule(remainingMs, () => this.expireRegular(directive));
    return this.current();
  }

  acceptTutorialDirective(payload: unknown): BubbleView | null {
    const directive = parseTutorialBubbleDirective(payload);
    if (!directive || (this.tutorial && directive.sequence <= this.tutorial.sequence)) return null;
    this.tutorial = directive;
    return this.current();
  }

  acceptRuntimeSnapshot(payload: unknown): BubbleView | null {
    const accepted = this.snapshots.accept(payload);
    if (!accepted) return null;
    if (!accepted.visible) this.regular = null;
    return this.current();
  }

  current(): BubbleView {
    if (this.snapshots.current()?.visible !== true) return hiddenView();
    if (this.tutorial?.visible) {
      return { visible: true, text: this.tutorial.text ?? "", id: this.tutorial.id, source: "tutorial" };
    }
    if (this.regular) {
      return { visible: true, text: this.regular.text, id: this.regular.id, source: "regular" };
    }
    return hiddenView();
  }

  private expireRegular(directive: BubbleDirective): void {
    if (this.regular?.sequence !== directive.sequence || this.regular.id !== directive.id) return;
    this.regular = null;
    this.reportExpiry({
      protocolVersion: 2,
      sequence: directive.sequence,
      id: directive.id,
      kind: "expired",
    });
  }
}

function hiddenView(): BubbleView {
  return { visible: false, text: "", id: null, source: null };
}

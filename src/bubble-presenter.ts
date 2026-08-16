import {
  RuntimeSnapshotReceiverV3,
  parseBubbleCommitV3,
  parseBubblePresentationAcceptedV3,
  type BubbleDirectiveV3,
  type BubbleElapsedV3,
  type BubbleEpochMessageV3,
} from "./runtime-protocol";

export interface BubbleView {
  visible: boolean;
  text: string;
  id: number | null;
  source: BubbleDirectiveV3["source"] | null;
}

export interface BubbleScheduler {
  schedule(delayMs: number, callback: () => void): () => void;
}

export type BubbleElapsedSink = (observation: BubbleElapsedV3) => void;

/**
 * Strict renderer for Rust's v3 bubble state machine.
 *
 * This class can prepare and paint content, but it cannot choose, replace, hide,
 * or expire a bubble. Those decisions are recovered from complete Rust snapshots.
 */
export class BubblePresenter {
  private readonly snapshots = new RuntimeSnapshotReceiverV3();
  private view: BubbleView = hiddenView();
  private directive: BubbleDirectiveV3 | null = null;
  private stage: "vacant" | "pending" | "prepared" | "windowShown" | "presented" | "closed" = "vacant";
  private preparedKey: string | null = null;
  private committedKey: string | null = null;
  private presentedPendingKey: string | null = null;
  private presentedReportedKey: string | null = null;
  private elapsedScheduledKey: string | null = null;
  private cancelElapsed: (() => void) | null = null;
  private elapsedGeneration = 0;
  private lastCommitSequence = 0;
  private lastAcceptanceSequence = 0;

  constructor(
    private readonly rendererEpoch: number,
    private readonly scheduler: BubbleScheduler,
    private readonly reportElapsed: BubbleElapsedSink,
    private readonly nextSequence: () => number,
  ) {}

  /** Accepts the sole reconnect/recovery authority and optionally produces BubblePrepared. */
  acceptRuntimeSnapshot(payload: unknown): BubbleEpochMessageV3 | null {
    if (!this.snapshots.accept(payload)) return null;
    const snapshot = this.snapshots.current();
    if (!snapshot) return null;

    const state = snapshot.bubbleRuntimeState;
    const directive = state.directive;
    if (snapshot.visibility !== "visible"
      || !directive
      || directive.visibleSessionEpoch !== snapshot.visibleSessionEpoch
      || state.rendererEpoch !== this.rendererEpoch
      || state.stage === "vacant"
      || state.stage === "closed") {
      this.clearFromAuthority();
      return null;
    }

    const previousKey = this.directive ? directiveKey(this.directive, this.rendererEpoch) : null;
    const key = directiveKey(directive, this.rendererEpoch);
    if (previousKey !== key) this.cancelElapsedReport();
    this.directive = directive;
    this.stage = state.stage;

    if (state.stage === "presented") {
      this.view = visibleView(directive);
      this.committedKey = key;
      this.presentedPendingKey = null;
      this.presentedReportedKey = key;
      if (this.elapsedScheduledKey !== key) {
        this.scheduleElapsed(directive, state.visibleRemainingMs ?? 0);
      }
      return null;
    }

    const committed = state.stage === "windowShown" && this.committedKey === key;
    this.view = contentView(directive, committed);
    if (!committed) this.presentedPendingKey = null;

    if (state.stage !== "pending" || this.preparedKey === key) return null;
    this.preparedKey = key;
    return this.epochObservation(directive.id);
  }

  /** Authorizes visibility; the caller must paint and then invoke visibleFramePresented(). */
  acceptCommit(payload: unknown): boolean {
    const commit = parseBubbleCommitV3(payload);
    if (!commit || commit.sequence <= this.lastCommitSequence) return false;
    this.lastCommitSequence = commit.sequence;
    if (!this.directive) return false;
    const key = directiveKey(this.directive, this.rendererEpoch);
    if ((this.stage !== "pending" && this.stage !== "prepared" && this.stage !== "windowShown")
      || commit.id !== this.directive.id
      || commit.rendererEpoch !== this.rendererEpoch) return false;

    this.committedKey = key;
    this.presentedPendingKey = key;
    this.view = visibleView(this.directive);
    return true;
  }

  /** Produces BubblePresented once, after the committed content reached a visible frame. */
  visibleFramePresented(): BubbleEpochMessageV3 | null {
    if (!this.directive || !this.view.visible) return null;
    const key = directiveKey(this.directive, this.rendererEpoch);
    if (this.presentedPendingKey !== key || this.presentedReportedKey === key) return null;
    this.presentedPendingKey = null;
    this.presentedReportedKey = key;
    return this.epochObservation(this.directive.id);
  }

  /** Starts the non-authoritative elapsed reporter only after Rust accepts presentation. */
  acceptPresentationAccepted(payload: unknown): boolean {
    const accepted = parseBubblePresentationAcceptedV3(payload);
    if (!accepted || accepted.sequence <= this.lastAcceptanceSequence) return false;
    this.lastAcceptanceSequence = accepted.sequence;
    if (!this.directive) return false;
    const key = directiveKey(this.directive, this.rendererEpoch);
    if (accepted.id !== this.directive.id
      || accepted.rendererEpoch !== this.rendererEpoch
      || this.presentedReportedKey !== key
      || this.elapsedScheduledKey === key) return false;

    this.scheduleElapsed(this.directive, accepted.durationMs);
    return true;
  }

  current(): BubbleView {
    return this.view;
  }

  private epochObservation(id: number): BubbleEpochMessageV3 {
    return {
      protocolVersion: 3,
      sequence: this.nextSequence(),
      id,
      rendererEpoch: this.rendererEpoch,
    };
  }

  private scheduleElapsed(directive: BubbleDirectiveV3, delayMs: number): void {
    this.cancelElapsedReport();
    const key = directiveKey(directive, this.rendererEpoch);
    const generation = this.elapsedGeneration;
    this.elapsedScheduledKey = key;
    this.cancelElapsed = this.scheduler.schedule(delayMs, () => {
      if (generation !== this.elapsedGeneration
        || this.elapsedScheduledKey !== key
        || !this.directive
        || directiveKey(this.directive, this.rendererEpoch) !== key) return;
      this.cancelElapsed = null;
      this.elapsedScheduledKey = null;
      this.elapsedGeneration += 1;
      this.reportElapsed({ protocolVersion: 3, sequence: this.nextSequence(), id: directive.id });
    });
  }

  private cancelElapsedReport(): void {
    this.cancelElapsed?.();
    this.cancelElapsed = null;
    this.elapsedScheduledKey = null;
    this.elapsedGeneration += 1;
  }

  private clearFromAuthority(): void {
    this.cancelElapsedReport();
    this.directive = null;
    this.stage = "vacant";
    this.view = hiddenView();
    this.preparedKey = null;
    this.committedKey = null;
    this.presentedPendingKey = null;
    this.presentedReportedKey = null;
  }
}

function directiveKey(directive: BubbleDirectiveV3, rendererEpoch: number): string {
  return `${directive.visibleSessionEpoch}:${directive.sequence}:${directive.id}:${rendererEpoch}`;
}

function contentView(directive: BubbleDirectiveV3, visible: boolean): BubbleView {
  return { visible, text: directive.text, id: directive.id, source: directive.source };
}

function visibleView(directive: BubbleDirectiveV3): BubbleView {
  return contentView(directive, true);
}

function hiddenView(): BubbleView {
  return { visible: false, text: "", id: null, source: null };
}

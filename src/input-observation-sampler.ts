import type { InputObservation } from "./pet-model";

export interface RawPointerFact {
  kind: "pointerDown" | "pointerMove" | "pointerUp" | "pointerCancel" | "pointerLeave";
  occurredAtMs: number;
  pointerId: number;
  screenX: number;
  screenY: number;
  buttons: number;
}

export interface RawTickFact {
  kind: "tick";
  occurredAtMs: number;
}

export interface RawVisibilityFact {
  kind: "visibilityChanged";
  occurredAtMs: number;
  visible: boolean;
}

export type RawInputFact = RawPointerFact | RawTickFact | RawVisibilityFact;

interface Point {
  pointerId: number;
  x: number;
  y: number;
  atMs: number;
}

interface PendingClick {
  point: Point;
  startedAtMs: number;
  count: number;
  deadlineMs: number;
}

interface HoverCandidate {
  anchor: Point;
  emitted: boolean;
}

interface PettingCandidate {
  start: Point;
  last: Point;
  pathLength: number;
}

export class InputObservationSampler {
  private visible = false;
  private pointerDown: Point | null = null;
  private dragging = false;
  private pendingDragMove: Point | null = null;
  private lastDragPoint: Point | null = null;
  private pendingClick: PendingClick | null = null;
  private hover: HoverCandidate | null = null;
  private petting: PettingCandidate | null = null;

  observe(fact: RawInputFact): InputObservation[] {
    const occurredAtMs = normalizeTime(fact.occurredAtMs);
    if (fact.kind === "visibilityChanged") {
      const cancelled = !fact.visible ? this.cancelActiveDrag(occurredAtMs) : [];
      this.visible = fact.visible;
      if (!fact.visible) this.reset();
      return cancelled;
    }
    if (!this.visible) return [];
    if (fact.kind === "tick") return [
      ...this.flushClick(occurredAtMs),
      ...this.flushHover(occurredAtMs),
    ];

    const point = toPoint(fact);
    if (fact.kind === "pointerLeave" && !this.pointerDown) {
      this.hover = null;
      this.petting = null;
      return [];
    }
    if (fact.kind === "pointerDown") {
      if (fact.buttons !== 1) return [];
      if (this.pointerDown && this.pointerDown.pointerId !== fact.pointerId) return [];
      this.hover = null;
      this.petting = null;
      this.pointerDown = point;
      this.dragging = false;
      this.lastDragPoint = null;
      return [];
    }
    if (fact.kind === "pointerMove" && this.pointerDown?.pointerId === fact.pointerId) {
      if (!this.dragging && distance(point, this.pointerDown) >= 6) {
        this.dragging = true;
        this.pendingDragMove = point;
        this.lastDragPoint = point;
        return [{ kind: "dragStarted", occurredAtMs: this.pointerDown.atMs,
          pointerXPhysical: this.pointerDown.x, pointerYPhysical: this.pointerDown.y }];
      }
      if (this.dragging) {
        this.pendingDragMove = point;
        this.lastDragPoint = point;
      }
      return [];
    }
    if (fact.kind === "pointerMove" && fact.buttons === 0 && !this.pointerDown) {
      if (!this.hover || point.pointerId !== this.hover.anchor.pointerId
        || distance(point, this.hover.anchor) > 8) {
        this.hover = { anchor: point, emitted: false };
      }
      return this.observePetting(point);
    }
    if (fact.kind === "pointerCancel" && this.pointerDown?.pointerId === fact.pointerId) {
      if (this.dragging) {
        const observation: InputObservation = { kind: "dragEnded", occurredAtMs,
          pointerXPhysical: fact.screenX, pointerYPhysical: fact.screenY, cancelled: true };
        this.resetPointerGesture();
        return [observation];
      }
      this.resetPointerGesture();
      return [];
    }
    if (fact.kind === "pointerUp" && this.pointerDown?.pointerId === fact.pointerId) {
      if (this.dragging) {
        this.pointerDown = null;
        this.dragging = false;
        this.pendingDragMove = null;
        return [{ kind: "dragEnded", occurredAtMs,
          pointerXPhysical: fact.screenX, pointerYPhysical: fact.screenY, cancelled: false }];
      }
      this.pointerDown = null;
      if (this.pendingClick
        && occurredAtMs <= this.pendingClick.deadlineMs
        && distance(point, this.pendingClick.point) <= 18) {
        const count = Math.min(this.pendingClick.count + 1, 8);
        const startedAtMs = this.pendingClick.startedAtMs;
        this.pendingClick = { point, startedAtMs, count, deadlineMs: occurredAtMs + 350 };
        return [{ kind: "repeatedClick", occurredAtMs, count,
          durationMs: Math.max(1, occurredAtMs - startedAtMs) }];
      }
      const previousSingle = this.pendingClick?.count === 1
        ? [{ kind: "singleClick", occurredAtMs: this.pendingClick.point.atMs } as const]
        : [];
      this.pendingClick = { point, startedAtMs: occurredAtMs, count: 1,
        deadlineMs: occurredAtMs + 350 };
      return previousSingle;
    }
    return [];
  }

  flushDragMove(): InputObservation[] {
    if (!this.visible || !this.dragging || !this.pendingDragMove) return [];
    const point = this.pendingDragMove;
    this.pendingDragMove = null;
    return [{ kind: "dragMoved", occurredAtMs: point.atMs,
      pointerXPhysical: point.x, pointerYPhysical: point.y }];
  }

  nextDeadlineMs(): number | null {
    const deadlines: number[] = [];
    if (this.pendingClick) deadlines.push(this.pendingClick.deadlineMs);
    if (this.hover && !this.hover.emitted) deadlines.push(this.hover.anchor.atMs + 1200);
    return deadlines.length > 0 ? Math.min(...deadlines) : null;
  }

  private flushClick(nowMs: number): InputObservation[] {
    if (!this.pendingClick || nowMs < this.pendingClick.deadlineMs) return [];
    const occurredAtMs = this.pendingClick.point.atMs;
    const count = this.pendingClick.count;
    this.pendingClick = null;
    return count === 1 ? [{ kind: "singleClick", occurredAtMs }] : [];
  }

  private flushHover(nowMs: number): InputObservation[] {
    if (!this.hover || this.hover.emitted || nowMs - this.hover.anchor.atMs < 1200) return [];
    this.hover.emitted = true;
    return [{ kind: "hover", occurredAtMs: nowMs, durationMs: nowMs - this.hover.anchor.atMs }];
  }

  private observePetting(point: Point): InputObservation[] {
    if (!this.petting || this.petting.last.pointerId !== point.pointerId
      || point.atMs - this.petting.last.atMs > 250) {
      this.petting = { start: point, last: point, pathLength: 0 };
      return [];
    }
    this.petting.pathLength += distance(point, this.petting.last);
    this.petting.last = point;
    const durationMs = point.atMs - this.petting.start.atMs;
    const pathLength = this.petting.pathLength;
    if (durationMs < 600 || pathLength < 90
      || distance(point, this.petting.start) / pathLength > 0.65) return [];
    this.petting = null;
    return [{ kind: "petting", occurredAtMs: point.atMs, durationMs, pathLength }];
  }

  private cancelActiveDrag(occurredAtMs: number): InputObservation[] {
    if (!this.dragging || !this.pointerDown) return [];
    const point = this.lastDragPoint ?? this.pointerDown;
    return [{ kind: "dragEnded", occurredAtMs,
      pointerXPhysical: point.x, pointerYPhysical: point.y, cancelled: true }];
  }

  private resetPointerGesture(): void {
    this.pointerDown = null;
    this.dragging = false;
    this.pendingDragMove = null;
    this.lastDragPoint = null;
  }

  private reset(): void {
    this.resetPointerGesture();
    this.pendingClick = null;
    this.hover = null;
    this.petting = null;
  }
}

function toPoint(fact: RawPointerFact): Point {
  return { pointerId: fact.pointerId, x: fact.screenX, y: fact.screenY, atMs: normalizeTime(fact.occurredAtMs) };
}

function distance(a: Point, b: Point): number {
  return Math.hypot(a.x - b.x, a.y - b.y);
}

function normalizeTime(value: number): number {
  return Number.isFinite(value) ? Math.max(0, Math.floor(value)) : 0;
}

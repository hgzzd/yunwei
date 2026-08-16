import {
  RUNTIME_PROTOCOL_VERSION,
  parsePointerSessionAckV3,
  type InputObservationV3,
  type PointerSessionAckV3,
  type PointerSessionCloseV3,
  type PointerSessionOpenV3,
} from "./runtime-protocol";

export interface PointerSessionPoint {
  pointerId: number;
  xLogical: number;
  yLogical: number;
  occurredAtMs: number;
}

export interface PointerSessionPort {
  open(request: PointerSessionOpenV3): Promise<PointerSessionAckV3>;
  observe(observation: InputObservationV3): Promise<void>;
  close(close: PointerSessionCloseV3): Promise<void>;
}

export interface PointerSessionResolutionPort {
  click?(down: PointerSessionPoint, up: PointerSessionPoint): void;
  dragStarted?(pointerId: number): void;
  ended?(pointerId: number): void;
}

interface ActiveSession {
  sessionId: number;
  pointerId: number;
  origin: PointerSessionPoint;
  thresholdX: number;
  thresholdY: number;
  accepted: boolean;
  sessionEpoch: number | null;
  dragging: boolean;
  latestMove: PointerSessionPoint | null;
  terminal: { reason: "released" | "cancelled"; point: PointerSessionPoint } | null;
  dragStartDelivery: Promise<void> | null;
}

export class PointerSessionController {
  private nextSequence = 1;
  private nextSessionId = 1;
  private active: ActiveSession | null = null;

  constructor(
    private readonly port: PointerSessionPort,
    private readonly resolution: PointerSessionResolutionPort = {},
  ) {}

  async pointerDown(point: PointerSessionPoint): Promise<void> {
    if (this.active || point.pointerId < 0) return;
    const session: ActiveSession = {
      sessionId: this.nextSessionId++, pointerId: point.pointerId, origin: point,
      thresholdX: Number.POSITIVE_INFINITY,
      thresholdY: Number.POSITIVE_INFINITY, accepted: false, dragging: false,
      sessionEpoch: null,
      latestMove: null, terminal: null,
      dragStartDelivery: null,
    };
    this.active = session;
    const request: PointerSessionOpenV3 = {
      protocolVersion: RUNTIME_PROTOCOL_VERSION,
      sequence: this.nextSequence++,
      sessionId: session.sessionId,
      pointerId: session.pointerId,
      clientOccurredAtMs: normalizeTime(point.occurredAtMs),
    };
    let payload: PointerSessionAckV3;
    const response = this.port.open(request);
    try {
      payload = await settleBeforeDeadline(response, 250);
    } catch {
      if (this.active === session) this.endSession(session);
      void response.then((latePayload) => {
        const lateAck = parsePointerSessionAckV3(latePayload);
        if (!lateAck?.accepted || lateAck.sessionId !== request.sessionId) return;
        this.nextSequence = Math.max(this.nextSequence, lateAck.sequence + 1);
        this.sendClose(session, "timeout");
      }).catch(() => undefined);
      return;
    }
    if (this.active !== session) return;
    const ack = parsePointerSessionAckV3(payload);
    if (!ack || !ack.accepted || ack.sequence <= request.sequence
      || ack.sessionId !== request.sessionId) {
      this.endSession(session);
      return;
    }
    session.accepted = true;
    session.sessionEpoch = ack.sessionEpoch!;
    this.nextSequence = Math.max(this.nextSequence, ack.sequence + 1);
    session.thresholdX = ack.dragThresholdXLogical!;
    session.thresholdY = ack.dragThresholdYLogical!;
    if (session.terminal) {
      const terminal = session.terminal;
      try {
        await this.sendClose(session, terminal.reason);
        this.resolveReleasedClick(session, terminal);
      } catch {
        // A failed authoritative close must not be converted into a click.
      } finally {
        this.endSession(session);
      }
      return;
    }
    if (session.latestMove) this.maybeStartDrag(session, session.latestMove);
  }

  pointerMove(point: PointerSessionPoint): void {
    const session = this.match(point.pointerId);
    if (!session || session.dragging) return;
    session.latestMove = point;
    if (session.accepted) this.maybeStartDrag(session, point);
  }

  pointerUp(point: PointerSessionPoint): void {
    this.finish(point, "released");
  }

  pointerCancel(point: PointerSessionPoint): void {
    this.finish(point, "cancelled");
  }

  lostPointerCapture(pointerId: number): void {
    const session = this.match(pointerId);
    if (!session || session.dragging) return;
    this.finish(session.latestMove ?? session.origin, "cancelled");
  }

  isActive(): boolean {
    return this.active !== null;
  }

  isDragging(): boolean {
    return this.active?.dragging ?? false;
  }

  authoritativeEnd(sessionId: number, pointerId: number, sessionEpoch: number): void {
    const session = this.match(pointerId);
    if (!session || session.sessionId !== sessionId || session.sessionEpoch !== sessionEpoch
      || !session.accepted) return;
    this.endSession(session);
  }

  private match(pointerId: number): ActiveSession | null {
    return this.active?.pointerId === pointerId ? this.active : null;
  }

  private maybeStartDrag(session: ActiveSession, point: PointerSessionPoint): void {
    if (session.dragging || !session.accepted) return;
    const dx = Math.abs(point.xLogical - session.origin.xLogical);
    const dy = Math.abs(point.yLogical - session.origin.yLogical);
    if (dx < session.thresholdX && dy < session.thresholdY) return;
    session.dragging = true;
    this.resolution.dragStarted?.(session.pointerId);
    const observation: InputObservationV3 = {
      protocolVersion: RUNTIME_PROTOCOL_VERSION,
      sequence: this.nextSequence++,
      kind: "dragStarted",
      sessionId: session.sessionId,
      pointerId: session.pointerId,
      sessionSequence: 1,
      metrics: null,
    };
    const delivery = this.port.observe(observation);
    session.dragStartDelivery = delivery;
    void delivery.catch(() => {
      if (this.active !== session) return;
      this.sendClose(session, "cancelled");
      this.endSession(session);
    });
  }

  private finish(point: PointerSessionPoint, reason: "released" | "cancelled"): void {
    const session = this.match(point.pointerId);
    if (!session) return;
    if (!session.accepted) {
      session.terminal ??= { reason, point };
      return;
    }
    const terminal = { reason, point };
    if (session.dragging) {
      void this.sendClose(session, reason);
      return;
    }
    void this.sendClose(session, reason)
      .then(
        () => {
          this.resolveReleasedClick(session, terminal);
          this.endSession(session);
        },
        () => this.endSession(session),
      );
  }

  private resolveReleasedClick(
    session: ActiveSession,
    terminal: { reason: "released" | "cancelled"; point: PointerSessionPoint },
  ): void {
    if (terminal.reason !== "released" || session.dragging) return;
    const dx = Math.abs(terminal.point.xLogical - session.origin.xLogical);
    const dy = Math.abs(terminal.point.yLogical - session.origin.yLogical);
    if (dx >= session.thresholdX || dy >= session.thresholdY) return;
    this.resolution.click?.(session.origin, terminal.point);
  }

  private sendClose(session: ActiveSession, reason: "released" | "cancelled" | "timeout"): Promise<void> {
    const close: PointerSessionCloseV3 = {
      protocolVersion: RUNTIME_PROTOCOL_VERSION,
      sequence: this.nextSequence++,
      sessionId: session.sessionId,
      pointerId: session.pointerId,
      reason,
    };
    if (session.dragStartDelivery) {
      return session.dragStartDelivery.then(
        () => this.port.close(close),
        () => this.port.close(close),
      );
    }
    return this.port.close(close);
  }

  private endSession(session: ActiveSession): void {
    if (this.active !== session) return;
    this.active = null;
    this.resolution.ended?.(session.pointerId);
  }
}

function normalizeTime(value: number): number {
  return Number.isFinite(value) ? Math.max(0, Math.floor(value)) : 0;
}

function settleBeforeDeadline<T>(work: Promise<T>, milliseconds: number): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = globalThis.setTimeout(
      () => reject(new Error("pointer session acknowledgement timed out")),
      milliseconds,
    );
    void work.then(
      (value) => {
        globalThis.clearTimeout(timer);
        resolve(value);
      },
      (error: unknown) => {
        globalThis.clearTimeout(timer);
        reject(error);
      },
    );
  });
}

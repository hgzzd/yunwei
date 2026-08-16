export const RUNTIME_PROTOCOL_VERSION = 3 as const;

const MOTION_KINDS = ["idle", "walk", "jump", "landing", "drag"] as const;
const FACINGS = ["left", "right"] as const;
const PRESENTATION_PHASES = [
  "idleLoop",
  "walkCycle",
  "jumpPrepare",
  "jumpAscend",
  "jumpApex",
  "jumpDescend",
  "landCompress",
  "landRecover",
  "dragVisual",
] as const;
const POINTER_OUTCOMES = ["accepted", "rejected", "timeout"] as const;
const INPUT_KINDS = ["singleClick", "repeatedClick", "hover", "petting", "dragStarted", "dragEnded"] as const;
const POINTER_CLOSE_REASONS = ["released", "cancelled", "timeout", "lostCapture"] as const;
const POINTER_END_OUTCOMES = ["released", "cancelled"] as const;
const IN_PLACE_ACTIONS = ["blink", "breath", "earFlick", "tailFlick", "headTilt", "earsBack", "relax", "held", "stretch", "sit", "shortSleep"] as const;
const ACTION_SOURCES = ["liveness", "interaction"] as const;
const ACTION_PLAYBACK = ["oneShot", "held"] as const;
const ACTION_RESULTS = ["completed", "cancelled", "failed"] as const;
const BUBBLE_SOURCES = ["tutorial", "interaction", "ambient"] as const;
const BUBBLE_CATEGORIES = ["greeting", "click", "petting", "drag", "ambient"] as const;
const BUBBLE_STAGES = ["vacant", "pending", "prepared", "windowShown", "presented", "closed"] as const;
const BEHAVIORS = ["idle", "walking", "jumping", "landing", "dragged"] as const;

export interface WorldPointV3 {
  monitorId: string;
  xLogical: number;
  yLogical: number;
}

export interface HomeAnchorV3 {
  monitorId: string | null;
  normalizedAnchorX: number;
  normalizedAnchorY: number;
  reference: "spriteBottomCenter";
  footingPreference: FootingV3["source"];
  lastKnownGoodAtMs: number;
}

export interface MotionArcV3 {
  apex: WorldPointV3;
  startOffsetMs: number;
  endOffsetMs: number;
}

export interface PhaseSliceV3 {
  phase: (typeof PRESENTATION_PHASES)[number];
  startOffsetMs: number;
  durationMs: number;
}

export interface MotionPlanV3 {
  protocolVersion: 3;
  sequence: number;
  id: number;
  kind: (typeof MOTION_KINDS)[number];
  durationMs: number;
  elapsedAtDispatchMs: number;
  from: WorldPointV3;
  to: WorldPointV3;
  arc: MotionArcV3 | null;
  facing: (typeof FACINGS)[number];
  phaseSchedule: PhaseSliceV3[];
}

export interface PointerSessionOpenV3 {
  protocolVersion: 3; sequence: number; sessionId: number; pointerId: number; clientOccurredAtMs: number;
}
export interface PointerSessionAckV3 {
  protocolVersion: 3; sequence: number; sessionId: number; accepted: boolean;
  sessionEpoch?: number; dragThresholdXLogical?: number; dragThresholdYLogical?: number;
  outcome: (typeof POINTER_OUTCOMES)[number];
}
export interface InputObservationV3 {
  protocolVersion: 3; sequence: number; kind: (typeof INPUT_KINDS)[number];
  sessionId?: number; pointerId?: number; sessionSequence?: number;
  metrics?: { clickCount?: number; durationMs?: number; pathLengthLogical?: number; cancelled?: boolean } | null;
}
export interface PointerSessionCloseV3 {
  protocolVersion: 3; sequence: number; sessionId: number; pointerId: number;
  reason: (typeof POINTER_CLOSE_REASONS)[number];
}
export interface PointerSessionEndedV3 {
  protocolVersion: 3; sequence: number; sessionId: number; pointerId: number;
  sessionEpoch: number;
  outcome: (typeof POINTER_END_OUTCOMES)[number];
}
export interface InPlaceActionDirectiveV3 {
  protocolVersion: 3; sequence: number; id: number; visibleSessionEpoch: number;
  action: (typeof IN_PLACE_ACTIONS)[number]; source: (typeof ACTION_SOURCES)[number];
  playback: (typeof ACTION_PLAYBACK)[number]; maxDurationMs: number;
}
export interface InPlaceActionObservationV3 {
  protocolVersion: 3; sequence: number; directiveId: number; result: (typeof ACTION_RESULTS)[number];
}
export interface BubbleDirectiveV3 {
  protocolVersion: 3; sequence: number; id: number; visibleSessionEpoch: number;
  source: (typeof BUBBLE_SOURCES)[number]; priority: number;
  category: (typeof BUBBLE_CATEGORIES)[number]; text: string; anchor: "abovePet";
  deliveryTimeoutMs: number; durationMs: number; replacement: "replaceCurrent" | "onlyIfVacant";
}
export interface BubbleRendererReadyV3 {
  protocolVersion: 3; sequence: number; rendererEpoch: number; windowKind: "bubble";
}
export interface BubbleRendererReadyAckV3 {
  protocolVersion: 3; sequence: number; rendererEpoch: number; accepted: boolean; outcome: "accepted" | "rejected";
}
export interface BubbleEpochMessageV3 {
  protocolVersion: 3; sequence: number; id: number; rendererEpoch: number;
}
export interface BubblePresentationAcceptedV3 extends BubbleEpochMessageV3 { durationMs: number; }
export interface BubbleElapsedV3 { protocolVersion: 3; sequence: number; id: number; }
export interface RuntimeSnapshotV3 {
  protocolVersion: 3; sequence: number; visibleSessionEpoch: number; visibility: "visible" | "hidden";
  behavior: (typeof BEHAVIORS)[number]; appliedPosition: WorldPointV3; footing: FootingV3;
  homeAnchor: HomeAnchorV3 | null; provisionalDrop: WorldPointV3 | null;
  activeMotionPlan: MotionPlanV3 | null; activeInPlaceAction: InPlaceActionDirectiveV3 | null;
  activeInPlaceActionRemainingMs: number | null;
  bubbleRuntimeState: BubbleRuntimeStateV3; pointerPresentation: PointerPresentationV3 | null;
}
export interface FootingV3 {
  id: string; monitorId: string; topYLogical: number; minXLogical: number; maxXLogical: number;
  source: "desktopWorkArea" | "foregroundWindowTop";
}
export interface BubbleRuntimeStateV3 {
  stage: (typeof BUBBLE_STAGES)[number]; directive: BubbleDirectiveV3 | null; rendererEpoch: number | null;
  deliveryRemainingMs: number | null; visibleRemainingMs: number | null;
}
export interface PointerPresentationV3 {
  sessionId: number; sessionEpoch: number | null; stage: "pending" | "accepted" | "dragging";
}

export interface MotionPlanSampleV3 {
  planId: number;
  phase: PhaseSliceV3["phase"];
  phaseElapsedMs: number;
  facing: MotionPlanV3["facing"];
  position: WorldPointV3;
}

export function parseMotionPlanV3(value: unknown): MotionPlanV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, [
    "protocolVersion", "sequence", "id", "kind", "durationMs", "elapsedAtDispatchMs",
    "from", "to", "arc", "facing", "phaseSchedule",
  ])) return null;
  if (value.protocolVersion !== RUNTIME_PROTOCOL_VERSION
    || !positiveSafeInteger(value.sequence)
    || !positiveSafeInteger(value.id)
    || !isEnum(value.kind, MOTION_KINDS)
    || !positiveSafeInteger(value.durationMs)
    || !nonNegativeSafeInteger(value.elapsedAtDispatchMs)
    || value.elapsedAtDispatchMs > value.durationMs
    || !isEnum(value.facing, FACINGS)) return null;
  const from = parseWorldPoint(value.from);
  const to = parseWorldPoint(value.to);
  const arc = value.arc === null ? null : parseMotionArc(value.arc);
  const phaseSchedule = parsePhaseSchedule(value.phaseSchedule, value.durationMs);
  if (!from || !to || from.monitorId !== to.monitorId || value.arc !== null && !arc || !phaseSchedule) return null;
  if (arc && arc.apex.monitorId !== from.monitorId) return null;
  return {
    protocolVersion: RUNTIME_PROTOCOL_VERSION,
    sequence: value.sequence,
    id: value.id,
    kind: value.kind,
    durationMs: value.durationMs,
    elapsedAtDispatchMs: value.elapsedAtDispatchMs,
    from,
    to,
    arc,
    facing: value.facing,
    phaseSchedule,
  };
}

export function sampleMotionPlanV3(plan: MotionPlanV3, localElapsedMs: number): MotionPlanSampleV3 {
  const elapsed = Math.min(plan.durationMs, plan.elapsedAtDispatchMs + Math.max(0, localElapsedMs));
  const phase = plan.phaseSchedule.find((slice) => elapsed < slice.startOffsetMs + slice.durationMs)
    ?? plan.phaseSchedule[plan.phaseSchedule.length - 1]!;
  return {
    planId: plan.id,
    phase: phase.phase,
    phaseElapsedMs: Math.max(0, elapsed - phase.startOffsetMs),
    facing: plan.facing,
    position: positionAt(plan, elapsed),
  };
}

export function parsePointerSessionOpenV3(value: unknown): PointerSessionOpenV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["protocolVersion", "sequence", "sessionId", "pointerId", "clientOccurredAtMs"])
    || !validHeader(value) || !positiveSafeInteger(value.sessionId) || !nonNegativeSafeInteger(value.pointerId)
    || !nonNegativeSafeInteger(value.clientOccurredAtMs)) return null;
  return value as unknown as PointerSessionOpenV3;
}

export function parsePointerSessionAckV3(value: unknown): PointerSessionAckV3 | null {
  const keys = ["protocolVersion", "sequence", "sessionId", "accepted", "sessionEpoch", "dragThresholdXLogical", "dragThresholdYLogical", "outcome"];
  if (!isRecord(value) || !hasAllowedKeys(value, keys) || !hasKeys(value, ["protocolVersion", "sequence", "sessionId", "accepted", "outcome"])
    || !validHeader(value) || !positiveSafeInteger(value.sessionId) || typeof value.accepted !== "boolean"
    || !isEnum(value.outcome, POINTER_OUTCOMES)) return null;
  if (value.accepted) {
    if (value.outcome !== "accepted" || !positiveSafeInteger(value.sessionEpoch)
      || !positiveFiniteNumber(value.dragThresholdXLogical) || !positiveFiniteNumber(value.dragThresholdYLogical)) return null;
  } else if (value.outcome === "accepted" || value.sessionEpoch !== undefined
    || value.dragThresholdXLogical !== undefined || value.dragThresholdYLogical !== undefined) return null;
  return value as unknown as PointerSessionAckV3;
}

export function parseInputObservationV3(value: unknown): InputObservationV3 | null {
  if (!isRecord(value) || !hasAllowedKeys(value, ["protocolVersion", "sequence", "kind", "sessionId", "pointerId", "sessionSequence", "metrics"])
    || !hasKeys(value, ["protocolVersion", "sequence", "kind"])
    || !validHeader(value) || !isEnum(value.kind, INPUT_KINDS)
    || value.metrics !== undefined && value.metrics !== null && !parseInputMetrics(value.metrics)) return null;
  const sessionAbsent = value.sessionId === undefined && value.pointerId === undefined && value.sessionSequence === undefined;
  const sessionComplete = positiveSafeInteger(value.sessionId) && nonNegativeSafeInteger(value.pointerId)
    && positiveSafeInteger(value.sessionSequence);
  if (!sessionAbsent && !sessionComplete) return null;
  if ((value.kind === "dragStarted" || value.kind === "dragEnded") && !sessionComplete) return null;
  return value as unknown as InputObservationV3;
}

export function parsePointerSessionCloseV3(value: unknown): PointerSessionCloseV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["protocolVersion", "sequence", "sessionId", "pointerId", "reason"])
    || !validHeader(value) || !positiveSafeInteger(value.sessionId) || !nonNegativeSafeInteger(value.pointerId)
    || !isEnum(value.reason, POINTER_CLOSE_REASONS)) return null;
  return value as unknown as PointerSessionCloseV3;
}

export function parsePointerSessionEndedV3(value: unknown): PointerSessionEndedV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["protocolVersion", "sequence", "sessionId", "pointerId", "sessionEpoch", "outcome"])
    || !validHeader(value) || !positiveSafeInteger(value.sessionId) || !nonNegativeSafeInteger(value.pointerId)
    || !positiveSafeInteger(value.sessionEpoch)
    || !isEnum(value.outcome, POINTER_END_OUTCOMES)) return null;
  return value as unknown as PointerSessionEndedV3;
}

export function parseInPlaceActionDirectiveV3(value: unknown): InPlaceActionDirectiveV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["protocolVersion", "sequence", "id", "visibleSessionEpoch", "action", "source", "playback", "maxDurationMs"])
    || !validHeader(value) || !positiveSafeInteger(value.id) || !positiveSafeInteger(value.visibleSessionEpoch)
    || !isEnum(value.action, IN_PLACE_ACTIONS) || !isEnum(value.source, ACTION_SOURCES)
    || !isEnum(value.playback, ACTION_PLAYBACK) || !integerInRange(value.maxDurationMs, 100, 120_000)) return null;
  if ((value.playback === "held") !== (value.action === "held")) return null;
  return value as unknown as InPlaceActionDirectiveV3;
}

export function parseInPlaceActionObservationV3(value: unknown): InPlaceActionObservationV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["protocolVersion", "sequence", "directiveId", "result"])
    || !validHeader(value) || !positiveSafeInteger(value.directiveId) || !isEnum(value.result, ACTION_RESULTS)) return null;
  return value as unknown as InPlaceActionObservationV3;
}

export function parseBubbleDirectiveV3(value: unknown): BubbleDirectiveV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["protocolVersion", "sequence", "id", "visibleSessionEpoch", "source", "priority", "category", "text", "anchor", "deliveryTimeoutMs", "durationMs", "replacement"])
    || !validHeader(value) || !positiveSafeInteger(value.id) || !positiveSafeInteger(value.visibleSessionEpoch)
    || !isEnum(value.source, BUBBLE_SOURCES) || !integerInRange(value.priority, 1, 3)
    || !isEnum(value.category, BUBBLE_CATEGORIES) || typeof value.text !== "string"
    || value.text.trim().length < 1 || [...value.text.trim()].length > 120 || value.anchor !== "abovePet"
    || !integerInRange(value.deliveryTimeoutMs, 100, 5_000) || !integerInRange(value.durationMs, 1_000, 10_000)
    || value.replacement !== "replaceCurrent" && value.replacement !== "onlyIfVacant") return null;
  return value as unknown as BubbleDirectiveV3;
}

export function parseBubbleRendererReadyV3(value: unknown): BubbleRendererReadyV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["protocolVersion", "sequence", "rendererEpoch", "windowKind"])
    || !validHeader(value) || !positiveSafeInteger(value.rendererEpoch) || value.windowKind !== "bubble") return null;
  return value as unknown as BubbleRendererReadyV3;
}

export function parseBubbleRendererReadyAckV3(value: unknown): BubbleRendererReadyAckV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["protocolVersion", "sequence", "rendererEpoch", "accepted", "outcome"])
    || !validHeader(value) || !positiveSafeInteger(value.rendererEpoch) || typeof value.accepted !== "boolean"
    || value.outcome !== "accepted" && value.outcome !== "rejected"
    || value.accepted !== (value.outcome === "accepted")) return null;
  return value as unknown as BubbleRendererReadyAckV3;
}

export const parseBubblePreparedV3 = parseBubbleEpochMessageV3;
export const parseBubbleCommitV3 = parseBubbleEpochMessageV3;
export const parseBubblePresentedV3 = parseBubbleEpochMessageV3;

function parseBubbleEpochMessageV3(value: unknown): BubbleEpochMessageV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["protocolVersion", "sequence", "id", "rendererEpoch"])
    || !validHeader(value) || !positiveSafeInteger(value.id) || !positiveSafeInteger(value.rendererEpoch)) return null;
  return value as unknown as BubbleEpochMessageV3;
}

export function parseBubblePresentationAcceptedV3(value: unknown): BubblePresentationAcceptedV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["protocolVersion", "sequence", "id", "rendererEpoch", "durationMs"])
    || !validHeader(value) || !positiveSafeInteger(value.id) || !positiveSafeInteger(value.rendererEpoch)
    || !integerInRange(value.durationMs, 1_000, 10_000)) return null;
  return value as unknown as BubblePresentationAcceptedV3;
}

export function parseBubbleElapsedV3(value: unknown): BubbleElapsedV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["protocolVersion", "sequence", "id"])
    || !validHeader(value) || !positiveSafeInteger(value.id)) return null;
  return value as unknown as BubbleElapsedV3;
}

export function parseRuntimeSnapshotV3(value: unknown): RuntimeSnapshotV3 | null {
  const keys = ["protocolVersion", "sequence", "visibleSessionEpoch", "visibility", "behavior", "appliedPosition", "footing", "homeAnchor", "provisionalDrop", "activeMotionPlan", "activeInPlaceAction", "activeInPlaceActionRemainingMs", "bubbleRuntimeState", "pointerPresentation"];
  if (!isRecord(value) || !hasOnlyKeys(value, keys) || !validHeader(value)
    || !positiveSafeInteger(value.visibleSessionEpoch) || value.visibility !== "visible" && value.visibility !== "hidden"
    || !isEnum(value.behavior, BEHAVIORS)) return null;
  const applied = parseWorldPoint(value.appliedPosition);
  const footing = parseFooting(value.footing);
  const home = value.homeAnchor === null ? null : parseHomeAnchor(value.homeAnchor);
  const provisional = value.provisionalDrop === null ? null : parseWorldPoint(value.provisionalDrop);
  const motion = value.activeMotionPlan === null ? null : parseMotionPlanV3(value.activeMotionPlan);
  const action = value.activeInPlaceAction === null ? null : parseInPlaceActionDirectiveV3(value.activeInPlaceAction);
  const bubble = parseBubbleRuntimeState(value.bubbleRuntimeState);
  const pointer = value.pointerPresentation === null ? null : parsePointerPresentation(value.pointerPresentation);
  if (!applied || !footing || applied.monitorId !== footing.monitorId
    || value.homeAnchor !== null && !home || value.provisionalDrop !== null && !provisional
    || value.activeMotionPlan !== null && !motion || value.activeInPlaceAction !== null && !action
    || !bubble || value.pointerPresentation !== null && !pointer
    || motion && motion.sequence >= value.sequence
    || action && (action.sequence >= value.sequence || action.visibleSessionEpoch !== value.visibleSessionEpoch)
    || bubble.directive && (bubble.directive.sequence >= value.sequence
      || bubble.directive.visibleSessionEpoch !== value.visibleSessionEpoch)
    || action === null && value.activeInPlaceActionRemainingMs !== null
    || action !== null && !integerInRange(value.activeInPlaceActionRemainingMs, 100, action.maxDurationMs)
    || motion && action
    || motion && bubble.stage !== "vacant" && bubble.stage !== "closed"
    || value.visibility === "hidden" && (motion || action
      || bubble.stage !== "vacant" && bubble.stage !== "closed")) return null;
  return value as unknown as RuntimeSnapshotV3;
}

export class RuntimeSnapshotReceiverV3 {
  private lastSequence = 0;
  private snapshot: RuntimeSnapshotV3 | null = null;

  accept(payload: unknown): boolean {
    const snapshot = parseRuntimeSnapshotV3(payload);
    if (!snapshot || snapshot.sequence <= this.lastSequence) return false;
    this.lastSequence = snapshot.sequence;
    this.snapshot = snapshot;
    return true;
  }

  current(): RuntimeSnapshotV3 | null {
    return this.snapshot;
  }
}

function positionAt(plan: MotionPlanV3, elapsed: number): WorldPointV3 {
  if (!plan.arc) return linearPosition(plan, elapsed / plan.durationMs);
  if (elapsed <= plan.arc.startOffsetMs) return plan.from;
  if (elapsed >= plan.arc.endOffsetMs) return plan.to;
  const t = (elapsed - plan.arc.startOffsetMs) / (plan.arc.endOffsetMs - plan.arc.startOffsetMs);
  const inverse = 1 - t;
  return {
    monitorId: plan.from.monitorId,
    xLogical: inverse * inverse * plan.from.xLogical
      + 2 * inverse * t * plan.arc.apex.xLogical + t * t * plan.to.xLogical,
    yLogical: inverse * inverse * plan.from.yLogical
      + 2 * inverse * t * plan.arc.apex.yLogical + t * t * plan.to.yLogical,
  };
}

function linearPosition(plan: MotionPlanV3, progress: number): WorldPointV3 {
  const t = Math.max(0, Math.min(1, progress));
  return {
    monitorId: plan.from.monitorId,
    xLogical: plan.from.xLogical + (plan.to.xLogical - plan.from.xLogical) * t,
    yLogical: plan.from.yLogical + (plan.to.yLogical - plan.from.yLogical) * t,
  };
}

function parseWorldPoint(value: unknown): WorldPointV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["monitorId", "xLogical", "yLogical"])) return null;
  return typeof value.monitorId === "string" && value.monitorId.trim().length > 0
    && finiteNumber(value.xLogical) && finiteNumber(value.yLogical)
    ? { monitorId: value.monitorId, xLogical: value.xLogical, yLogical: value.yLogical }
    : null;
}

function parseHomeAnchor(value: unknown): HomeAnchorV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, [
    "monitorId", "normalizedAnchorX", "normalizedAnchorY", "reference",
    "footingPreference", "lastKnownGoodAtMs",
  ])) return null;
  if (value.monitorId !== null
    && (typeof value.monitorId !== "string" || value.monitorId.trim().length === 0)
    || !finiteNumber(value.normalizedAnchorX) || value.normalizedAnchorX < 0 || value.normalizedAnchorX > 1
    || !finiteNumber(value.normalizedAnchorY) || value.normalizedAnchorY < 0 || value.normalizedAnchorY > 1
    || value.reference !== "spriteBottomCenter"
    || value.footingPreference !== "desktopWorkArea" && value.footingPreference !== "foregroundWindowTop"
    || !nonNegativeSafeInteger(value.lastKnownGoodAtMs)) return null;
  return value as unknown as HomeAnchorV3;
}

function parseFooting(value: unknown): FootingV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["id", "monitorId", "topYLogical", "minXLogical", "maxXLogical", "source"])
    || typeof value.id !== "string" || value.id.trim().length === 0
    || typeof value.monitorId !== "string" || value.monitorId.trim().length === 0
    || !finiteNumber(value.topYLogical) || !finiteNumber(value.minXLogical) || !finiteNumber(value.maxXLogical)
    || value.minXLogical > value.maxXLogical
    || value.source !== "desktopWorkArea" && value.source !== "foregroundWindowTop") return null;
  return value as unknown as FootingV3;
}

function parseInputMetrics(value: unknown): boolean {
  if (!isRecord(value) || !hasAllowedKeys(value, ["clickCount", "durationMs", "pathLengthLogical", "cancelled"])) return false;
  return (value.clickCount === undefined || integerInRange(value.clickCount, 2, 8))
    && (value.durationMs === undefined || positiveSafeInteger(value.durationMs))
    && (value.pathLengthLogical === undefined || finiteNumber(value.pathLengthLogical) && value.pathLengthLogical >= 0)
    && (value.cancelled === undefined || typeof value.cancelled === "boolean");
}

function parseBubbleRuntimeState(value: unknown): BubbleRuntimeStateV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["stage", "directive", "rendererEpoch", "deliveryRemainingMs", "visibleRemainingMs"])
    || !isEnum(value.stage, BUBBLE_STAGES)) return null;
  const directive = value.directive === null ? null : parseBubbleDirectiveV3(value.directive);
  if (value.directive !== null && !directive
    || value.rendererEpoch !== null && !positiveSafeInteger(value.rendererEpoch)
    || value.deliveryRemainingMs !== null && !nonNegativeSafeInteger(value.deliveryRemainingMs)
    || value.visibleRemainingMs !== null && !nonNegativeSafeInteger(value.visibleRemainingMs)) return null;
  const vacant = directive === null && value.rendererEpoch === null
    && value.deliveryRemainingMs === null && value.visibleRemainingMs === null;
  const delivering = directive !== null && value.rendererEpoch !== null
    && value.deliveryRemainingMs !== null && value.visibleRemainingMs === null;
  const presented = directive !== null && value.rendererEpoch !== null
    && value.deliveryRemainingMs === null && value.visibleRemainingMs !== null;
  if ((value.stage === "vacant" || value.stage === "closed") && !vacant
    || (value.stage === "pending" || value.stage === "prepared" || value.stage === "windowShown") && !delivering
    || value.stage === "presented" && !presented) return null;
  return value as unknown as BubbleRuntimeStateV3;
}

function parsePointerPresentation(value: unknown): PointerPresentationV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["sessionId", "sessionEpoch", "stage"])
    || !positiveSafeInteger(value.sessionId)
    || value.sessionEpoch !== null && !positiveSafeInteger(value.sessionEpoch)
    || value.stage !== "pending" && value.stage !== "accepted" && value.stage !== "dragging") return null;
  return value as unknown as PointerPresentationV3;
}

function parseMotionArc(value: unknown): MotionArcV3 | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["apex", "startOffsetMs", "endOffsetMs"])) return null;
  const apex = parseWorldPoint(value.apex);
  if (!apex || !nonNegativeSafeInteger(value.startOffsetMs) || !positiveSafeInteger(value.endOffsetMs)
    || value.startOffsetMs >= value.endOffsetMs) return null;
  return { apex, startOffsetMs: value.startOffsetMs, endOffsetMs: value.endOffsetMs };
}

function parsePhaseSchedule(value: unknown, durationMs: number): PhaseSliceV3[] | null {
  if (!Array.isArray(value) || value.length === 0) return null;
  let nextStart = 0;
  const result: PhaseSliceV3[] = [];
  for (const item of value) {
    if (!isRecord(item) || !hasOnlyKeys(item, ["phase", "startOffsetMs", "durationMs"])
      || !isEnum(item.phase, PRESENTATION_PHASES)
      || !nonNegativeSafeInteger(item.startOffsetMs)
      || !positiveSafeInteger(item.durationMs)
      || item.startOffsetMs !== nextStart) return null;
    result.push({ phase: item.phase, startOffsetMs: item.startOffsetMs, durationMs: item.durationMs });
    nextStart += item.durationMs;
  }
  return nextStart === durationMs ? result : null;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function hasOnlyKeys(value: Record<string, unknown>, keys: readonly string[]): boolean {
  const actual = Object.keys(value);
  return actual.length === keys.length && actual.every((key) => keys.includes(key));
}

function hasAllowedKeys(value: Record<string, unknown>, keys: readonly string[]): boolean {
  return Object.keys(value).every((key) => keys.includes(key));
}

function hasKeys(value: Record<string, unknown>, keys: readonly string[]): boolean {
  return keys.every((key) => Object.prototype.hasOwnProperty.call(value, key));
}

function validHeader(value: Record<string, unknown>): value is Record<string, unknown> & { protocolVersion: 3; sequence: number } {
  return value.protocolVersion === RUNTIME_PROTOCOL_VERSION && positiveSafeInteger(value.sequence);
}

function isEnum<T extends string>(value: unknown, values: readonly T[]): value is T {
  return typeof value === "string" && values.includes(value as T);
}

function positiveSafeInteger(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0;
}

function nonNegativeSafeInteger(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

function finiteNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

function positiveFiniteNumber(value: unknown): value is number {
  return finiteNumber(value) && value > 0;
}

function integerInRange(value: unknown, minimum: number, maximum: number): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= minimum && value <= maximum;
}

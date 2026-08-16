import { PROTOCOL_VERSION } from "./pet-model";

export const SETTINGS_SCHEMA_VERSION = 4 as const;

export const PET_SCALES = ["small", "medium", "large"] as const;
export const HIT_TEST_MODES = ["smart", "clickThrough"] as const;
export const POSITION_MODES = ["followFooting", "fixed"] as const;
export const RHYTHM_PRESETS = ["calm", "default", "lively"] as const;
export const SPEECH_FREQUENCIES = ["quiet", "default", "reduced"] as const;
export const SETTINGS_DISPLAY_MODES = ["aboveNormalWindows", "desktopOnly"] as const;
export const FOOTING_PREFERENCES = ["desktopWorkArea", "foregroundWindowTop"] as const;
export const ANCHOR_REFERENCES = ["spriteBottomCenter"] as const;
export const RECOVERY_KINDS = ["clean", "migrated", "recoveredCorrupt", "recoveredInvalid", "writeFailed"] as const;
export const SETTINGS_ERROR_CODES = [
  "invalidPatch",
  "writeFailed",
  "autostartFailed",
  "windowPolicyFailed",
  "resourceUnavailable",
  "loggingUnavailable",
] as const;

export type PetScaleSetting = (typeof PET_SCALES)[number];
export type HitTestMode = (typeof HIT_TEST_MODES)[number];
export type PositionMode = (typeof POSITION_MODES)[number];
export type RhythmPreset = (typeof RHYTHM_PRESETS)[number];
export type SpeechFrequency = (typeof SPEECH_FREQUENCIES)[number];
export type SettingsDisplayMode = (typeof SETTINGS_DISPLAY_MODES)[number];
export type FootingPreference = (typeof FOOTING_PREFERENCES)[number];
export type AnchorReference = (typeof ANCHOR_REFERENCES)[number];
export type RecoveryKind = (typeof RECOVERY_KINDS)[number];
export type SettingsErrorCode = (typeof SETTINGS_ERROR_CODES)[number];

export interface HomeAnchor {
  monitorId: string | null;
  normalizedAnchorX: number;
  normalizedAnchorY: number;
  reference: AnchorReference;
  footingPreference: FootingPreference;
  lastKnownGoodAtMs: number;
}

export interface HideRuleSetting {
  appId: string;
}

export interface ProductSettings {
  schemaVersion: 4;
  scale: PetScaleSetting;
  soundEnabled: boolean;
  autostartEnabled: boolean;
  hitTestMode: HitTestMode;
  positionMode: PositionMode;
  homeAnchor: HomeAnchor;
  rhythmPreset: RhythmPreset;
  speechFrequency: SpeechFrequency;
  displayMode: SettingsDisplayMode;
  hideRules: HideRuleSetting[];
  tutorialStep: number;
}

export interface RecoveryStatus {
  kind: RecoveryKind;
  message: string | null;
}

export interface DiagnosticStatus {
  loggingAvailable: boolean;
  degraded: boolean;
  message: string | null;
}

export interface SettingsSnapshot {
  protocolVersion: 2;
  sequence: number;
  settings: ProductSettings;
  recoveryStatus: RecoveryStatus;
  diagnosticStatus: DiagnosticStatus;
}

export interface SettingsError {
  protocolVersion: 2;
  requestId: string;
  code: SettingsErrorCode;
  recoverable: boolean;
  fallbackApplied: boolean;
}

export interface SettingsPatch {
  scale?: PetScaleSetting;
  soundEnabled?: boolean;
  autostartEnabled?: boolean;
  hitTestMode?: HitTestMode;
  positionMode?: PositionMode;
  rhythmPreset?: RhythmPreset;
  speechFrequency?: SpeechFrequency;
  displayMode?: SettingsDisplayMode;
  hideRules?: HideRuleSetting[];
  monitorId?: string | null;
  normalizedAnchorX?: number;
}

export interface SettingsRequest {
  protocolVersion: 2;
  requestId: string;
  patch: SettingsPatch;
}

export type SettingsIntent =
  | { kind: "setScale"; value: PetScaleSetting }
  | { kind: "setSoundEnabled"; value: boolean }
  | { kind: "setAutostartEnabled"; value: boolean }
  | { kind: "setHitTestMode"; value: HitTestMode }
  | { kind: "setPositionMode"; value: PositionMode }
  | { kind: "setRhythmPreset"; value: RhythmPreset }
  | { kind: "setSpeechFrequency"; value: SpeechFrequency }
  | { kind: "setDisplayMode"; value: SettingsDisplayMode }
  | { kind: "setHideRules"; value: readonly string[] };

export function parseSettingsSnapshot(value: unknown): SettingsSnapshot | null {
  if (!isRecord(value) || !hasOnlyKeys(value, [
    "protocolVersion",
    "sequence",
    "settings",
    "recoveryStatus",
    "diagnosticStatus",
  ])) return null;
  if (value.protocolVersion !== PROTOCOL_VERSION || !positiveSafeInteger(value.sequence)) return null;

  const settings = parseProductSettings(value.settings);
  const recoveryStatus = parseRecoveryStatus(value.recoveryStatus);
  const diagnosticStatus = parseDiagnosticStatus(value.diagnosticStatus);
  if (!settings || !recoveryStatus || !diagnosticStatus) return null;

  return {
    protocolVersion: PROTOCOL_VERSION,
    sequence: value.sequence,
    settings,
    recoveryStatus,
    diagnosticStatus,
  };
}

export function parseSettingsError(value: unknown): SettingsError | null {
  if (!isRecord(value) || !hasOnlyKeys(value, [
    "protocolVersion",
    "requestId",
    "code",
    "recoverable",
    "fallbackApplied",
  ])) return null;
  if (value.protocolVersion !== PROTOCOL_VERSION
    || !isSafeIdentifier(value.requestId, 64)
    || !isEnum(value.code, SETTINGS_ERROR_CODES)
    || typeof value.recoverable !== "boolean"
    || typeof value.fallbackApplied !== "boolean") return null;
  return {
    protocolVersion: PROTOCOL_VERSION,
    requestId: value.requestId,
    code: value.code,
    recoverable: value.recoverable,
    fallbackApplied: value.fallbackApplied,
  };
}

export function parseSettingsPatch(value: unknown): SettingsPatch | null {
  if (!isRecord(value) || !hasAllowedKeys(value, [
    "scale",
    "soundEnabled",
    "autostartEnabled",
    "hitTestMode",
    "positionMode",
    "rhythmPreset",
    "speechFrequency",
    "displayMode",
    "hideRules",
    "monitorId",
    "normalizedAnchorX",
  ])) return null;
  if (Object.keys(value).length === 0) return null;
  if (value.scale !== undefined && !isEnum(value.scale, PET_SCALES)) return null;
  if (value.soundEnabled !== undefined && typeof value.soundEnabled !== "boolean") return null;
  if (value.autostartEnabled !== undefined && typeof value.autostartEnabled !== "boolean") return null;
  if (value.hitTestMode !== undefined && !isEnum(value.hitTestMode, HIT_TEST_MODES)) return null;
  if (value.positionMode !== undefined && !isEnum(value.positionMode, POSITION_MODES)) return null;
  if (value.rhythmPreset !== undefined && !isEnum(value.rhythmPreset, RHYTHM_PRESETS)) return null;
  if (value.speechFrequency !== undefined && !isEnum(value.speechFrequency, SPEECH_FREQUENCIES)) return null;
  if (value.displayMode !== undefined && !isEnum(value.displayMode, SETTINGS_DISPLAY_MODES)) return null;
  if (value.monitorId !== undefined && value.monitorId !== null && !isSafeText(value.monitorId, 256)) return null;
  if (value.normalizedAnchorX !== undefined && (typeof value.normalizedAnchorX !== "number"
    || !Number.isFinite(value.normalizedAnchorX) || value.normalizedAnchorX < 0 || value.normalizedAnchorX > 1)) return null;
  let hideRules: HideRuleSetting[] | undefined;
  if (value.hideRules !== undefined) {
    const parsedHideRules = parseHideRules(value.hideRules);
    if (!parsedHideRules) return null;
    hideRules = parsedHideRules;
  }
  return {
    ...(value.scale === undefined ? {} : { scale: value.scale }),
    ...(value.soundEnabled === undefined ? {} : { soundEnabled: value.soundEnabled }),
    ...(value.autostartEnabled === undefined ? {} : { autostartEnabled: value.autostartEnabled }),
    ...(value.hitTestMode === undefined ? {} : { hitTestMode: value.hitTestMode }),
    ...(value.positionMode === undefined ? {} : { positionMode: value.positionMode }),
    ...(value.rhythmPreset === undefined ? {} : { rhythmPreset: value.rhythmPreset }),
    ...(value.speechFrequency === undefined ? {} : { speechFrequency: value.speechFrequency }),
    ...(value.displayMode === undefined ? {} : { displayMode: value.displayMode }),
    ...(hideRules === undefined ? {} : { hideRules }),
    ...(value.monitorId === undefined ? {} : { monitorId: value.monitorId }),
    ...(value.normalizedAnchorX === undefined ? {} : { normalizedAnchorX: value.normalizedAnchorX }),
  };
}

/** One intent translator is shared by the settings page and tray adapters. */
export function settingsPatchFromIntent(intent: SettingsIntent): SettingsPatch {
  switch (intent.kind) {
    case "setScale": return { scale: intent.value };
    case "setSoundEnabled": return { soundEnabled: intent.value };
    case "setAutostartEnabled": return { autostartEnabled: intent.value };
    case "setHitTestMode": return { hitTestMode: intent.value };
    case "setPositionMode": return { positionMode: intent.value };
    case "setRhythmPreset": return { rhythmPreset: intent.value };
    case "setSpeechFrequency": return { speechFrequency: intent.value };
    case "setDisplayMode": return { displayMode: intent.value };
    case "setHideRules": {
      const seen = new Set<string>();
      const hideRules = intent.value.flatMap((raw) => {
        const appId = raw.trim();
        if (!isSafeIdentifier(appId, 256) || seen.has(appId)) return [];
        seen.add(appId);
        return [{ appId }];
      });
      return { hideRules };
    }
  }
}

function parseProductSettings(value: unknown): ProductSettings | null {
  if (!isRecord(value) || !hasOnlyKeys(value, [
    "schemaVersion",
    "scale",
    "soundEnabled",
    "autostartEnabled",
    "hitTestMode",
    "positionMode",
    "homeAnchor",
    "rhythmPreset",
    "speechFrequency",
    "displayMode",
    "hideRules",
    "tutorialStep",
  ])) return null;
  if (value.schemaVersion !== SETTINGS_SCHEMA_VERSION
    || !isEnum(value.scale, PET_SCALES)
    || typeof value.soundEnabled !== "boolean"
    || typeof value.autostartEnabled !== "boolean"
    || !isEnum(value.hitTestMode, HIT_TEST_MODES)
    || !isEnum(value.positionMode, POSITION_MODES)
    || !isEnum(value.rhythmPreset, RHYTHM_PRESETS)
    || !isEnum(value.speechFrequency, SPEECH_FREQUENCIES)
    || !isEnum(value.displayMode, SETTINGS_DISPLAY_MODES)
    || !Number.isSafeInteger(value.tutorialStep)
    || (value.tutorialStep as number) < 0
    || (value.tutorialStep as number) > 3) return null;
  const homeAnchor = parseHomeAnchor(value.homeAnchor);
  const hideRules = parseHideRules(value.hideRules);
  if (!homeAnchor || !hideRules) return null;
  return {
    schemaVersion: SETTINGS_SCHEMA_VERSION,
    scale: value.scale,
    soundEnabled: value.soundEnabled,
    autostartEnabled: value.autostartEnabled,
    hitTestMode: value.hitTestMode,
    positionMode: value.positionMode,
    homeAnchor,
    rhythmPreset: value.rhythmPreset,
    speechFrequency: value.speechFrequency,
    displayMode: value.displayMode,
    hideRules,
    tutorialStep: value.tutorialStep as number,
  };
}

function parseHomeAnchor(value: unknown): HomeAnchor | null {
  if (!isRecord(value) || !hasOnlyKeys(value, [
    "monitorId",
    "normalizedAnchorX",
    "normalizedAnchorY",
    "reference",
    "footingPreference",
    "lastKnownGoodAtMs",
  ])) return null;
  if ((value.monitorId !== null && !isSafeText(value.monitorId, 256))
    || typeof value.normalizedAnchorX !== "number"
    || !Number.isFinite(value.normalizedAnchorX)
    || value.normalizedAnchorX < 0
    || value.normalizedAnchorX > 1
    || typeof value.normalizedAnchorY !== "number"
    || !Number.isFinite(value.normalizedAnchorY)
    || value.normalizedAnchorY < 0
    || value.normalizedAnchorY > 1
    || !isEnum(value.reference, ANCHOR_REFERENCES)
    || !isEnum(value.footingPreference, FOOTING_PREFERENCES)
    || !nonNegativeSafeInteger(value.lastKnownGoodAtMs)) return null;
  return {
    monitorId: value.monitorId,
    normalizedAnchorX: value.normalizedAnchorX,
    normalizedAnchorY: value.normalizedAnchorY,
    reference: value.reference,
    footingPreference: value.footingPreference,
    lastKnownGoodAtMs: value.lastKnownGoodAtMs,
  };
}

function parseHideRules(value: unknown): HideRuleSetting[] | null {
  if (!Array.isArray(value) || value.length > 32) return null;
  const seen = new Set<string>();
  const result: HideRuleSetting[] = [];
  for (const item of value) {
    if (!isRecord(item) || !hasOnlyKeys(item, ["appId"]) || !isSafeIdentifier(item.appId, 256)
      || seen.has(item.appId)) return null;
    seen.add(item.appId);
    result.push({ appId: item.appId });
  }
  return result;
}

function parseRecoveryStatus(value: unknown): RecoveryStatus | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["kind", "message"])
    || !isEnum(value.kind, RECOVERY_KINDS)) return null;
  const message = parsePublicMessage(value.message);
  return message === undefined ? null : { kind: value.kind, message };
}

function parseDiagnosticStatus(value: unknown): DiagnosticStatus | null {
  if (!isRecord(value) || !hasOnlyKeys(value, ["loggingAvailable", "degraded", "message"])
    || typeof value.loggingAvailable !== "boolean" || typeof value.degraded !== "boolean") return null;
  const message = parsePublicMessage(value.message);
  return message === undefined ? null : {
    loggingAvailable: value.loggingAvailable,
    degraded: value.degraded,
    message,
  };
}

function parsePublicMessage(value: unknown): string | null | undefined {
  if (value === null) return null;
  if (typeof value !== "string") return undefined;
  const message = value.trim();
  if (message.length < 1 || message.length > 160 || /[\\/]/u.test(message) || /[A-Za-z]:/u.test(message)) return undefined;
  return message;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function hasOnlyKeys(value: Record<string, unknown>, expected: readonly string[]): boolean {
  const keys = Object.keys(value);
  return keys.length === expected.length && keys.every((key) => expected.includes(key));
}

function hasAllowedKeys(value: Record<string, unknown>, allowed: readonly string[]): boolean {
  return Object.keys(value).every((key) => allowed.includes(key));
}

function isEnum<const T extends readonly string[]>(value: unknown, variants: T): value is T[number] {
  return typeof value === "string" && (variants as readonly string[]).includes(value);
}

function isSafeText(value: unknown, maxLength: number): value is string {
  return typeof value === "string" && value.trim() === value && value.length > 0 && value.length <= maxLength;
}

function isSafeIdentifier(value: unknown, maxLength: number): value is string {
  return isSafeText(value, maxLength) && !/[\\/\0\r\n]/u.test(value);
}

function positiveSafeInteger(value: unknown): value is number {
  return Number.isSafeInteger(value) && (value as number) > 0;
}

function nonNegativeSafeInteger(value: unknown): value is number {
  return Number.isSafeInteger(value) && (value as number) >= 0;
}

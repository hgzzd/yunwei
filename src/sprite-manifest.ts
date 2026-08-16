import {
  PET_STATES,
  type AnimationSpec,
  type InPlaceActionName,
  type InPlaceActionSpec,
  type PetState,
  type SpriteManifest,
} from "./pet-model";

export async function fetchSpriteManifest(url: string): Promise<SpriteManifest | null> {
  try {
    const response = await fetch(url, { cache: "no-cache" });
    if (!response.ok) return null;
    const baseUrl = new URL(".", new URL(url, window.location.href)).href;
    return parseSpriteManifest(await response.json(), baseUrl);
  } catch (error) {
    console.warn("[yunwei] 无法读取正式图集 manifest，将使用内置配置。", error);
    return null;
  }
}

export function parseSpriteManifest(payload: unknown, baseUrl: string): SpriteManifest | null {
  if (!isRecord(payload) || !isPositiveNumber(payload.frameWidth) || !isPositiveNumber(payload.frameHeight)) {
    return null;
  }
  if (!hasOnlyKeys(payload, ["imageUrl", "frameWidth", "frameHeight", "presentation", "animations", "inPlaceActions"])) return null;
  if (typeof payload.imageUrl !== "string" || !isRecord(payload.animations)) return null;

  const animations = {} as Record<PetState, AnimationSpec>;
  for (const state of PET_STATES) {
    const animation = parseAnimation(payload.animations[state], baseUrl, false);
    if (!animation) return null;
    animations[state] = animation;
  }

  const inPlaceActions: Partial<Record<InPlaceActionName, InPlaceActionSpec>> = {};
  if (payload.inPlaceActions !== undefined) {
    if (!isRecord(payload.inPlaceActions)) return null;
    for (const [action, value] of Object.entries(payload.inPlaceActions)) {
      if (!IN_PLACE_ACTIONS.includes(action as InPlaceActionName)) return null;
      const animation = parseAnimation(value, baseUrl, true);
      if (!animation || !isRecord(value)
        || !hasOnlyKeys(value, [...ANIMATION_KEYS, "anchor", "anchorPoint", "playback", "interruption", "durationBounds"])
        || value.anchor !== "bottomCenter"
        || (value.frameWidth ?? payload.frameWidth) !== payload.frameWidth
        || (value.frameHeight ?? payload.frameHeight) !== payload.frameHeight
        || !isAnchorPoint(value.anchorPoint, value.frameWidth ?? payload.frameWidth, value.frameHeight ?? payload.frameHeight)
        || !isDurationBounds(value.durationBounds)
        || !isPlaybackContract(action as InPlaceActionName, value.playback, value.interruption, animation.loop)) return null;
      const naturalDurationMs = animation.frames.length / animation.fps * 1_000;
      if (value.playback === "oneShot"
        && (naturalDurationMs < value.durationBounds.minMs || naturalDurationMs > value.durationBounds.maxMs)) return null;
      inPlaceActions[action as InPlaceActionName] = {
        ...animation,
        anchor: "bottomCenter",
        anchorPoint: value.anchorPoint,
        playback: value.playback,
        interruption: value.interruption as InPlaceActionSpec["interruption"],
        durationBounds: value.durationBounds,
      };
    }
  }

  return {
    imageUrl: resolveAssetUrl(payload.imageUrl, baseUrl),
    frameWidth: payload.frameWidth,
    frameHeight: payload.frameHeight,
    animations,
    ...(Object.keys(inPlaceActions).length > 0 ? { inPlaceActions } : {}),
  };
}

const IN_PLACE_ACTIONS: readonly InPlaceActionName[] = [
  "blink", "breath", "earFlick", "tailFlick", "headTilt", "earsBack",
  "relax", "held", "stretch", "sit", "shortSleep",
];

function parseAnimation(payload: unknown, baseUrl: string, action: boolean): AnimationSpec | null {
  if (!isRecord(payload) || !Array.isArray(payload.frames)) return null;
  const allowedKeys = action
    ? [...ANIMATION_KEYS, "anchor", "anchorPoint", "playback", "interruption", "durationBounds"]
    : ANIMATION_KEYS;
  if (!hasOnlyKeys(payload, allowedKeys)) return null;
  const frames = payload.frames.filter(
    (value): value is number => typeof value === "number" && Number.isInteger(value) && value >= 0,
  );
  if (frames.length !== payload.frames.length || frames.length === 0) return null;
  if (!isPositiveNumber(payload.fps) || typeof payload.loop !== "boolean") return null;
  if (payload.columns !== undefined && !isPositiveInteger(payload.columns)) return null;
  if (payload.frameWidth !== undefined && !isPositiveNumber(payload.frameWidth)) return null;
  if (payload.frameHeight !== undefined && !isPositiveNumber(payload.frameHeight)) return null;
  if (payload.imageUrl !== undefined && typeof payload.imageUrl !== "string") return null;

  return {
    frames,
    fps: payload.fps,
    loop: payload.loop,
    ...(typeof payload.imageUrl === "string"
      ? { imageUrl: resolveAssetUrl(payload.imageUrl, baseUrl) }
      : {}),
    ...(typeof payload.columns === "number" ? { columns: payload.columns } : {}),
    ...(typeof payload.frameWidth === "number" ? { frameWidth: payload.frameWidth } : {}),
    ...(typeof payload.frameHeight === "number" ? { frameHeight: payload.frameHeight } : {}),
  };
}

const ANIMATION_KEYS = ["frames", "fps", "loop", "imageUrl", "columns", "frameWidth", "frameHeight"] as const;

function isAnchorPoint(value: unknown, width: unknown, height: unknown): value is { x: number; y: number } {
  return isRecord(value)
    && hasOnlyKeys(value, ["x", "y"])
    && isPositiveNumber(width)
    && isPositiveNumber(height)
    && value.x === width / 2
    && value.y === height;
}

function isDurationBounds(value: unknown): value is { minMs: number; maxMs: number } {
  return isRecord(value)
    && hasOnlyKeys(value, ["minMs", "maxMs"])
    && isPositiveInteger(value.minMs)
    && isPositiveInteger(value.maxMs)
    && value.minMs <= value.maxMs
    && value.maxMs <= 60_000;
}

function isPlaybackContract(
  action: InPlaceActionName,
  playback: unknown,
  interruption: unknown,
  loop: boolean,
): playback is "oneShot" | "held" {
  if (action === "held") {
    return playback === "held" && interruption === "pointerSessionEnd" && loop;
  }
  return playback === "oneShot" && interruption === "higherPriority" && !loop;
}

function resolveAssetUrl(value: string, baseUrl: string): string {
  if (value.startsWith("assets/")) {
    return new URL(`/${value}`, baseUrl).href;
  }
  return new URL(value, baseUrl).href;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

function isPositiveNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value > 0;
}

function isPositiveInteger(value: unknown): value is number {
  return isPositiveNumber(value) && Number.isInteger(value);
}

function hasOnlyKeys(value: Record<string, unknown>, keys: readonly string[]): boolean {
  const allowed = new Set(keys);
  return Object.keys(value).every((key) => allowed.has(key));
}

import { PROTOCOL_VERSION } from "./pet-model";

export interface LocalHitRowSpan {
  y: number;
  startX: number;
  endX: number;
}

export interface LocalHitRegionObservation {
  protocolVersion: 2;
  sequence: number;
  width: number;
  height: number;
  rows: LocalHitRowSpan[];
}

interface AlphaSample {
  sequence: number;
  width: number;
  height: number;
  alpha: Uint8ClampedArray;
}

interface RgbaSample {
  sequence: number;
  width: number;
  height: number;
  rgba: Uint8ClampedArray;
}

const MAX_DIMENSION = 64;
const MAX_SPANS = 4_096;
const OPAQUE_THRESHOLD = 24;

/** Downsamples backing-store pixels into a bounded alpha fact grid. */
export function buildLocalHitRegionFromRgba(sample: RgbaSample): LocalHitRegionObservation | null {
  const { sequence, width, height, rgba } = sample;
  if (!Number.isSafeInteger(width) || width <= 0 || !Number.isSafeInteger(height) || height <= 0
    || rgba.length !== width * height * 4) return null;
  const scale = Math.max(1, Math.ceil(Math.max(width, height) / MAX_DIMENSION));
  const targetWidth = Math.ceil(width / scale);
  const targetHeight = Math.ceil(height / scale);
  const alpha = new Uint8ClampedArray(targetWidth * targetHeight);
  for (let sourceY = 0; sourceY < height; sourceY += 1) {
    for (let sourceX = 0; sourceX < width; sourceX += 1) {
      const targetX = Math.floor(sourceX / scale);
      const targetY = Math.floor(sourceY / scale);
      const target = targetY * targetWidth + targetX;
      alpha[target] = Math.max(alpha[target] ?? 0, rgba[(sourceY * width + sourceX) * 4 + 3] ?? 0);
    }
  }
  return buildLocalHitRegionObservation({ sequence, width: targetWidth, height: targetHeight, alpha });
}

/**
 * Compresses local canvas alpha into facts. It deliberately has no hit-test
 * mode or window command: Rust remains the sole policy authority.
 */
export function buildLocalHitRegionObservation(sample: AlphaSample): LocalHitRegionObservation | null {
  const { sequence, width, height, alpha } = sample;
  if (!Number.isSafeInteger(sequence) || sequence <= 0
    || !Number.isSafeInteger(width) || width <= 0 || width > MAX_DIMENSION
    || !Number.isSafeInteger(height) || height <= 0 || height > MAX_DIMENSION
    || alpha.length !== width * height) return null;

  const rows: LocalHitRowSpan[] = [];
  for (let y = 0; y < height; y += 1) {
    let x = 0;
    while (x < width) {
      while (x < width && alpha[y * width + x] < OPAQUE_THRESHOLD) x += 1;
      if (x >= width) break;
      const startX = x;
      while (x + 1 < width && alpha[y * width + x + 1] >= OPAQUE_THRESHOLD) x += 1;
      rows.push({ y, startX, endX: x });
      if (rows.length > MAX_SPANS) return null;
      x += 1;
    }
  }
  return { protocolVersion: PROTOCOL_VERSION, sequence, width, height, rows };
}

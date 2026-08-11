import { describe, expect, it } from "vitest";
import { buildLocalHitRegionFromRgba, buildLocalHitRegionObservation } from "./local-hit-region";

describe("M4 local smart-hit facts", () => {
  it("reports bounded normalized opaque row spans without deciding window policy", () => {
    const observation = buildLocalHitRegionObservation({
      sequence: 7,
      width: 4,
      height: 3,
      alpha: new Uint8ClampedArray([
        0, 0, 0, 0,
        0, 255, 255, 0,
        0, 0, 255, 0,
      ]),
    });

    expect(observation).toEqual({
      protocolVersion: 2,
      sequence: 7,
      width: 4,
      height: 3,
      rows: [
        { y: 1, startX: 1, endX: 2 },
        { y: 2, startX: 2, endX: 2 },
      ],
    });
    expect(observation).not.toHaveProperty("ignoreCursorEvents");
  });

  it("downsamples high-DPI backing pixels into bounded local facts", () => {
    const width = 520;
    const height = 520;
    const rgba = new Uint8ClampedArray(width * height * 4);
    rgba[(519 * width + 519) * 4 + 3] = 255;

    const observation = buildLocalHitRegionFromRgba({ sequence: 8, width, height, rgba });

    expect(observation).toMatchObject({ protocolVersion: 2, sequence: 8, width: 58, height: 58 });
    expect(observation?.rows).toContainEqual({ y: 57, startX: 57, endX: 57 });
  });

  it("rejects stale-sized, malformed, transparent, and oversized samples", () => {
    expect(buildLocalHitRegionObservation({ sequence: 0, width: 1, height: 1, alpha: new Uint8ClampedArray([255]) })).toBeNull();
    expect(buildLocalHitRegionObservation({ sequence: 1, width: 2, height: 2, alpha: new Uint8ClampedArray([255]) })).toBeNull();
    expect(buildLocalHitRegionObservation({ sequence: 1, width: 1, height: 1, alpha: new Uint8ClampedArray([0]) })).toEqual({
      protocolVersion: 2, sequence: 1, width: 1, height: 1, rows: [],
    });
    expect(buildLocalHitRegionObservation({ sequence: 1, width: 513, height: 1, alpha: new Uint8ClampedArray(513) })).toBeNull();
  });
});

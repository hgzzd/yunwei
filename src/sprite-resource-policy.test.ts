import { describe, expect, it } from "vitest";
import { classifySpriteResourceUrls, baseRendererCanStart } from "./sprite-renderer";
import type { SpriteManifest } from "./pet-model";

const manifest: SpriteManifest = {
  imageUrl: "idle.png",
  frameWidth: 256,
  frameHeight: 256,
  animations: {
    idle: { frames: [0], fps: 1, loop: true },
    walking: { frames: [0], fps: 12, loop: true, imageUrl: "walk.png" },
    running: { frames: [0], fps: 12, loop: true },
    sitting: { frames: [0], fps: 12, loop: false },
    sleeping: { frames: [0], fps: 12, loop: true },
    stretching: { frames: [0], fps: 12, loop: false },
    tumbling: { frames: [0], fps: 12, loop: false },
    dragged: { frames: [0], fps: 1, loop: true },
  },
  inPlaceActions: {
    blink: {
      frames: [0, 1, 2, 3], fps: 8, loop: false, imageUrl: "blink.png", anchor: "bottomCenter",
      anchorPoint: { x: 128, y: 256 }, playback: "oneShot", interruption: "higherPriority",
      durationBounds: { minMs: 400, maxMs: 800 },
    },
  },
};

describe("sprite resource policy", () => {
  it("keeps the base renderer when only an optional in-place action fails", () => {
    const resources = classifySpriteResourceUrls(manifest);
    expect(resources.required).toEqual(new Set(["idle.png", "walk.png"]));
    expect(resources.optional).toEqual(new Set(["blink.png"]));
    expect(baseRendererCanStart(resources, new Set(["idle.png", "walk.png"]))).toBe(true);
  });

  it("rejects a renderer when a required base animation is missing", () => {
    const resources = classifySpriteResourceUrls(manifest);
    expect(baseRendererCanStart(resources, new Set(["idle.png"]))).toBe(false);
  });
});

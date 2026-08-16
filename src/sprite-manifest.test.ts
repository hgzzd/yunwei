import { describe, expect, it } from "vitest";
import { PET_STATES } from "./pet-model";
import { parseSpriteManifest } from "./sprite-manifest";
import shippedManifest from "../public/assets/sprites/manifest.json";

function validManifest(): Record<string, unknown> {
  return {
    imageUrl: "fallback.png",
    frameWidth: 256,
    frameHeight: 256,
    animations: Object.fromEntries(PET_STATES.map((state) => [state, {
      frames: [0, 1],
      fps: 12,
      loop: state !== "stretching" && state !== "tumbling",
      imageUrl: `${state}.png`,
      columns: 2,
    }])),
  };
}

function validBlink(): Record<string, unknown> {
  return {
    frames: [0, 1, 2, 1],
    fps: 8,
    loop: false,
    imageUrl: "blink.png",
    columns: 4,
    frameWidth: 256,
    frameHeight: 256,
    anchor: "bottomCenter",
    anchorPoint: { x: 128, y: 256 },
    playback: "oneShot",
    interruption: "higherPriority",
    durationBounds: { minMs: 400, maxMs: 800 },
  };
}

describe("sprite manifest", () => {
  it("ships a still idle frame instead of a perpetual gesture loop", () => {
    expect(shippedManifest.animations.idle.frames).toEqual([0]);
    expect(shippedManifest.animations.idle.fps).toBe(1);
    expect(shippedManifest.presentation.idleLoop.frames).toEqual([0]);
  });

  it("accepts all canonical states and resolves relative asset URLs", () => {
    const manifest = parseSpriteManifest(validManifest(), "https://pet.local/assets/sprites/");
    expect(manifest?.imageUrl).toBe("https://pet.local/assets/sprites/fallback.png");
    expect(manifest?.animations.walking.imageUrl).toBe("https://pet.local/assets/sprites/walking.png");
    expect(manifest?.animations.tumbling.loop).toBe(false);
  });

  it("treats assets-prefixed URLs as application-root relative", () => {
    const payload = validManifest();
    (payload.animations as Record<string, Record<string, unknown>>).idle.imageUrl = "assets/sprites/idle.png";
    const manifest = parseSpriteManifest(payload, "https://pet.local/assets/sprites/");
    expect(manifest?.animations.idle.imageUrl).toBe("https://pet.local/assets/sprites/idle.png");
  });

  it("rejects missing states and invalid frame lists", () => {
    const missing = validManifest();
    delete (missing.animations as Record<string, unknown>).dragged;
    expect(parseSpriteManifest(missing, "https://pet.local/assets/sprites/")).toBeNull();

    const badFrames = validManifest();
    (badFrames.animations as Record<string, Record<string, unknown>>).idle.frames = [0, -1];
    expect(parseSpriteManifest(badFrames, "https://pet.local/assets/sprites/")).toBeNull();
  });

  it("accepts an explicit one-shot micro-action resource contract", () => {
    const payload = validManifest();
    payload.inPlaceActions = { blink: validBlink() };

    const manifest = parseSpriteManifest(payload, "https://pet.local/assets/sprites/");

    expect(manifest?.inPlaceActions?.blink).toMatchObject({
      anchor: "bottomCenter",
      anchorPoint: { x: 128, y: 256 },
      playback: "oneShot",
      interruption: "higherPriority",
      durationBounds: { minMs: 400, maxMs: 800 },
    });
  });

  it("rejects unknown keys at every parsed resource-contract level", () => {
    const root = validManifest();
    root.typo = true;
    expect(parseSpriteManifest(root, "https://pet.local/assets/sprites/")).toBeNull();

    const baseAnimation = validManifest();
    (baseAnimation.animations as Record<string, Record<string, unknown>>).idle.typo = true;
    expect(parseSpriteManifest(baseAnimation, "https://pet.local/assets/sprites/")).toBeNull();

    const action = validManifest();
    action.inPlaceActions = { blink: { ...validBlink(), typo: true } };
    expect(parseSpriteManifest(action, "https://pet.local/assets/sprites/")).toBeNull();

    const nested = validManifest();
    const blink = validBlink();
    blink.durationBounds = { minMs: 400, maxMs: 800, typo: true };
    nested.inPlaceActions = { blink };
    expect(parseSpriteManifest(nested, "https://pet.local/assets/sprites/")).toBeNull();
  });

  it("reserves held playback for the drag-held resource and its session end", () => {
    const payload = validManifest();
    payload.inPlaceActions = {
      held: {
        ...validBlink(),
        loop: true,
        playback: "held",
        interruption: "pointerSessionEnd",
      },
    };
    expect(parseSpriteManifest(payload, "https://pet.local/assets/sprites/")?.inPlaceActions?.held?.playback).toBe("held");

    const illegalHeld = validManifest();
    illegalHeld.inPlaceActions = {
      blink: { ...validBlink(), loop: true, playback: "held", interruption: "pointerSessionEnd" },
    };
    expect(parseSpriteManifest(illegalHeld, "https://pet.local/assets/sprites/")).toBeNull();

    const illegalLoop = validManifest();
    illegalLoop.inPlaceActions = { blink: { ...validBlink(), loop: true } };
    expect(parseSpriteManifest(illegalLoop, "https://pet.local/assets/sprites/")).toBeNull();
  });

  it("rejects non-bottom-center coordinates and one-shot durations outside declared bounds", () => {
    const badAnchor = validManifest();
    badAnchor.inPlaceActions = { blink: { ...validBlink(), anchorPoint: { x: 127, y: 256 } } };
    expect(parseSpriteManifest(badAnchor, "https://pet.local/assets/sprites/")).toBeNull();

    const differentCell = validManifest();
    differentCell.inPlaceActions = {
      blink: { ...validBlink(), frameWidth: 128, anchorPoint: { x: 64, y: 256 } },
    };
    expect(parseSpriteManifest(differentCell, "https://pet.local/assets/sprites/")).toBeNull();

    const badDuration = validManifest();
    badDuration.inPlaceActions = {
      blink: { ...validBlink(), durationBounds: { minMs: 501, maxMs: 800 } },
    };
    expect(parseSpriteManifest(badDuration, "https://pet.local/assets/sprites/")).toBeNull();
  });
});

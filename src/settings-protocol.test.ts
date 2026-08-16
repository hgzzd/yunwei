import { describe, expect, it } from "vitest";
import fixture from "../tests/fixtures/protocol/m4-productization.json";
import {
  parseSettingsError,
  parseSettingsPatch,
  parseSettingsSnapshot,
  settingsPatchFromIntent,
  type SettingsIntent,
} from "./settings-protocol";

describe("M4 settings protocol", () => {
  it("strictly parses complete versioned authoritative snapshots", () => {
    const parsed = parseSettingsSnapshot(fixture.authoritativeSnapshots[0]?.snapshot);

    expect(parsed).toEqual(fixture.authoritativeSnapshots[0]?.snapshot);
    expect(parsed?.settings.homeAnchor.normalizedAnchorX).toBe(0.86);
    expect(parsed?.settings.homeAnchor.normalizedAnchorY).toBe(1);
    expect(parsed?.settings.homeAnchor.reference).toBe("spriteBottomCenter");
  });

  it("rejects unknown versions, unknown enums, unsafe status messages, and extra fields", () => {
    for (const fixtureCase of fixture.invalidSnapshots) {
      expect(parseSettingsSnapshot(fixtureCase.snapshot), fixtureCase.name).toBeNull();
    }
    const valid = fixture.authoritativeSnapshots[0]?.snapshot;
    expect(parseSettingsSnapshot({ ...valid, localPath: "/home/person/settings.json" })).toBeNull();
    expect(parseSettingsSnapshot({
      ...valid,
      settings: { ...valid?.settings, normalizedX: Number.NaN },
    })).toBeNull();
  });

  it("rejects illegal ranges and incomplete snapshots", () => {
    const valid = fixture.authoritativeSnapshots[0]?.snapshot;
    expect(parseSettingsSnapshot({
      ...valid,
      settings: {
        ...valid?.settings,
        homeAnchor: { ...valid?.settings.homeAnchor, normalizedAnchorX: 1.01 },
      },
    })).toBeNull();
    expect(parseSettingsSnapshot({
      ...valid,
      settings: {
        ...valid?.settings,
        homeAnchor: { ...valid?.settings.homeAnchor, normalizedAnchorY: -0.01 },
      },
    })).toBeNull();
    expect(parseSettingsSnapshot({
      ...valid,
      settings: {
        ...valid?.settings,
        homeAnchor: { ...valid?.settings.homeAnchor, reference: "windowTopLeft" },
      },
    })).toBeNull();
    expect(parseSettingsSnapshot({
      ...valid,
      settings: {
        ...valid?.settings,
        homeAnchor: { ...valid?.settings.homeAnchor, futureField: true },
      },
    })).toBeNull();
    expect(parseSettingsSnapshot({
      ...valid,
      settings: { ...valid?.settings, tutorialStep: 4 },
    })).toBeNull();
    const { diagnosticStatus: _missing, ...incomplete } = valid ?? {};
    expect(parseSettingsSnapshot(incomplete)).toBeNull();
  });

  it("parses only allowlisted path-free settings errors", () => {
    for (const fixtureCase of fixture.failures) {
      expect(parseSettingsError(fixtureCase.error), fixtureCase.name).toEqual(fixtureCase.error);
    }
    expect(parseSettingsError({
      ...fixture.failures[0]?.error,
      code: "C:\\Users\\name\\settings.json",
    })).toBeNull();
    expect(parseSettingsError({
      ...fixture.failures[0]?.error,
      detail: "/home/person/settings.json",
    })).toBeNull();
  });

  it("maps settings-page and tray intents through one patch vocabulary", () => {
    for (const fixtureCase of fixture.patchCases) {
      const intent = fixtureCase.intent as SettingsIntent;
      expect(settingsPatchFromIntent(intent), fixtureCase.name).toEqual(fixtureCase.patch);
    }
    expect(settingsPatchFromIntent({ kind: "setHideRules", value: ["teams.exe", " teams.exe ", "zoom.exe"] }))
      .toEqual({ hideRules: [{ appId: "teams.exe" }, { appId: "zoom.exe" }] });
  });

  it("does not let the frontend patch Rust-owned vertical placement", () => {
    expect(parseSettingsPatch({ normalizedY: 0.5 })).toBeNull();
  });
});

import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

describe("M3 authority boundary", () => {
  it("keeps copy selection and ambient scheduling out of the frontend runtime", () => {
    const sourceDirectory = new URL("./", import.meta.url);
    const productionSource = readdirSync(sourceDirectory)
      .filter((name) => name.endsWith(".ts") && !name.endsWith(".test.ts"))
      .map((name) => readFileSync(new URL(name, sourceDirectory), "utf8"))
      .join("\n");
    const runtime = readFileSync(new URL("./runtime.ts", import.meta.url), "utf8");
    expect(runtime).toContain("InputObservationSampler");
    expect(runtime).toContain('safeListen<RuntimeSnapshotV3>("runtime://snapshot-v3"');
    expect(runtime).toContain('safeListen<unknown>("bubble://commit-v3"');
    expect(runtime).not.toContain("pet://bubble-directive");
    expect(productionSource).not.toMatch(/Math\.random|setInterval/);
    expect(productionSource).not.toContain("轻点，我又不是刷新按钮。");
    expect(productionSource).not.toContain("你忙你的，我负责把空气坐热。");
    expect(runtime).not.toMatch(/GestureTracker|reportSingleClick|TutorialBubblePresenter/);
  });

  it("keeps exactly two small transparent non-fullscreen windows", () => {
    const config = JSON.parse(readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"));
    expect(config.app.windows).toHaveLength(2);
    expect(config.app.windows.map((window) => window.label)).toEqual(["pet", "bubble"]);
    for (const window of config.app.windows) {
      expect(window.transparent).toBe(true);
      expect(window.fullscreen).not.toBe(true);
      expect(window.width).toBeLessThanOrEqual(300);
      expect(window.height).toBeLessThanOrEqual(300);
    }
    expect(config.app.windows[1]).toMatchObject({ label: "bubble", focus: false, focusable: false });
  });

  it("allows one dynamic ordinary settings window without declaring an overlay", () => {
    const config = JSON.parse(readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"));
    const capability = JSON.parse(readFileSync(new URL("../src-tauri/capabilities/default.json", import.meta.url), "utf8"));
    expect(config.app.windows.map((window) => window.label)).toEqual(["pet", "bubble"]);
    expect(capability.windows).toEqual(["pet", "bubble", "settings"]);
  });

  it("leaves click-through gesture suppression to the Rust native window policy", () => {
    const runtime = readFileSync(new URL("./runtime.ts", import.meta.url), "utf8");
    expect(runtime).not.toMatch(/hitTestMode|clickThrough|setIgnoreCursorEvents/);
    expect(runtime).toContain("local_hit_region_observed");
  });
});

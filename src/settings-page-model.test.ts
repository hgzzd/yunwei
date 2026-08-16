import { describe, expect, it } from "vitest";
import fixture from "../tests/fixtures/protocol/m4-productization.json";
import { SettingsController } from "./settings-controller";
import { settingsPageView } from "./settings-page-model";

describe("settingsPageView", () => {
  it("unlocks the settings form from a complete Rust v4 snapshot with a saved home anchor", () => {
    const snapshot = fixture.authoritativeSnapshots[0]?.snapshot;
    if (!snapshot) throw new Error("fixture missing");
    const controller = new SettingsController();

    controller.acceptSnapshot(snapshot);

    expect(settingsPageView(controller.current(), controller.status())).toMatchObject({
      ready: true,
      patchPending: false,
      settings: { homeAnchor: { normalizedAnchorY: 1, reference: "spriteBottomCenter" } },
    });
  });

  it("exposes recovery and degraded diagnostic state from the Rust snapshot", () => {
    const controller = new SettingsController();
    controller.acceptSnapshot(fixture.authoritativeSnapshots[1]?.snapshot);

    expect(settingsPageView(controller.current(), controller.status())).toMatchObject({
      ready: true,
      recoveryMessage: "显示器不可用，已恢复安全位置",
      diagnosticMessage: "本地日志暂不可用",
      diagnosticDegraded: true,
      patchPending: false,
    });
  });

  it("maps allowlisted error codes to fixed public copy instead of rendering payloads", () => {
    const controller = new SettingsController();
    controller.acceptSnapshot(fixture.authoritativeSnapshots[0]?.snapshot);
    controller.requestPatch("settings-13", { autostartEnabled: true });
    controller.acceptError(fixture.failures[1]?.error);

    expect(settingsPageView(controller.current(), controller.status()).errorMessage)
      .toBe("开机启动设置未能应用，已保留原设置。");
  });

  it("has a non-optimistic loading view before the first complete snapshot", () => {
    expect(settingsPageView(null, { pending: false, errorCode: null })).toEqual({
      ready: false,
      settings: null,
      patchPending: false,
      errorMessage: null,
      recoveryMessage: null,
      diagnosticMessage: null,
      diagnosticDegraded: false,
    });
  });

  it("shows an allowlisted recovery label when Rust omits optional detail text", () => {
    const controller = new SettingsController();
    const source = fixture.authoritativeSnapshots[0]?.snapshot;
    if (!source) throw new Error("fixture missing");
    const snapshot = {
      ...source,
      recoveryStatus: { ...source.recoveryStatus, message: null },
    };
    controller.acceptSnapshot(snapshot);

    expect(settingsPageView(controller.current(), controller.status()).recoveryMessage)
      .toBe("旧版设置已迁移并规范化。");
  });

  it("explains a non-logging startup degradation without falsely calling the log unavailable", () => {
    const source = fixture.authoritativeSnapshots[0]?.snapshot;
    if (!source) throw new Error("fixture missing");
    const controller = new SettingsController();
    controller.acceptSnapshot({
      ...source,
      diagnosticStatus: { degraded: true, loggingAvailable: true, message: null },
    });

    expect(settingsPageView(controller.current(), controller.status())).toMatchObject({
      diagnosticDegraded: true,
      diagnosticMessage: "部分系统能力以降级模式启动，详情已记录到本地诊断日志。",
    });
  });

  it("labels an unavailable log sink without exposing a local path", () => {
    const source = fixture.authoritativeSnapshots[0]?.snapshot;
    if (!source) throw new Error("fixture missing");
    const controller = new SettingsController();
    controller.acceptSnapshot({
      ...source,
      diagnosticStatus: { degraded: true, loggingAvailable: false, message: null },
    });

    expect(settingsPageView(controller.current(), controller.status()).diagnosticMessage)
      .toBe("本地诊断日志暂不可用，不影响继续使用。");
  });
});

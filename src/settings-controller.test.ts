import { describe, expect, it } from "vitest";
import fixture from "../tests/fixtures/protocol/m4-productization.json";
import { SettingsController } from "./settings-controller";

describe("SettingsController", () => {
  it("renders only complete Rust snapshots and ignores stale sequences", () => {
    const controller = new SettingsController();
    const first = fixture.authoritativeSnapshots[0]?.snapshot;
    const newer = fixture.authoritativeSnapshots[1]?.snapshot;

    expect(controller.acceptSnapshot(first)?.settings.scale).toBe("medium");
    expect(controller.acceptSnapshot({ ...first, sequence: 6 })).toBeNull();
    expect(controller.acceptSnapshot(newer)?.settings.scale).toBe("large");
    expect(controller.acceptSnapshot({ ...newer, sequence: 7 })).toBeNull();
    expect(controller.current()?.settings.scale).toBe("large");
  });

  it("does not optimistically change settings and restores the authority view on patch failure", () => {
    const controller = new SettingsController();
    controller.acceptSnapshot(fixture.authoritativeSnapshots[0]?.snapshot);

    const request = controller.requestPatch("request-1", { scale: "large" });

    expect(request).toEqual({ protocolVersion: 2, requestId: "request-1", patch: { scale: "large" } });
    expect(controller.current()?.settings.scale).toBe("medium");
    expect(controller.pendingRequestId()).toBe("request-1");

    expect(controller.acceptError({
      protocolVersion: 2,
      requestId: "request-1",
      code: "writeFailed",
      recoverable: true,
      fallbackApplied: true,
    })?.settings.scale).toBe("medium");
    expect(controller.pendingRequestId()).toBeNull();
    expect(controller.status().errorCode).toBe("writeFailed");
  });

  it("clears a pending request only through its correlated invoke response", () => {
    const controller = new SettingsController();
    controller.acceptSnapshot(fixture.authoritativeSnapshots[0]?.snapshot);
    controller.requestPatch("request-2", { rhythmPreset: "lively" });

    expect(controller.acceptSnapshot(fixture.authoritativeSnapshots[1]?.snapshot)?.sequence).toBe(8);
    expect(controller.pendingRequestId()).toBe("request-2");
    expect(controller.acceptPatchSnapshot({
      ...fixture.authoritativeSnapshots[1]?.snapshot,
      sequence: 9,
    }, "request-2")?.sequence).toBe(9);
    expect(controller.pendingRequestId()).toBeNull();
    expect(controller.status().errorCode).toBeNull();
  });

  it("rejects request identifiers that Rust would reject", () => {
    const controller = new SettingsController();
    expect(controller.requestPatch("请求:1", { scale: "large" })).toBeNull();
    expect(controller.requestPatch("request_1", { scale: "large" })?.requestId).toBe("request_1");
  });

  it("ignores invalid snapshots and errors without exposing their payload", () => {
    const controller = new SettingsController();
    controller.acceptSnapshot(fixture.authoritativeSnapshots[0]?.snapshot);

    expect(controller.acceptSnapshot(fixture.invalidSnapshots[2]?.snapshot)).toBeNull();
    expect(controller.acceptError({
      protocolVersion: 2,
      requestId: "request-3",
      code: "/home/person/settings.json",
      recoverable: true,
      fallbackApplied: false,
    })).toBeNull();
    expect(controller.status().errorCode).toBeNull();
  });
});

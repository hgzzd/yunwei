import { describe, expect, it } from "vitest";
import script from "../scripts/windows-smoke.ps1?raw";

describe("native Windows runtime observation contract", () => {
  it("identifies pet and bubble by their exact independent window titles", () => {
    expect(script).toContain('PetWindowTitle = "云尾兽"');
    expect(script).toContain('BubbleWindowTitle = "云尾兽提示"');
    expect(script).toContain("GetWindowText");
    expect(script).toContain("Assert-WindowContract");
  });

  it("captures DPI-aware geometry and bounded process-tree resource samples", () => {
    expect(script).toContain("GetWindowRect");
    expect(script).toContain("GetDpiForWindow");
    expect(script).toContain("SetThreadDpiAwarenessContext");
    expect(script).toContain("ObservationSeconds");
    expect(script).toContain("SampleIntervalSeconds");
    expect(script).toContain("WorkingSet64");
    expect(script).toContain("TotalProcessorTime");
  });

  it("writes machine-readable evidence and checks typed runtime milestones", () => {
    expect(script).toContain("evidence.json");
    expect(script).toContain("ConvertTo-Json");
    expect(script).toContain('"motionCompleted"');
    expect(script).toContain('"inPlaceStarted"');
    expect(script).toContain('"bubblePresented"');
    expect(script).toContain('"ambient"');
  });
});

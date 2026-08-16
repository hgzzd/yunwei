import { describe, expect, it } from "vitest";
import { resolveRendererLayoutSize } from "./renderer-ready-size";

describe("renderer readiness layout", () => {
  it("uses a stable square canvas while a native hidden WebView reports zero layout", () => {
    expect(resolveRendererLayoutSize({ width: 0, height: 0 }, { width: 0, height: 0 })).toEqual({
      width: 180,
      height: 180,
    });
  });

  it("prefers real stage geometry and falls back to viewport geometry per axis", () => {
    expect(resolveRendererLayoutSize({ width: 120, height: 0 }, { width: 300, height: 160 })).toEqual({
      width: 120,
      height: 160,
    });
  });
});

import { describe, expect, it, vi } from "vitest";
import { settleWithin } from "./settle-within";

describe("settleWithin", () => {
  it("returns a fallback signal when optional presentation work never settles", async () => {
    vi.useFakeTimers();
    const never = new Promise<string>(() => undefined);
    const result = settleWithin(never, 100);
    await vi.advanceTimersByTimeAsync(100);

    await expect(result).resolves.toBeUndefined();
    vi.useRealTimers();
  });

  it("keeps a completed value and cancels its deadline", async () => {
    vi.useFakeTimers();
    const result = settleWithin(Promise.resolve("loaded"), 100);
    await expect(result).resolves.toBe("loaded");
    vi.useRealTimers();
  });
});

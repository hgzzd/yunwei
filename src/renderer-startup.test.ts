import { describe, expect, it, vi } from "vitest";
import { startRendererConnection } from "./renderer-startup";

describe("renderer startup", () => {
  it("does not let optional sprite hydration block the authoritative first-frame handshake", async () => {
    const neverHydrates = new Promise<void>(() => undefined);
    const connect = vi.fn(async () => undefined);

    await expect(startRendererConnection(neverHydrates, connect)).resolves.toBeUndefined();

    expect(connect).toHaveBeenCalledOnce();
  });
});

/**
 * Bounds optional presentation work. A timeout is deliberately represented as
 * `undefined` so callers retain a safe, already-running fallback instead of
 * treating an asset failure as a product-state decision.
 */
export async function settleWithin<T>(
  work: Promise<T>,
  timeoutMs: number,
  schedule: (callback: () => void, delayMs: number) => ReturnType<typeof setTimeout> = setTimeout,
  cancel: (handle: ReturnType<typeof setTimeout>) => void = clearTimeout,
): Promise<T | undefined> {
  return new Promise<T | undefined>((resolve) => {
    let settled = false;
    const finish = (value: T | undefined): void => {
      if (settled) return;
      settled = true;
      cancel(timer);
      resolve(value);
    };
    const timer = schedule(() => finish(undefined), Math.max(0, timeoutMs));
    void work.then((value) => finish(value), () => finish(undefined));
  });
}

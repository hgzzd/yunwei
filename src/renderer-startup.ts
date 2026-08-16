/**
 * Starts the authoritative renderer connection without awaiting optional
 * presentation resources. Hidden WebView2 instances may suspend timers and
 * image events, so optional hydration must never become a native-show gate.
 */
export async function startRendererConnection(
  optionalHydration: Promise<unknown>,
  connectAuthority: () => Promise<void>,
): Promise<void> {
  void optionalHydration.catch(() => undefined);
  await connectAuthority();
}

export interface RendererLayoutSize {
  width: number;
  height: number;
}

const HIDDEN_WEBVIEW_FALLBACK_PX = 180;
const MIN_RENDERER_EDGE_PX = 32;

function usable(value: number): number | null {
  return Number.isFinite(value) && value >= MIN_RENDERER_EDGE_PX ? value : null;
}

/**
 * Hidden WebView2 windows can report a zero or tiny layout until their first
 * native show. Keep an offscreen, already-painted square canvas to break that
 * handshake cycle; real stage geometry wins immediately after the show.
 */
export function resolveRendererLayoutSize(
  stage: RendererLayoutSize,
  viewport: RendererLayoutSize,
): RendererLayoutSize {
  return {
    width: usable(stage.width) ?? usable(viewport.width) ?? HIDDEN_WEBVIEW_FALLBACK_PX,
    height: usable(stage.height) ?? usable(viewport.height) ?? HIDDEN_WEBVIEW_FALLBACK_PX,
  };
}

import placeholderUrl from "./assets/yunwei-placeholder.svg";
import { BubblePresenter } from "./bubble-presenter";
import { InputObservationSampler, type RawInputFact, type RawPointerFact } from "./input-observation-sampler";
import { InputObservationDispatchQueue } from "./input-observation-dispatch-queue";
import type { InPlaceActionEffect } from "./in-place-action-player";
import { buildLocalHitRegionFromRgba } from "./local-hit-region";
import {
  PROTOCOL_VERSION,
  type PresentationPhase,
  type RenderState,
  type SpriteManifest,
} from "./pet-model";
import { SpriteRenderer } from "./sprite-renderer";
import { PresentationPlayerV3 } from "./presentation-player-v3";
import { PointerSessionController, type PointerSessionPoint } from "./pointer-session-controller";
import { resolveRendererLayoutSize } from "./renderer-ready-size";
import { startRendererConnection } from "./renderer-startup";
import { parsePointerSessionEndedV3, type BubblePresentationAcceptedV3, type BubbleRendererReadyV3, type RuntimeSnapshotV3 } from "./runtime-protocol";
import { fetchSpriteManifest } from "./sprite-manifest";
import { settleWithin } from "./settle-within";
import { acknowledgeBubbleRendererReady, acknowledgeRendererReady, closePointerSession, currentWindowKind, getPresentationBootstrap, isTauriRuntime, observeAnimation, observeInPlaceAction, observeInput, observePointerSession, openPointerSession, reportBubbleElapsed, reportBubblePrepared, reportBubblePresented, requiredListen, safeInvoke, safeListen } from "./tauri-bridge";

const DEFAULT_MANIFEST: SpriteManifest = {
  imageUrl: placeholderUrl,
  frameWidth: 256,
  frameHeight: 256,
  animations: {
    idle: {
      frames: [0], fps: 1, loop: true,
      imageUrl: "/assets/sprites/idle.png", columns: 4,
    },
    walking: {
      frames: [0, 1, 2, 3], fps: 12, loop: true,
      imageUrl: "/assets/sprites/walk.png", columns: 4,
    },
    running: {
      frames: [0, 1, 2, 3], fps: 12, loop: true,
      imageUrl: "/assets/sprites/run.png", columns: 4,
    },
    sitting: {
      frames: [0, 1, 2, 3], fps: 12, loop: true,
      imageUrl: "/assets/sprites/sit.png", columns: 4,
    },
    sleeping: { frames: [0], fps: 1, loop: true },
    stretching: { frames: [0], fps: 1, loop: false },
    tumbling: { frames: [0], fps: 1, loop: false },
    dragged: { frames: [0], fps: 1, loop: true },
  },
};

export async function startApplication(): Promise<void> {
  const app = document.querySelector<HTMLElement>("#app");
  if (!app) return;

  installGlobalErrorFallback();
  const kind = currentWindowKind();
  document.body.classList.add(`${kind}-window`);
  document.documentElement.dataset.window = kind;

  if (kind === "bubble") {
    await startBubbleWindow(app);
  } else {
    await startPetWindow(app);
  }
}

async function startPetWindow(app: HTMLElement): Promise<void> {
  app.innerHTML = `
    <div class="pet-stage" tabindex="0" role="img" aria-label="云尾兽，正在发呆">
      <canvas class="pet-canvas" aria-hidden="true"></canvas>
    </div>
  `;
  const stage = app.querySelector<HTMLElement>(".pet-stage");
  const canvas = app.querySelector<HTMLCanvasElement>(".pet-canvas");
  if (!stage || !canvas) return;

  // The fallback renderer is intentionally available before any network-like
  // WebView asset request. A stalled manifest or image must never leave a
  // visible native window with an unpainted canvas.
  let renderer = new SpriteRenderer(canvas, DEFAULT_MANIFEST);
  const presentation = new PresentationPlayerV3((action) => {
    const durationMs = renderer.inPlaceActionDuration(action);
    return durationMs === null ? null : { durationMs };
  });
  let actionObservationSequence = 0;
  let renderedPlanPhase = "";
  let observedPlan: { id: number; phase: PresentationPhase } | null = null;
  let lastHitRegionVisualKey = "";
  let hitRegionSequence = 0;
  let presentationSequence = 0;
  let animationHandle = 0;
  let visible = false;
  // Keep a real layout while the native window is hidden. HTML `hidden` would
  // collapse the canvas to 1×1 and make a false first frame possible.
  stage.hidden = false;
  const resize = (): void => {
    const bounds = stage.getBoundingClientRect();
    const size = resolveRendererLayoutSize(bounds, {
      width: window.innerWidth,
      height: window.innerHeight,
    });
    renderer.resize(size.width, size.height);
  };
  const drawAndReport = (now: number): void => {
    renderer.draw(now);
    if (!visible) return;
    const visualKey = renderer.visualFrameKey(now);
    if (visualKey === lastHitRegionVisualKey) return;
    lastHitRegionVisualKey = visualKey;
    reportLocalHitRegion(canvas, ++hitRegionSequence);
  };
  resize();
  const resizeObserver = new ResizeObserver(() => {
    resize();
    drawAndReport(performance.now());
  });
  resizeObserver.observe(stage);
  drawAndReport(performance.now());

  let animate!: FrameRequestCallback;
  const requestFrame = (): void => {
    if (!animationHandle) animationHandle = window.requestAnimationFrame(animate);
  };
  animate = (now: number): void => {
    animationHandle = 0;
    const sample = presentation.sample(now);
    const motion = sample?.motion ?? null;
    if (motion && motion.phase !== renderedPlanPhase) {
      if (observedPlan && (observedPlan.id !== motion.planId || observedPlan.phase !== motion.phase)) {
        void observeAnimation({
          protocolVersion: PROTOCOL_VERSION, planId: observedPlan.id, phase: observedPlan.phase,
        });
      }
      observedPlan = { id: motion.planId, phase: motion.phase };
      renderedPlanPhase = motion.phase;
      renderer.setState({ state: spriteStateForPhase(motion.phase), facing: motion.facing });
      stage.setAttribute("aria-label", `云尾兽，正在${motion.phase}`);
    }
    applyInPlaceActionEffects(presentation.advance(now));
    // Draw offscreen as well: Rust may deliberately keep the native window
    // hidden until it receives the first-frame fact.
    drawAndReport(now);
    if (visible && presentation.needsAnimation(now)) {
      requestFrame();
    }
  };

  const applyInPlaceActionEffects = (effects: readonly InPlaceActionEffect[]): void => {
    for (const effect of effects) {
      if (effect.kind === "start") {
        renderer.startInPlaceAction(effect.directive.action, performance.now() - effect.elapsedMs);
        requestFrame();
      } else if (effect.kind === "clear") {
        renderer.clearInPlaceAction();
      } else {
        void observeInPlaceAction({
          protocolVersion: 3,
          sequence: ++actionObservationSequence,
          directiveId: effect.directiveId,
          result: effect.result,
        });
      }
    }
  };
  requestFrame();

  const spriteHydration = hydrateSpriteRenderer(canvas, (next) => {
    renderer = next;
    renderedPlanPhase = "";
    lastHitRegionVisualKey = "";
    drawAndReport(performance.now());
    requestFrame();
  });

  // Drag recognition belongs to PointerSessionController; the legacy sampler
  // remains responsible only for click, hover and petting facts.
  const sampler = new InputObservationSampler();
  const inputQueue = new InputObservationDispatchQueue(observeInput);
  let inputDeadlineTimer = 0;

  const dispatchObservations = (observations: readonly import("./pet-model").InputObservation[]): void => {
    for (const observation of observations) {
      void inputQueue.report(observation);
    }
  };

  const scheduleInputDeadline = (): void => {
    if (inputDeadlineTimer) window.clearTimeout(inputDeadlineTimer);
    inputDeadlineTimer = 0;
    const deadline = sampler.nextDeadlineMs();
    if (deadline === null) return;
    inputDeadlineTimer = window.setTimeout(() => {
      inputDeadlineTimer = 0;
      dispatchObservations(sampler.observe({ kind: "tick", occurredAtMs: performance.now() }));
      scheduleInputDeadline();
    }, Math.max(0, deadline - performance.now()));
  };

  const observeFact = (fact: RawInputFact): void => {
    dispatchObservations(sampler.observe(fact));
    scheduleInputDeadline();
  };

  const pointerFact = (kind: RawPointerFact["kind"], event: PointerEvent): RawPointerFact => ({
    kind,
    occurredAtMs: performance.now(),
    pointerId: event.pointerId,
    screenX: event.screenX,
    screenY: event.screenY,
    buttons: event.buttons,
  });

  const pointerSessionPoint = (event: PointerEvent): PointerSessionPoint => ({
    pointerId: event.pointerId,
    xLogical: event.clientX,
    yLogical: event.clientY,
    occurredAtMs: performance.now(),
  });

  const pointerSessions = new PointerSessionController({
    open: openPointerSession,
    observe: observePointerSession,
    close: closePointerSession,
  }, {
    click: (_down, up) => {
      observeFact({
        kind: "resolvedClick", occurredAtMs: up.occurredAtMs, pointerId: up.pointerId,
        xLogical: up.xLogical, yLogical: up.yLogical,
      });
    },
    dragStarted: () => document.body.classList.add("is-dragging"),
    ended: (pointerId) => {
      document.body.classList.remove("is-dragging");
      if (stage.hasPointerCapture(pointerId)) stage.releasePointerCapture(pointerId);
    },
  });

  stage.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    if (pointerSessions.isActive()) return;
    stage.setPointerCapture(event.pointerId);
    void pointerSessions.pointerDown(pointerSessionPoint(event));
  });
  stage.addEventListener("pointermove", (event) => {
    pointerSessions.pointerMove(pointerSessionPoint(event));
    if (!pointerSessions.isActive()) {
      observeFact(pointerFact("pointerMove", event));
    }
  });
  stage.addEventListener("pointerup", (event) => {
    pointerSessions.pointerUp(pointerSessionPoint(event));
    document.body.classList.remove("is-dragging");
    if (stage.hasPointerCapture(event.pointerId)) stage.releasePointerCapture(event.pointerId);
  });
  stage.addEventListener("pointercancel", (event) => {
    pointerSessions.pointerCancel(pointerSessionPoint(event));
    document.body.classList.remove("is-dragging");
  });
  stage.addEventListener("lostpointercapture", (event) => {
    pointerSessions.lostPointerCapture(event.pointerId);
  });
  stage.addEventListener("pointerleave", (event) => observeFact(pointerFact("pointerLeave", event)));
  stage.addEventListener("contextmenu", (event) => {
    event.preventDefault();
    void safeInvoke("show_context_menu");
  });
  stage.addEventListener("keydown", (event) => {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      void observeInput({ kind: "singleClick", occurredAtMs: Math.floor(performance.now()) });
    } else if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
      event.preventDefault();
      void safeInvoke("show_context_menu");
    }
  });

  const acceptSnapshot = (payload: unknown, source: string): void => {
    const accepted = presentation.acceptSnapshot(payload, performance.now());
    if (!accepted) {
      console.warn(`[yunwei] 忽略非法或过期的${source}运行时快照。`);
      return;
    }
    const visibilityChanged = visible !== accepted.visible;
    visible = accepted.visible;
    applyInPlaceActionEffects(accepted.actionEffects);
    stage.hidden = !visible;
    if (!visible) lastHitRegionVisualKey = "";
    if (visibilityChanged || presentation.needsAnimation(performance.now()) || accepted.actionEffects.length > 0) {
      requestFrame();
    }
    observeFact({ kind: "visibilityChanged", occurredAtMs: performance.now(), visible });
  };
  let disposed = false;
  const unlisteners: Array<() => void> = [];
  const frameProbe = document.createElement("canvas");
  const frameProbeContext = frameProbe.getContext("2d", { willReadFrequently: true });
  const opaqueSampleCount = (): number => {
    if (!frameProbeContext || canvas.width < 32 || canvas.height < 32) return 0;
    const width = Math.min(64, canvas.width);
    const height = Math.min(64, canvas.height);
    frameProbe.width = width;
    frameProbe.height = height;
    frameProbeContext.clearRect(0, 0, width, height);
    frameProbeContext.drawImage(canvas, 0, 0, width, height);
    const pixels = frameProbeContext.getImageData(0, 0, width, height).data;
    let opaque = 0;
    for (let index = 3; index < pixels.length; index += 4) if ((pixels[index] ?? 0) >= 24) opaque += 1;
    return opaque;
  };
  const wait = (delayMs: number): Promise<void> => new Promise((resolve) => window.setTimeout(resolve, delayMs));
  const connectPresentation = async (): Promise<void> => {
    const listeners = [
      await requiredListen<unknown>("runtime://snapshot-v3", (payload) => acceptSnapshot(payload, "推送的")),
      await requiredListen<unknown>("runtime://pointer-session-ended", (payload) => {
        const ended = parsePointerSessionEndedV3(payload);
        if (!ended) {
          console.warn("[yunwei] 忽略非法的指针会话结束通知。");
          return;
        }
        pointerSessions.authoritativeEnd(ended.sessionId, ended.pointerId, ended.sessionEpoch);
      }),
    ];
    if (disposed) {
      for (const unlisten of listeners) unlisten();
      return;
    }
    unlisteners.push(...listeners);
    const bootstrap = await getPresentationBootstrap();
    acceptSnapshot(bootstrap.snapshot, "启动");
    resize();
    drawAndReport(performance.now());
    const opaquePixelCount = opaqueSampleCount();
    const acknowledgement = await acknowledgeRendererReady({
      protocolVersion: PROTOCOL_VERSION,
      rendererEpoch: bootstrap.rendererEpoch,
      sequence: ++presentationSequence,
      width: canvas.width,
      height: canvas.height,
      opaquePixelCount,
    });
    if (!acknowledgement.accepted || acknowledgement.rendererEpoch !== bootstrap.rendererEpoch) {
      throw new Error("Rust rejected renderer readiness");
    }
  };
  if (!isTauriRuntime()) {
    visible = true;
  } else {
    void startRendererConnection(spriteHydration, async () => {
      const delays = [100, 300, 1_000, 2_000, 5_000, 10_000];
      for (let attempt = 0; !disposed; attempt += 1) {
        try {
          await connectPresentation();
          return;
        } catch (error) {
          console.warn("[yunwei] 渲染握手失败，将重试。", error);
          for (const unlisten of unlisteners.splice(0)) unlisten();
          await wait(delays[Math.min(attempt, delays.length - 1)] ?? 10_000);
        }
      }
    });
  }

  window.addEventListener("beforeunload", () => {
    disposed = true;
    window.cancelAnimationFrame(animationHandle);
    if (inputDeadlineTimer) window.clearTimeout(inputDeadlineTimer);
    resizeObserver.disconnect();
    for (const unlisten of unlisteners) unlisten();
  }, { once: true });
}

async function hydrateSpriteRenderer(
  canvas: HTMLCanvasElement,
  replaceRenderer: (renderer: SpriteRenderer) => void,
): Promise<void> {
  const manifest = await settleWithin(fetchSpriteManifest("/assets/sprites/manifest.json"), 1_500)
    ?? DEFAULT_MANIFEST;
  const next = new SpriteRenderer(canvas, manifest);
  const loaded = await settleWithin(next.load(), 2_500);
  if (loaded) {
    replaceRenderer(next);
  } else {
    announce("角色资源加载失败，已启用简化外观。");
  }
}

const hitSampleCanvas = document.createElement("canvas");
const hitSampleContext = hitSampleCanvas.getContext("2d", { willReadFrequently: true });

function reportLocalHitRegion(canvas: HTMLCanvasElement, sequence: number): void {
  if (!hitSampleContext || canvas.width <= 0 || canvas.height <= 0) return;
  try {
    const width = Math.min(64, canvas.width);
    const height = Math.min(64, canvas.height);
    hitSampleCanvas.width = width;
    hitSampleCanvas.height = height;
    hitSampleContext.clearRect(0, 0, width, height);
    hitSampleContext.drawImage(canvas, 0, 0, width, height);
    const rgba = hitSampleContext.getImageData(0, 0, width, height).data;
    const observation = buildLocalHitRegionFromRgba({
      sequence,
      width,
      height,
      rgba,
    });
    if (observation) void safeInvoke("local_hit_region_observed", { observation });
  } catch {
    // Missing facts intentionally trigger Rust's small-window safe fallback.
  }
}

function spriteStateForPhase(phase: import("./pet-model").PresentationPhase): RenderState["state"] {
  const mapping: Record<import("./pet-model").PresentationPhase, RenderState["state"]> = {
    idleLoop: "idle", walkCycle: "walking", jumpPrepare: "stretching", jumpAscend: "tumbling",
    jumpApex: "tumbling", jumpDescend: "tumbling", landCompress: "sitting", landRecover: "idle", dragVisual: "dragged",
  };
  return mapping[phase];
}

async function startBubbleWindow(app: HTMLElement): Promise<void> {
  app.innerHTML = `
    <div class="bubble-stage">
      <div class="bubble" role="status" aria-live="polite" hidden></div>
    </div>
  `;
  const bubble = app.querySelector<HTMLElement>(".bubble");
  if (!bubble) return;

  let sequence = 1;
  const rendererEpoch = Math.max(1, Math.floor(performance.timeOrigin));
  let presenter!: BubblePresenter;
  const render = (): void => {
    const view = presenter.current();
    bubble.hidden = !view.visible;
    bubble.textContent = view.text;
    bubble.dataset.directiveId = view.id === null ? "" : String(view.id);
    bubble.dataset.kind = view.source ?? "";
    if (view.visible) requestAnimationFrame(() => {
      const presented = presenter.visibleFramePresented();
      if (presented) void reportBubblePresented(presented);
    });
  };
  presenter = new BubblePresenter(
    rendererEpoch,
    {
      schedule: (delayMs, callback) => {
        const handle = window.setTimeout(callback, delayMs);
        return () => window.clearTimeout(handle);
      },
    },
    (observation) => {
      void reportBubbleElapsed(observation);
    },
    () => sequence++,
  );

  const unlisteners = await Promise.all([
    safeListen<RuntimeSnapshotV3>("runtime://snapshot-v3", (payload) => {
      const prepared = presenter.acceptRuntimeSnapshot(payload);
      render();
      if (prepared) void reportBubblePrepared(prepared);
    }),
    safeListen<unknown>("bubble://commit-v3", (payload) => {
      if (presenter.acceptCommit(payload)) render();
    }),
    safeListen<BubblePresentationAcceptedV3>("bubble://accepted-v3", (payload) => {
      presenter.acceptPresentationAccepted(payload);
    }),
  ]);
  const ready: BubbleRendererReadyV3 = {
    protocolVersion: 3, sequence: sequence++, rendererEpoch, windowKind: "bubble",
  };
  await acknowledgeBubbleRendererReady(ready);

  window.addEventListener("beforeunload", () => {
    for (const unlisten of unlisteners) unlisten();
  }, { once: true });
}

function announce(message: string): void {
  const status = document.querySelector<HTMLElement>("#app-status");
  if (status) status.textContent = message;
}

function installGlobalErrorFallback(): void {
  window.addEventListener("error", (event) => announce(`云尾兽遇到了问题：${event.message}`));
  window.addEventListener("unhandledrejection", () => announce("云尾兽暂时无法完成这个动作。"));
  window.addEventListener("yunwei:bridge-error", () => announce("部分桌面功能暂时不可用。"));
}

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { PROTOCOL_VERSION, type AnimationObservation, type InputObservation, type RendererReadyObservation, type WindowKind } from "./pet-model";
import type { BubbleElapsedV3, BubbleEpochMessageV3, BubbleRendererReadyAckV3, BubbleRendererReadyV3, InPlaceActionObservationV3, InputObservationV3, PointerSessionAckV3, PointerSessionCloseV3, PointerSessionOpenV3, RuntimeSnapshotV3 } from "./runtime-protocol";

export function isTauriRuntime(): boolean {
  return "__TAURI_INTERNALS__" in window;
}

export function currentWindowKind(): WindowKind {
  const queryKind = new URLSearchParams(window.location.search).get("window");
  if (queryKind === "bubble") return "bubble";
  if (queryKind === "pet") return "pet";
  if (!isTauriRuntime()) return "pet";

  try {
    return getCurrentWindow().label === "bubble" ? "bubble" : "pet";
  } catch {
    return "pet";
  }
}

export async function safeInvoke<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T | undefined> {
  if (!isTauriRuntime()) return undefined;
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    reportBridgeError(`command:${command}`, error);
    return undefined;
  }
}

export async function safeListen<T>(
  event: string,
  handler: (payload: T) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => undefined;
  try {
    return await listen<T>(event, ({ payload }) => handler(payload));
  } catch (error) {
    reportBridgeError(`event:${event}`, error);
    return () => undefined;
  }
}

/** Control-plane calls must distinguish failure from a valid Rust response. */
export async function requiredInvoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauriRuntime()) throw new Error(`Tauri runtime is unavailable for ${command}`);
  return invoke<T>(command, args);
}

export async function requiredListen<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) throw new Error(`Tauri runtime is unavailable for ${event}`);
  return listen<T>(event, ({ payload }) => handler(payload));
}

export function observeInput(observation: InputObservation): Promise<void | undefined> {
  return safeInvoke<void>("input_observed", { protocolVersion: PROTOCOL_VERSION, observation });
}

export function openPointerSession(request: PointerSessionOpenV3): Promise<PointerSessionAckV3> {
  return requiredInvoke<PointerSessionAckV3>("pointer_session_open", { request });
}

export function observePointerSession(observation: InputObservationV3): Promise<void> {
  return requiredInvoke<void>("pointer_session_observed", { observation });
}

export function closePointerSession(close: PointerSessionCloseV3): Promise<void> {
  return requiredInvoke<void>("pointer_session_close", { close });
}

export function observeInPlaceAction(observation: InPlaceActionObservationV3): Promise<void> {
  return requiredInvoke<void>("in_place_action_observed", { observation });
}

export function observeAnimation(observation: AnimationObservation): Promise<void | undefined> {
  return safeInvoke<void>("animation_observed", { observation });
}

export interface PresentationBootstrap {
  protocolVersion: 3;
  rendererEpoch: number;
  snapshot: RuntimeSnapshotV3;
}

export interface PresentationAck {
  protocolVersion: 2;
  rendererEpoch: number;
  accepted: boolean;
}

export function getPresentationBootstrap(): Promise<PresentationBootstrap> {
  return requiredInvoke<PresentationBootstrap>("presentation_bootstrap");
}

export function acknowledgeRendererReady(observation: RendererReadyObservation): Promise<PresentationAck> {
  return requiredInvoke<PresentationAck>("renderer_ready", { observation });
}

export function acknowledgeBubbleRendererReady(observation: BubbleRendererReadyV3): Promise<BubbleRendererReadyAckV3> {
  return requiredInvoke<BubbleRendererReadyAckV3>("bubble_renderer_ready", { observation });
}

export function reportBubblePrepared(observation: BubbleEpochMessageV3): Promise<void> {
  return requiredInvoke<void>("bubble_prepared", { observation });
}

export function reportBubblePresented(observation: BubbleEpochMessageV3): Promise<void> {
  return requiredInvoke<void>("bubble_presented", { observation });
}

export function reportBubbleElapsed(observation: BubbleElapsedV3): Promise<void> {
  return requiredInvoke<void>("bubble_elapsed", { observation });
}

function reportBridgeError(source: string, error: unknown): void {
  console.error(`[yunwei] ${source}`, error);
  window.dispatchEvent(new CustomEvent("yunwei:bridge-error", { detail: source }));
}

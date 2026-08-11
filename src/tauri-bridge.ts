import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { PROTOCOL_VERSION, type AnimationObservation, type BubbleDirective, type BubbleExpiredObservation, type InputObservation, type RendererReadyObservation, type RuntimeSnapshot, type WindowKind } from "./pet-model";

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

export function observeAnimation(observation: AnimationObservation): Promise<void | undefined> {
  return safeInvoke<void>("animation_observed", { observation });
}

export interface PresentationBootstrap {
  protocolVersion: 2;
  rendererEpoch: number;
  snapshot: RuntimeSnapshot;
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

export function getAuthoritativeRuntimeSnapshot(): Promise<RuntimeSnapshot | undefined> {
  return safeInvoke<RuntimeSnapshot>("get_runtime_snapshot");
}

export function getActiveBubbleDirective(): Promise<BubbleDirective | undefined> {
  return safeInvoke<BubbleDirective>("get_active_bubble_directive");
}

export function observeBubble(observation: BubbleExpiredObservation): Promise<void | undefined> {
  return safeInvoke<void>("bubble_observed", { observation });
}

function reportBridgeError(source: string, error: unknown): void {
  console.error(`[yunwei] ${source}`, error);
  window.dispatchEvent(new CustomEvent("yunwei:bridge-error", { detail: source }));
}

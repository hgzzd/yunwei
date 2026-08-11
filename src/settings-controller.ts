import {
  PROTOCOL_VERSION,
} from "./pet-model";
import {
  parseSettingsError,
  parseSettingsPatch,
  parseSettingsSnapshot,
  type SettingsErrorCode,
  type SettingsPatch,
  type SettingsRequest,
  type SettingsSnapshot,
} from "./settings-protocol";

export interface SettingsControllerStatus {
  pending: boolean;
  errorCode: SettingsErrorCode | null;
}

/** Holds only the latest complete Rust snapshot; requested patches never mutate the view. */
export class SettingsController {
  private authoritative: SettingsSnapshot | null = null;
  private pendingRequest: string | null = null;
  private lastErrorCode: SettingsErrorCode | null = null;

  acceptSnapshot(payload: unknown): SettingsSnapshot | null {
    const snapshot = parseSettingsSnapshot(payload);
    if (!snapshot || snapshot.sequence <= (this.authoritative?.sequence ?? 0)) return null;
    this.authoritative = snapshot;
    return snapshot;
  }

  acceptPatchSnapshot(payload: unknown, requestId: string): SettingsSnapshot | null {
    if (requestId !== this.pendingRequest) return null;
    const parsed = parseSettingsSnapshot(payload);
    if (!parsed || parsed.sequence < (this.authoritative?.sequence ?? 0)) return null;
    const snapshot = parsed.sequence === this.authoritative?.sequence
      ? this.authoritative
      : this.acceptSnapshot(parsed);
    if (!snapshot) return null;
    this.pendingRequest = null;
    this.lastErrorCode = null;
    return snapshot;
  }

  acceptError(payload: unknown): SettingsSnapshot | null {
    const error = parseSettingsError(payload);
    if (!error || error.requestId !== this.pendingRequest) return null;
    this.pendingRequest = null;
    this.lastErrorCode = error.code;
    return this.authoritative;
  }

  requestPatch(requestId: string, candidate: SettingsPatch): SettingsRequest | null {
    const patch = parseSettingsPatch(candidate);
    if (!patch || !safeRequestId(requestId)) return null;
    this.pendingRequest = requestId;
    this.lastErrorCode = null;
    return { protocolVersion: PROTOCOL_VERSION, requestId, patch };
  }

  current(): SettingsSnapshot | null {
    return this.authoritative;
  }

  pendingRequestId(): string | null {
    return this.pendingRequest;
  }

  status(): SettingsControllerStatus {
    return { pending: this.pendingRequest !== null, errorCode: this.lastErrorCode };
  }
}

function safeRequestId(value: string): boolean {
  return /^[A-Za-z0-9_-]{1,64}$/u.test(value);
}

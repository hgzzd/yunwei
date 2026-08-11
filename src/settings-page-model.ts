import type { SettingsControllerStatus } from "./settings-controller";
import type { ProductSettings, RecoveryKind, SettingsErrorCode, SettingsSnapshot } from "./settings-protocol";

export interface SettingsPageView {
  ready: boolean;
  settings: ProductSettings | null;
  patchPending: boolean;
  errorMessage: string | null;
  recoveryMessage: string | null;
  diagnosticMessage: string | null;
  diagnosticDegraded: boolean;
}

const ERROR_COPY: Readonly<Record<SettingsErrorCode, string>> = {
  invalidPatch: "设置内容无效，已保留原设置。",
  writeFailed: "设置未能保存，已保留原设置。",
  autostartFailed: "开机启动设置未能应用，已保留原设置。",
  windowPolicyFailed: "窗口设置未能应用，已保留原设置。",
  resourceUnavailable: "设置服务暂不可用，请稍后重试。",
  loggingUnavailable: "本地诊断日志暂不可用，不影响继续使用。",
};

const RECOVERY_COPY: Readonly<Record<RecoveryKind, string | null>> = {
  clean: null,
  migrated: "旧版设置已迁移并规范化。",
  recoveredCorrupt: "设置文件损坏，已恢复安全默认值。",
  recoveredInvalid: "无效设置已恢复为安全值。",
  writeFailed: "最近一次写入失败，仍在使用最后有效设置。",
};

export function settingsPageView(
  snapshot: SettingsSnapshot | null,
  status: SettingsControllerStatus,
): SettingsPageView {
  if (!snapshot) {
    return {
      ready: false,
      settings: null,
      patchPending: status.pending,
      errorMessage: status.errorCode ? ERROR_COPY[status.errorCode] : null,
      recoveryMessage: null,
      diagnosticMessage: null,
      diagnosticDegraded: false,
    };
  }
  return {
    ready: true,
    settings: snapshot.settings,
    patchPending: status.pending,
    errorMessage: status.errorCode ? ERROR_COPY[status.errorCode] : null,
    recoveryMessage: snapshot.recoveryStatus.message ?? RECOVERY_COPY[snapshot.recoveryStatus.kind],
    diagnosticMessage: snapshot.diagnosticStatus.message
      ?? diagnosticMessage(snapshot.diagnosticStatus.degraded, snapshot.diagnosticStatus.loggingAvailable),
    diagnosticDegraded: snapshot.diagnosticStatus.degraded || !snapshot.diagnosticStatus.loggingAvailable,
  };
}

function diagnosticMessage(degraded: boolean, loggingAvailable: boolean): string | null {
  if (!loggingAvailable) return ERROR_COPY.loggingUnavailable;
  if (degraded) return "部分系统能力以降级模式启动，详情已记录到本地诊断日志。";
  return null;
}

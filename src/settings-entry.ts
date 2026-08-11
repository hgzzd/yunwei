import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { SettingsController } from "./settings-controller";
import { settingsPageView } from "./settings-page-model";
import {
  settingsPatchFromIntent,
  type SettingsError,
  type SettingsIntent,
  type SettingsRequest,
} from "./settings-protocol";
import "./settings.css";

const rootElement = document.querySelector<HTMLElement>("#settings-app");
if (!rootElement) throw new Error("settings root is missing");
const root: HTMLElement = rootElement;

root.innerHTML = `
  <article class="settings-shell">
    <h1 class="settings-heading">云尾兽设置</h1>
    <p class="settings-intro">这里展示 Rust 保存的当前设置；请求失败时会恢复为最后一份有效快照。</p>
    <fieldset id="settings-form" disabled>
      <section class="settings-card" aria-labelledby="appearance-heading">
        <h2 id="appearance-heading">陪伴方式</h2>
        <div class="settings-grid">
          <label class="settings-field">尺寸
            <select id="scale"><option value="small">小</option><option value="medium">中</option><option value="large">大</option></select>
          </label>
          <label class="settings-field">位置模式
            <select id="position-mode"><option value="followFooting">跟随落脚点</option><option value="fixed">固定显示器活动</option></select>
          </label>
          <label class="settings-field">生活节奏
            <select id="rhythm"><option value="calm">安静</option><option value="default">默认</option><option value="lively">活泼</option></select>
          </label>
          <label class="settings-field">说话频率
            <select id="speech"><option value="quiet">静默</option><option value="reduced">较少</option><option value="default">默认</option></select>
          </label>
        </div>
      </section>
      <section class="settings-card" aria-labelledby="window-heading">
        <h2 id="window-heading">窗口与命中</h2>
        <div class="settings-grid">
          <label class="settings-field">命中模式
            <select id="hit-test"><option value="smart">智能命中</option><option value="clickThrough">完全穿透</option></select>
          </label>
          <label class="settings-field">显示模式
            <select id="display-mode"><option value="aboveNormalWindows">普通窗口上方</option><option value="desktopOnly">仅桌面</option></select>
          </label>
        </div>
        <label class="settings-field" style="margin-top: 14px">指定应用隐藏（每行一个应用 ID）
          <textarea id="hide-rules" spellcheck="false" maxlength="4096"></textarea>
        </label>
        <p id="position-status" class="settings-help"></p>
      </section>
      <section class="settings-card" aria-labelledby="system-heading">
        <h2 id="system-heading">系统</h2>
        <label class="settings-check"><input id="autostart" type="checkbox" /> 开机启动</label>
        <label class="settings-check"><input id="sound" type="checkbox" /> 声音</label>
        <p class="settings-help">当前版本没有声音表现；此选项只保存偏好，不会新增声音触发。</p>
      </section>
    </fieldset>
    <section class="settings-card" aria-labelledby="status-heading">
      <h2 id="status-heading">恢复与诊断</h2>
      <p id="settings-status" class="settings-status" role="status" aria-live="polite">正在读取设置…</p>
      <p id="diagnostic-status" class="settings-status"></p>
    </section>
  </article>
`;

const controller = new SettingsController();
let requestSequence = 0;
const form = requiredElement<HTMLFieldSetElement>("#settings-form");
const scale = requiredElement<HTMLSelectElement>("#scale");
const positionMode = requiredElement<HTMLSelectElement>("#position-mode");
const rhythm = requiredElement<HTMLSelectElement>("#rhythm");
const speech = requiredElement<HTMLSelectElement>("#speech");
const hitTest = requiredElement<HTMLSelectElement>("#hit-test");
const displayMode = requiredElement<HTMLSelectElement>("#display-mode");
const hideRules = requiredElement<HTMLTextAreaElement>("#hide-rules");
const autostart = requiredElement<HTMLInputElement>("#autostart");
const sound = requiredElement<HTMLInputElement>("#sound");
const status = requiredElement<HTMLElement>("#settings-status");
const diagnostics = requiredElement<HTMLElement>("#diagnostic-status");
const positionStatus = requiredElement<HTMLElement>("#position-status");

bindSelect(scale, (value) => ({ kind: "setScale", value: value as "small" | "medium" | "large" }));
bindSelect(positionMode, (value) => ({ kind: "setPositionMode", value: value as "followFooting" | "fixed" }));
bindSelect(rhythm, (value) => ({ kind: "setRhythmPreset", value: value as "calm" | "default" | "lively" }));
bindSelect(speech, (value) => ({ kind: "setSpeechFrequency", value: value as "quiet" | "default" | "reduced" }));
bindSelect(hitTest, (value) => ({ kind: "setHitTestMode", value: value as "smart" | "clickThrough" }));
bindSelect(displayMode, (value) => ({ kind: "setDisplayMode", value: value as "aboveNormalWindows" | "desktopOnly" }));
autostart.addEventListener("change", () => void submitIntent({ kind: "setAutostartEnabled", value: autostart.checked }));
sound.addEventListener("change", () => void submitIntent({ kind: "setSoundEnabled", value: sound.checked }));
hideRules.addEventListener("change", () => void submitIntent({ kind: "setHideRules", value: hideRules.value.split(/\r?\n/u) }));

void start();

async function start(): Promise<void> {
  await Promise.all([
    listen<unknown>("pet://settings", ({ payload }) => {
      controller.acceptSnapshot(payload);
      render();
    }),
    listen<unknown>("pet://settings-error", ({ payload }) => {
      controller.acceptError(payload);
      render();
    }),
  ]).catch(() => undefined);
  try {
    const snapshot = await invoke<unknown>("get_settings_snapshot");
    controller.acceptSnapshot(snapshot);
  } catch {
    status.textContent = "设置服务暂不可用，请稍后重新打开设置。";
    status.dataset.level = "error";
  }
  render();
}

async function submitIntent(intent: SettingsIntent): Promise<void> {
  const request = controller.requestPatch(`settings-${++requestSequence}`, settingsPatchFromIntent(intent));
  render();
  if (!request) return;
  try {
    const payload = await invoke<unknown>("settings_requested", { request });
    acceptSettingsResponse(payload, request);
  } catch (payload) {
    if (!controller.acceptError(payload)) {
      controller.acceptError(unavailableError(request));
    }
  }
  render();
}

function acceptSettingsResponse(payload: unknown, request: SettingsRequest): void {
  if (controller.acceptPatchSnapshot(payload, request.requestId)) return;
  if (controller.acceptError(payload)) return;
  controller.acceptError(unavailableError(request));
}

function unavailableError(request: SettingsRequest): SettingsError {
  return {
    protocolVersion: 2,
    requestId: request.requestId,
    code: "resourceUnavailable",
    recoverable: true,
    fallbackApplied: true,
  };
}

function render(): void {
  const view = settingsPageView(controller.current(), controller.status());
  root.ariaBusy = String(!view.ready || view.patchPending);
  form.disabled = !view.ready || view.patchPending;
  if (!view.settings) return;
  scale.value = view.settings.scale;
  positionMode.value = view.settings.positionMode;
  rhythm.value = view.settings.rhythmPreset;
  speech.value = view.settings.speechFrequency;
  hitTest.value = view.settings.hitTestMode;
  displayMode.value = view.settings.displayMode;
  hideRules.value = view.settings.hideRules.map(({ appId }) => appId).join("\n");
  autostart.checked = view.settings.autostartEnabled;
  sound.checked = view.settings.soundEnabled;
  positionStatus.textContent = view.settings.safePosition.monitorId === null
    ? "位置恢复：自动选择可用显示器"
    : "位置恢复：已保存可用显示器上的安全位置";

  status.textContent = view.patchPending
    ? "正在应用设置…"
    : view.errorMessage ?? view.recoveryMessage ?? "设置已由 Rust 保存并生效。";
  status.dataset.level = view.errorMessage ? "error" : view.recoveryMessage ? "warning" : "normal";
  diagnostics.textContent = view.diagnosticMessage
    ?? (view.diagnosticDegraded ? "部分系统能力以降级模式启动，详情已记录到本地诊断日志。" : "本地诊断正常。日志不会上传。" );
  diagnostics.dataset.level = view.diagnosticDegraded ? "warning" : "normal";
}

function bindSelect(element: HTMLSelectElement, toIntent: (value: string) => SettingsIntent): void {
  element.addEventListener("change", () => void submitIntent(toIntent(element.value)));
}

function requiredElement<T extends Element>(selector: string): T {
  const element = root.querySelector<T>(selector);
  if (!element) throw new Error(`settings element is missing: ${selector}`);
  return element;
}

import { animationFor, frameAtTime, frameRect } from "./animation";
import type { InPlaceActionName, InPlaceActionSpec, RenderState, SpriteManifest } from "./pet-model";

export interface SpriteResourceUrls {
  required: Set<string>;
  optional: Set<string>;
}

export function classifySpriteResourceUrls(manifest: SpriteManifest): SpriteResourceUrls {
  const required = new Set<string>([manifest.imageUrl]);
  const optional = new Set<string>();
  for (const animation of Object.values(manifest.animations)) {
    if (animation?.imageUrl) required.add(animation.imageUrl);
  }
  for (const animation of Object.values(manifest.inPlaceActions ?? {})) {
    if (animation?.imageUrl && !required.has(animation.imageUrl)) optional.add(animation.imageUrl);
  }
  return { required, optional };
}

export function baseRendererCanStart(resources: SpriteResourceUrls, loaded: ReadonlySet<string>): boolean {
  return [...resources.required].every((url) => loaded.has(url));
}

export class SpriteRenderer {
  private readonly images = new Map<string, HTMLImageElement>();
  private startTime = performance.now();
  private state: RenderState = { state: "idle", facing: "right" };
  private inPlaceAction: { name: InPlaceActionName; spec: InPlaceActionSpec; startedAtMs: number } | null = null;

  constructor(
    private readonly canvas: HTMLCanvasElement,
    private readonly manifest: SpriteManifest,
  ) {}

  async load(): Promise<boolean> {
    const resources = classifySpriteResourceUrls(this.manifest);
    const urls = new Set([...resources.required, ...resources.optional]);

    await Promise.all([...urls].map(async (url) => {
      const image = new Image();
      image.decoding = "async";
      const loaded = new Promise<boolean>((resolve) => {
        image.addEventListener("load", () => resolve(true), { once: true });
        image.addEventListener("error", () => resolve(false), { once: true });
      });
      image.src = url;
      if (await loaded) this.images.set(url, image);
    }));

    return baseRendererCanStart(resources, new Set(this.images.keys()));
  }

  setState(next: RenderState): void {
    if (next.state !== this.state.state) this.startTime = performance.now();
    this.state = next;
  }

  inPlaceActionDuration(action: InPlaceActionName): number | null {
    const spec = this.manifest.inPlaceActions?.[action];
    if (!spec) return null;
    const imageUrl = spec.imageUrl ?? this.manifest.imageUrl;
    if (!this.images.has(imageUrl)) return null;
    return Math.ceil(spec.frames.length / spec.fps * 1_000);
  }

  startInPlaceAction(action: InPlaceActionName, nowMs: number): boolean {
    const spec = this.manifest.inPlaceActions?.[action];
    if (!spec || this.inPlaceActionDuration(action) === null) return false;
    this.inPlaceAction = { name: action, spec, startedAtMs: nowMs };
    return true;
  }

  clearInPlaceAction(): void {
    this.inPlaceAction = null;
  }

  visualFrameKey(nowMs: number): string {
    const fixedAction = this.inPlaceAction;
    const animation = fixedAction?.spec ?? animationFor(this.manifest, this.state.state);
    const frame = frameAtTime(
      animation,
      nowMs - (fixedAction?.startedAtMs ?? this.startTime),
      animation.loop ? this.state.frame : undefined,
    );
    return [
      fixedAction?.name ?? this.state.state,
      frame,
      this.state.facing,
      this.canvas.width,
      this.canvas.height,
    ].join(":");
  }

  resize(width: number, height: number, pixelRatio = window.devicePixelRatio || 1): void {
    const safeWidth = Math.max(1, Math.round(width * pixelRatio));
    const safeHeight = Math.max(1, Math.round(height * pixelRatio));
    if (this.canvas.width !== safeWidth) this.canvas.width = safeWidth;
    if (this.canvas.height !== safeHeight) this.canvas.height = safeHeight;
  }

  draw(now = performance.now()): void {
    const context = this.canvas.getContext("2d");
    if (!context) return;

    const width = this.canvas.width;
    const height = this.canvas.height;
    context.clearRect(0, 0, width, height);

    const fixedAction = this.inPlaceAction;
    const animation = fixedAction?.spec ?? animationFor(this.manifest, this.state.state);
    const imageUrl = animation.imageUrl ?? this.manifest.imageUrl;
    const image = this.images.get(imageUrl) ?? this.images.get(this.manifest.imageUrl);
    if (!image) {
      drawFallbackPet(context, width, height, this.state);
      return;
    }

    const frame = frameAtTime(
      animation,
      now - (fixedAction?.startedAtMs ?? this.startTime),
      animation.loop ? this.state.frame : undefined,
    );
    const sourceWidth = animation.frameWidth
      ?? (animation.columns ? image.naturalWidth / animation.columns : this.manifest.frameWidth);
    const cell = frameRect(frame, image.naturalWidth, {
      frameWidth: sourceWidth,
      frameHeight: animation.frameHeight ?? image.naturalHeight ?? this.manifest.frameHeight,
    });
    const source = cell;
    const scale = Math.min(width / source.width, height / source.height) * 0.94;
    const destinationWidth = source.width * scale;
    const destinationHeight = source.height * scale;
    const destinationX = (width - destinationWidth) / 2;
    const destinationY = height - destinationHeight;
    const direction = this.state.facing === "left" ? -1 : 1;
    context.save();
    if (direction < 0) {
      context.translate(width, 0);
      context.scale(-1, 1);
    }
    context.imageSmoothingEnabled = true;
    context.imageSmoothingQuality = "high";
    context.drawImage(
      image,
      source.x,
      source.y,
      source.width,
      source.height,
      destinationX,
      destinationY,
      destinationWidth,
      destinationHeight,
    );
    context.restore();
  }

}

function drawFallbackPet(
  context: CanvasRenderingContext2D,
  width: number,
  height: number,
  state: RenderState,
): void {
  const direction = state.facing === "left" ? -1 : 1;
  const unit = Math.min(width, height) / 256;
  const xOffset = (width - 256 * unit) / 2;
  const yOffset = height - 256 * unit;
  context.save();
  context.translate(xOffset + (direction < 0 ? 256 * unit : 0), yOffset);
  context.scale(direction * unit, unit);

  context.fillStyle = "#80d5f4";
  context.beginPath();
  context.arc(190, 132, 45, 0, Math.PI * 2);
  context.arc(220, 112, 31, 0, Math.PI * 2);
  context.arc(229, 151, 35, 0, Math.PI * 2);
  context.arc(190, 169, 38, 0, Math.PI * 2);
  context.fill();

  context.fillStyle = "#fffaf0";
  context.strokeStyle = "#35516d";
  context.lineWidth = 5;
  context.beginPath();
  context.ellipse(121, 143, 75, 68, -0.08, 0, Math.PI * 2);
  context.fill();
  context.stroke();

  context.beginPath();
  context.moveTo(69, 104);
  context.lineTo(78, 55);
  context.lineTo(108, 91);
  context.moveTo(126, 83);
  context.lineTo(155, 51);
  context.lineTo(163, 103);
  context.stroke();

  context.fillStyle = "#35516d";
  context.beginPath();
  context.arc(102, 127, 7, 0, Math.PI * 2);
  context.arc(143, 125, 7, 0, Math.PI * 2);
  context.fill();

  context.strokeStyle = "#ff8f82";
  context.lineCap = "round";
  context.lineWidth = 5;
  context.beginPath();
  context.arc(123, 143, 12, 0.2, Math.PI - 0.2);
  context.stroke();

  context.fillStyle = "#ff8f82";
  context.beginPath();
  context.arc(78, 145, 8, 0, Math.PI * 2);
  context.arc(164, 143, 8, 0, Math.PI * 2);
  context.fill();

  context.restore();
}

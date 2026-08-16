import { readdir, readFile, stat } from "node:fs/promises";
import { dirname, extname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { inflateSync } from "node:zlib";

const PNG_SIGNATURE = "89504e470d0a1a0a";

export function decodePngAlpha(buffer) {
  if (!buffer || buffer.length < 33 || buffer.subarray(0, 8).toString("hex") !== PNG_SIGNATURE) {
    throw new Error("不是有效的 PNG 文件");
  }
  let offset = 8;
  let width;
  let height;
  let bitDepth;
  let colorType;
  let interlace;
  const compressed = [];
  while (offset + 12 <= buffer.length) {
    const length = buffer.readUInt32BE(offset);
    const type = buffer.toString("ascii", offset + 4, offset + 8);
    const dataStart = offset + 8;
    const dataEnd = dataStart + length;
    if (dataEnd + 4 > buffer.length) throw new Error("PNG chunk 数据不完整");
    if (type === "IHDR") {
      width = buffer.readUInt32BE(dataStart);
      height = buffer.readUInt32BE(dataStart + 4);
      bitDepth = buffer[dataStart + 8];
      colorType = buffer[dataStart + 9];
      interlace = buffer[dataStart + 12];
    } else if (type === "IDAT") {
      compressed.push(buffer.subarray(dataStart, dataEnd));
    }
    offset = dataEnd + 4;
    if (type === "IEND") break;
  }
  if (!width || !height || bitDepth !== 8 || ![4, 6].includes(colorType) || interlace !== 0 || compressed.length === 0) {
    throw new Error("PNG 必须是 8-bit、非交错、带 alpha 的灰度或 RGBA 图像");
  }
  const bytesPerPixel = colorType === 6 ? 4 : 2;
  const rowLength = width * bytesPerPixel;
  const inflated = inflateSync(Buffer.concat(compressed));
  if (inflated.length !== (rowLength + 1) * height) throw new Error("PNG 解压后的扫描线长度非法");
  const pixels = Buffer.alloc(rowLength * height);
  for (let y = 0; y < height; y += 1) {
    const filter = inflated[y * (rowLength + 1)];
    if (filter > 4) throw new Error(`PNG 使用了未知过滤器 ${filter}`);
    for (let x = 0; x < rowLength; x += 1) {
      const raw = inflated[y * (rowLength + 1) + 1 + x];
      const left = x >= bytesPerPixel ? pixels[y * rowLength + x - bytesPerPixel] : 0;
      const up = y > 0 ? pixels[(y - 1) * rowLength + x] : 0;
      const upperLeft = y > 0 && x >= bytesPerPixel ? pixels[(y - 1) * rowLength + x - bytesPerPixel] : 0;
      pixels[y * rowLength + x] = unfilterByte(filter, raw, left, up, upperLeft);
    }
  }
  const alpha = new Uint8Array(width * height);
  const alphaOffset = colorType === 6 ? 3 : 1;
  for (let index = 0; index < alpha.length; index += 1) alpha[index] = pixels[index * bytesPerPixel + alphaOffset];
  return { width, height, alpha };
}

function unfilterByte(filter, raw, left, up, upperLeft) {
  if (filter === 0) return raw;
  if (filter === 1) return (raw + left) & 0xff;
  if (filter === 2) return (raw + up) & 0xff;
  if (filter === 3) return (raw + Math.floor((left + up) / 2)) & 0xff;
  const estimate = left + up - upperLeft;
  const leftDistance = Math.abs(estimate - left);
  const upDistance = Math.abs(estimate - up);
  const upperLeftDistance = Math.abs(estimate - upperLeft);
  const predictor = leftDistance <= upDistance && leftDistance <= upperLeftDistance
    ? left
    : upDistance <= upperLeftDistance ? up : upperLeft;
  return (raw + predictor) & 0xff;
}

export function validateMicroActionStability(image, spec) {
  const failures = [];
  const { frameWidth, frameHeight } = spec;
  const columns = spec.columns ?? Math.floor(image.width / frameWidth);
  if (!Number.isInteger(columns) || columns < 1 || image.width % frameWidth !== 0 || image.height % frameHeight !== 0) {
    return ["图集尺寸与微动作帧网格不匹配"];
  }
  const frames = spec.frames.map((frame) => extractAlphaFrame(image, frame, columns, frameWidth, frameHeight));
  if (frames.some((frame) => frame === null)) return ["微动作帧索引超出图集容量"];
  for (let index = 1; index < frames.length; index += 1) {
    const before = alphaMetrics(frames[index - 1], frameWidth, frameHeight);
    const after = alphaMetrics(frames[index], frameWidth, frameHeight);
    const contactIou = maskIou(before.contact, after.contact);
    if (contactIou < 0.95) failures.push(`相邻帧 ${index - 1}/${index} 底部接触区 alpha IoU ${contactIou.toFixed(3)} 低于 0.95`);
    if (Math.abs(before.centroidX - after.centroidX) > frameWidth * 0.02
      || Math.abs(before.centroidY - after.centroidY) > frameHeight * 0.02) {
      failures.push(`相邻帧 ${index - 1}/${index} 非透明质心移动超过帧宽高的 2%`);
    }
    const areaDelta = Math.abs(before.boundingArea - after.boundingArea) / Math.max(before.boundingArea, after.boundingArea, 1);
    if (areaDelta > 0.05) failures.push(`相邻帧 ${index - 1}/${index} 包围盒面积变化 ${(areaDelta * 100).toFixed(1)}% 超过 5%`);
  }
  return failures;
}

function extractAlphaFrame(image, frame, columns, frameWidth, frameHeight) {
  const capacity = columns * Math.floor(image.height / frameHeight);
  if (!Number.isInteger(frame) || frame < 0 || frame >= capacity) return null;
  const startX = (frame % columns) * frameWidth;
  const startY = Math.floor(frame / columns) * frameHeight;
  const result = new Uint8Array(frameWidth * frameHeight);
  for (let y = 0; y < frameHeight; y += 1) {
    const sourceStart = (startY + y) * image.width + startX;
    result.set(image.alpha.subarray(sourceStart, sourceStart + frameWidth), y * frameWidth);
  }
  return result;
}

function alphaMetrics(alpha, width, height) {
  let count = 0;
  let sumX = 0;
  let sumY = 0;
  let minX = width;
  let maxX = -1;
  let minY = height;
  let maxY = -1;
  const contact = new Set();
  const contactMinX = Math.floor(width * 0.25);
  const contactMaxX = Math.ceil(width * 0.75);
  const contactMinY = Math.floor(height * 0.8);
  for (let y = 0; y < height; y += 1) for (let x = 0; x < width; x += 1) {
    if (alpha[y * width + x] === 0) continue;
    count += 1;
    sumX += x;
    sumY += y;
    minX = Math.min(minX, x);
    maxX = Math.max(maxX, x);
    minY = Math.min(minY, y);
    maxY = Math.max(maxY, y);
    if (x >= contactMinX && x < contactMaxX && y >= contactMinY) contact.add(`${x}:${y}`);
  }
  return {
    centroidX: count === 0 ? width / 2 : sumX / count,
    centroidY: count === 0 ? height : sumY / count,
    boundingArea: count === 0 ? 0 : (maxX - minX + 1) * (maxY - minY + 1),
    contact,
  };
}

function maskIou(left, right) {
  if (left.size === 0 && right.size === 0) return 1;
  let intersection = 0;
  for (const pixel of left) if (right.has(pixel)) intersection += 1;
  return intersection / (left.size + right.size - intersection);
}

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const manifestPath = resolve(root, "public/assets/sprites/manifest.json");
const spriteRoot = resolve(root, "public/assets/sprites");
const audioRoot = resolve(root, "public/assets/audio");
const iconRoot = resolve(root, "src-tauri/icons");
const failures = [];
const pngDimensions = new Map();
const pngAlphaImages = new Map();
const inPlaceActionNames = new Set([
  "blink", "breath", "earFlick", "tailFlick", "headTilt", "earsBack",
  "relax", "held", "stretch", "sit", "shortSleep",
]);
const microActionNames = new Set(["blink", "breath", "earFlick", "tailFlick"]);
const manifestKeys = new Set(["imageUrl", "frameWidth", "frameHeight", "presentation", "animations", "inPlaceActions"]);
const animationKeys = new Set(["imageUrl", "frames", "fps", "loop", "columns", "frameWidth", "frameHeight"]);
const actionKeys = new Set([...animationKeys, "anchor", "anchorPoint", "playback", "interruption", "durationBounds"]);
const expectedFrameCounts = {
  // Companion idle and drag are intentionally still. Their source sheets may
  // contain extra artwork, but presenting those frames as a 12fps loop makes
  // the pet look like it is compulsively gesturing.
  idle: 1,
  walking: 8,
  running: 6,
  sitting: 4,
  sleeping: 6,
  stretching: 6,
  tumbling: 8,
  dragged: 1,
};
const expectedFps = {
  idle: 1,
  dragged: 1,
};

const fail = (message) => failures.push(message);

const readRequired = async (file, label) => {
  try {
    const info = await stat(file);
    if (!info.isFile() || info.size === 0) throw new Error("文件为空或不是普通文件");
    return await readFile(file);
  } catch (error) {
    fail(`${label}: ${error.message}`);
    return null;
  }
};

const parsePng = (buffer, label) => {
  if (!buffer || buffer.length < 33) {
    fail(`${label}: PNG 数据不完整`);
    return null;
  }
  const signature = "89504e470d0a1a0a";
  if (buffer.subarray(0, 8).toString("hex") !== signature) {
    fail(`${label}: 不是有效的 PNG 文件`);
    return null;
  }
  const width = buffer.readUInt32BE(16);
  const height = buffer.readUInt32BE(20);
  const colorType = buffer[25];
  if (width === 0 || height === 0) fail(`${label}: PNG 尺寸不能为 0`);
  if (![4, 6].includes(colorType)) fail(`${label}: PNG 必须包含 alpha 通道`);
  return { width, height };
};

let manifest = null;
try {
  manifest = JSON.parse(await readFile(manifestPath, "utf8"));
} catch (error) {
  fail(`图集清单 public/assets/sprites/manifest.json: ${error.message}`);
}

const pngReferences = new Set();
const collectPngReferences = (value) => {
  if (typeof value === "string" && extname(value.split(/[?#]/, 1)[0]).toLowerCase() === ".png") {
    pngReferences.add(value);
  } else if (Array.isArray(value)) {
    value.forEach(collectPngReferences);
  } else if (value && typeof value === "object") {
    Object.values(value).forEach(collectPngReferences);
  }
};

if (manifest) {
  for (const key of Object.keys(manifest)) if (!manifestKeys.has(key)) fail(`图集清单包含未知字段: ${key}`);
  collectPngReferences(manifest);
  if (pngReferences.size === 0) fail("图集清单至少要引用一个 PNG 文件");
  if (manifest.frameWidth !== 256 || manifest.frameHeight !== 256) {
    fail("图集清单的 frameWidth/frameHeight 必须是 256×256");
  }

  const animations = manifest.animations;
  const presentationPhases = ["idleLoop", "walkCycle", "jumpPrepare", "jumpAscend", "jumpApex", "jumpDescend", "landCompress", "landRecover", "dragVisual"];
  for (const phase of presentationPhases) {
    const spec = manifest.presentation?.[phase];
    if (!spec || typeof spec.animation !== "string" || spec.anchor !== "bottomCenter" || typeof spec.loop !== "boolean") {
      fail(`M1 表现阶段 ${phase} 必须声明 animation、bottomCenter 锚点和 loop`);
      continue;
    }
    const source = animations?.[spec.animation];
    if (!source || !Array.isArray(spec.frames) || spec.frames.length === 0
      || !spec.frames.every((frame) => Number.isInteger(frame) && source.frames.includes(frame))) {
      fail(`M1 表现阶段 ${phase} 必须引用已有图集中的有效帧`);
    }
  }
  for (const [state, expectedCount] of Object.entries(expectedFrameCounts)) {
    if (!animations || !(state in animations)) {
      fail(`图集清单缺少动作: ${state}`);
      continue;
    }
    for (const key of Object.keys(animations[state] ?? {})) {
      if (!animationKeys.has(key)) fail(`动作 ${state} 包含未知字段: ${key}`);
    }
    const frames = animations[state]?.frames;
    if (!Array.isArray(frames) || frames.length !== expectedCount) {
      fail(`动作 ${state} 必须包含 ${expectedCount} 个帧索引`);
    } else if (!frames.every((frame) => Number.isInteger(frame) && frame >= 0)) {
      fail(`动作 ${state} 的帧索引必须是非负整数`);
    }
    const fps = expectedFps[state] ?? 12;
    if (animations[state]?.fps !== fps) fail(`动作 ${state} 必须以 ${fps}fps 播放`);
    if (typeof animations[state]?.loop !== "boolean") fail(`动作 ${state} 必须明确 loop 布尔值`);
  }
}

const resolvePublicAsset = (reference) => {
  const clean = reference.split(/[?#]/, 1)[0].replaceAll("\\", "/");
  if (clean.startsWith("/")) return resolve(root, "public", clean.slice(1));
  if (clean.startsWith("assets/")) return resolve(root, "public", clean);
  return resolve(spriteRoot, clean);
};

for (const reference of pngReferences) {
  const file = resolvePublicAsset(reference);
  const relative = file.startsWith(root) ? file.slice(root.length + 1) : reference;
  if (!file.startsWith(spriteRoot)) {
    fail(`图集 PNG 必须位于 public/assets/sprites: ${reference}`);
    continue;
  }
  const dimensions = parsePng(await readRequired(file, relative), relative);
  if (dimensions) {
    pngDimensions.set(reference, dimensions);
    if (dimensions.width % 256 !== 0 || dimensions.height % 256 !== 0) {
      fail(`${relative}: 图集宽高必须是 256 的整数倍，实际为 ${dimensions.width}×${dimensions.height}`);
    }
    try {
      pngAlphaImages.set(reference, decodePngAlpha(await readFile(file)));
    } catch (error) {
      fail(`${relative}: 无法解码 alpha: ${error.message}`);
    }
  }
}

if (manifest?.animations) {
  for (const [state, animation] of Object.entries(manifest.animations)) {
    if (!animation || typeof animation !== "object") continue;
    const imageUrl = animation.imageUrl ?? manifest.imageUrl;
    const dimensions = pngDimensions.get(imageUrl);
    if (!dimensions) continue;
    const frameWidth = animation.frameWidth ?? manifest.frameWidth;
    const frameHeight = animation.frameHeight ?? manifest.frameHeight;
    if (frameWidth !== 256 || frameHeight !== 256) {
      fail(`动作 ${state} 的有效帧尺寸必须是 256×256`);
      continue;
    }
    const capacity = (dimensions.width / frameWidth) * (dimensions.height / frameHeight);
    if (animation.frames?.some((frame) => frame >= capacity)) {
      fail(`动作 ${state} 的帧索引超出图集容量 ${capacity}`);
    }
  }
}

let qualifiedMicroActions = 0;
if (!manifest?.inPlaceActions || typeof manifest.inPlaceActions !== "object" || Array.isArray(manifest.inPlaceActions)) {
  fail("发布门槛要求 inPlaceActions 至少包含 blink、breath、earFlick 或 tailFlick 中的一项");
} else {
  for (const [action, spec] of Object.entries(manifest.inPlaceActions)) {
    const actionFailures = [];
    const reject = (message) => actionFailures.push(`原地动作 ${action}: ${message}`);
    if (!inPlaceActionNames.has(action)) reject("动作名未知");
    if (!spec || typeof spec !== "object" || Array.isArray(spec)) {
      reject("契约必须是对象");
    } else {
      for (const key of Object.keys(spec)) if (!actionKeys.has(key)) reject(`包含未知字段 ${key}`);
      const frameWidth = spec.frameWidth ?? manifest.frameWidth;
      const frameHeight = spec.frameHeight ?? manifest.frameHeight;
      if (frameWidth !== manifest.frameWidth || frameHeight !== manifest.frameHeight) reject("所有动作帧必须使用 manifest 的统一尺寸");
      if (spec.anchor !== "bottomCenter"
        || !spec.anchorPoint || Object.keys(spec.anchorPoint).some((key) => !["x", "y"].includes(key))
        || spec.anchorPoint.x !== frameWidth / 2 || spec.anchorPoint.y !== frameHeight) {
        reject("必须显式声明完全一致的 bottomCenter 锚点坐标");
      }
      if (!Array.isArray(spec.frames) || spec.frames.length === 0
        || !spec.frames.every((frame) => Number.isInteger(frame) && frame >= 0)) reject("frames 必须是非空非负整数数组");
      if (!(Number.isFinite(spec.fps) && spec.fps > 0)) reject("fps 必须是正有限数");
      if (typeof spec.loop !== "boolean") reject("loop 必须是布尔值");
      const bounds = spec.durationBounds;
      if (!bounds || typeof bounds !== "object" || Array.isArray(bounds)
        || Object.keys(bounds).some((key) => !["minMs", "maxMs"].includes(key))
        || !Number.isSafeInteger(bounds.minMs) || bounds.minMs <= 0
        || !Number.isSafeInteger(bounds.maxMs) || bounds.maxMs < bounds.minMs || bounds.maxMs > 60_000) {
        reject("durationBounds 必须是 1..60000ms 内的有效 minMs/maxMs");
      }
      if (action === "held") {
        if (spec.playback !== "held" || spec.interruption !== "pointerSessionEnd" || spec.loop !== true) {
          reject("held 只能循环播放并由对应 pointer session 结束");
        }
      } else if (spec.playback !== "oneShot" || spec.interruption !== "higherPriority" || spec.loop !== false) {
        reject("非 held 动作必须 oneShot、可被更高优先级打断且不得永久循环");
      }
      if (spec.playback === "oneShot" && bounds && Number.isFinite(spec.fps) && spec.fps > 0 && Array.isArray(spec.frames)) {
        const durationMs = spec.frames.length / spec.fps * 1_000;
        if (durationMs < bounds.minMs || durationMs > bounds.maxMs) reject("自然播放时长超出 durationBounds");
      }
      const imageUrl = spec.imageUrl ?? manifest.imageUrl;
      const image = pngAlphaImages.get(imageUrl);
      if (!image) {
        reject("PNG 缺失或 alpha 无法解码");
      } else if (Array.isArray(spec.frames) && Number.isFinite(frameWidth) && Number.isFinite(frameHeight)) {
        const columns = spec.columns ?? Math.floor(image.width / frameWidth);
        const capacity = columns * Math.floor(image.height / frameHeight);
        if (!Number.isInteger(columns) || columns < 1 || spec.frames.some((frame) => frame >= capacity)) {
          reject(`帧索引超出图集容量 ${capacity}`);
        } else if (microActionNames.has(action)) {
          for (const message of validateMicroActionStability(image, {
            frames: spec.frames, columns, frameWidth, frameHeight,
          })) reject(message);
        }
      }
    }
    failures.push(...actionFailures);
    if (microActionNames.has(action) && actionFailures.length === 0) qualifiedMicroActions += 1;
  }
  if (qualifiedMicroActions === 0) {
    fail("发布门槛未满足：至少需要一个通过 alpha 稳定性检查的 blink、breath、earFlick 或 tailFlick");
  }
}

let wavFiles = [];
try {
  wavFiles = (await readdir(audioRoot)).filter((file) => extname(file).toLowerCase() === ".wav");
} catch (error) {
  fail(`音效目录 public/assets/audio: ${error.message}`);
}
if (wavFiles.length === 0) fail("public/assets/audio 至少需要一个 WAV 音效");
for (const name of wavFiles) {
  const buffer = await readRequired(resolve(audioRoot, name), `public/assets/audio/${name}`);
  if (buffer && (buffer.length < 12 || buffer.toString("ascii", 0, 4) !== "RIFF" || buffer.toString("ascii", 8, 12) !== "WAVE")) {
    fail(`public/assets/audio/${name}: 不是有效的 RIFF/WAVE 文件`);
  }
}

for (const name of ["32x32.png", "128x128.png", "128x128@2x.png"]) {
  parsePng(await readRequired(resolve(iconRoot, name), `src-tauri/icons/${name}`), `src-tauri/icons/${name}`);
}
const ico = await readRequired(resolve(iconRoot, "icon.ico"), "src-tauri/icons/icon.ico");
if (ico && (ico.length < 6 || ico.readUInt16LE(0) !== 0 || ico.readUInt16LE(2) !== 1 || ico.readUInt16LE(4) === 0)) {
  fail("src-tauri/icons/icon.ico: ICO 文件头无效");
}

const isMain = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  if (failures.length > 0) {
    console.error("资源校验失败：");
    for (const failure of failures) console.error(`- ${failure}`);
    process.exitCode = 1;
  } else {
    console.log(`资源校验通过：${pngReferences.size} 个图集、${wavFiles.length} 个 WAV 音效及 Windows 图标有效。`);
  }
}

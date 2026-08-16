import assert from "node:assert/strict";
import { test } from "node:test";
import { deflateSync } from "node:zlib";
import {
  decodePngAlpha,
  validateMicroActionStability,
} from "./validate-assets.mjs";

function crc32(buffer) {
  let crc = 0xffffffff;
  for (const byte of buffer) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit += 1) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function chunk(type, data) {
  const name = Buffer.from(type, "ascii");
  const length = Buffer.alloc(4);
  length.writeUInt32BE(data.length);
  const checksum = Buffer.alloc(4);
  checksum.writeUInt32BE(crc32(Buffer.concat([name, data])));
  return Buffer.concat([length, name, data, checksum]);
}

function rgbaPng(width, height, rgba) {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 6;
  const rows = [];
  for (let y = 0; y < height; y += 1) {
    rows.push(Buffer.from([0]), Buffer.from(rgba.slice(y * width * 4, (y + 1) * width * 4)));
  }
  return Buffer.concat([
    Buffer.from("89504e470d0a1a0a", "hex"),
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(Buffer.concat(rows))),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

test("decodes the alpha channel from an RGBA PNG", () => {
  const decoded = decodePngAlpha(rgbaPng(2, 1, [255, 0, 0, 0, 0, 255, 0, 200]));
  assert.equal(decoded.width, 2);
  assert.equal(decoded.height, 1);
  assert.deepEqual([...decoded.alpha], [0, 200]);
});

test("accepts stable micro frames and rejects shifted silhouettes", () => {
  const stable = new Uint8Array(20 * 10);
  for (let y = 2; y < 10; y += 1) for (let x = 6; x < 14; x += 1) stable[y * 20 + x] = 255;
  const identicalSheet = new Uint8Array(40 * 10);
  for (let y = 0; y < 10; y += 1) {
    identicalSheet.set(stable.slice(y * 20, (y + 1) * 20), y * 40);
    identicalSheet.set(stable.slice(y * 20, (y + 1) * 20), y * 40 + 20);
  }
  assert.deepEqual(validateMicroActionStability(
    { width: 40, height: 10, alpha: identicalSheet },
    { frames: [0, 1], columns: 2, frameWidth: 20, frameHeight: 10 },
  ), []);

  const shiftedSheet = identicalSheet.slice();
  for (let y = 0; y < 10; y += 1) {
    shiftedSheet.fill(0, y * 40 + 20, y * 40 + 40);
    for (let x = 8; x < 16; x += 1) shiftedSheet[y * 40 + 20 + x] = stable[y * 20 + (x - 2)];
  }
  assert.ok(validateMicroActionStability(
    { width: 40, height: 10, alpha: shiftedSheet },
    { frames: [0, 1], columns: 2, frameWidth: 20, frameHeight: 10 },
  ).some((failure) => failure.includes("质心")));
});

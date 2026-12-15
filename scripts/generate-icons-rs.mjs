#!/usr/bin/env node
/**
 * Icon pipeline for the Rust/GPUI packaging (Task 23).
 *
 * Port of the TS pipeline's outputs (scripts/generate-icons.mjs), zero-dependency:
 *   - assets/icons/tray/tray-{gray,green,orange,red}{,@2x}.png — 16/32 px tray
 *     glyphs with the same MR-icon geometry as the TS tray icons (crates/
 *     gitlabradar/src/tray.rs includes the @2x files by these exact names);
 *   - assets/icons/app.icns — built with `iconutil` (macOS only) from a
 *     generated 1024 px source kept at assets/icons/app-icon-1024.png.
 *
 * Shapes are rasterized from analytic signed-distance fields with supersampled
 * sampling, and encoded as PNGs with node:zlib — nothing to install, so the
 * bundle step never depends on node_modules.
 */
import { deflateSync } from 'node:zlib';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const ICONS_DIR = join(ROOT, 'assets', 'icons');
const TRAY_DIR = join(ICONS_DIR, 'tray');

// Same palette as scripts/generate-icons.mjs and the TS tray icons.
const COLORS = {
  gray: '#8e8e93',
  green: '#34c759',
  orange: '#ff9500',
  red: '#ff3b30',
};

/* ---------------- PNG encoding (8-bit RGBA, no dependencies) ---------------- */

const CRC_TABLE = (() => {
  const table = new Int32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c;
  }
  return table;
})();

function crc32(buf) {
  let c = -1;
  for (const byte of buf) c = CRC_TABLE[(c ^ byte) & 0xff] ^ (c >>> 8);
  return (c ^ -1) >>> 0;
}

function chunk(type, data) {
  const out = Buffer.alloc(12 + data.length);
  out.writeUInt32BE(data.length, 0);
  out.write(type, 4, 'ascii');
  data.copy(out, 8);
  out.writeUInt32BE(crc32(out.subarray(4, 8 + data.length)), 8 + data.length);
  return out;
}

/** Encodes straight-alpha RGBA pixels into a PNG buffer. */
function encodePng(width, height, rgba) {
  const signature = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // color type: truecolor + alpha
  const stride = width * 4 + 1;
  const raw = Buffer.alloc(stride * height);
  for (let y = 0; y < height; y++) {
    raw[y * stride] = 0; // filter type: none
    rgba.copy(raw, y * stride + 1, y * width * 4, (y + 1) * width * 4);
  }
  return Buffer.concat([
    signature,
    chunk('IHDR', ihdr),
    chunk('IDAT', deflateSync(raw, { level: 9 })),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}

/* ----------------------------- SDF primitives ----------------------------- */

const clamp01 = (v) => Math.max(0, Math.min(1, v));
const lerp = (a, b, t) => a + (b - a) * t;
const sdCircle = (px, py, cx, cy, r) => Math.hypot(px - cx, py - cy) - r;

function sdSegment(px, py, ax, ay, bx, by) {
  const abx = bx - ax;
  const aby = by - ay;
  const lengthSq = abx * abx + aby * aby;
  const t = lengthSq === 0 ? 0 : clamp01(((px - ax) * abx + (py - ay) * aby) / lengthSq);
  return Math.hypot(px - (ax + abx * t), py - (ay + aby * t));
}

function sdRoundRect(px, py, cx, cy, hw, hh, r) {
  const qx = Math.abs(px - cx) - hw + r;
  const qy = Math.abs(py - cy) - hh + r;
  return Math.min(Math.max(qx, qy), 0) + Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) - r;
}

function hexToRgb(hex) {
  const value = hex.replace('#', '');
  return [
    parseInt(value.slice(0, 2), 16),
    parseInt(value.slice(2, 4), 16),
    parseInt(value.slice(4, 6), 16),
  ];
}

/* ------------------------------ rasterization ----------------------------- */

/**
 * Renders `fn` (pixel-space point → [r, g, b, a≤1], already composited at that
 * point) into an RGBA buffer, box-filtered over `ss`×`ss` subsamples.
 */
function rasterize(size, fn, ss) {
  const rgba = Buffer.alloc(size * size * 4);
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      let r = 0;
      let g = 0;
      let b = 0;
      let a = 0;
      for (let sy = 0; sy < ss; sy++) {
        for (let sx = 0; sx < ss; sx++) {
          const [cr, cg, cb, ca] = fn(x + (sx + 0.5) / ss, y + (sy + 0.5) / ss);
          r += cr * ca;
          g += cg * ca;
          b += cb * ca;
          a += ca;
        }
      }
      if (a > 0) {
        const i = (y * size + x) * 4;
        rgba[i] = Math.round(r / a);
        rgba[i + 1] = Math.round(g / a);
        rgba[i + 2] = Math.round(b / a);
        rgba[i + 3] = Math.min(255, Math.round((a / (ss * ss)) * 255));
      }
    }
  }
  return rgba;
}

/**
 * Integer-ratio box-filter downscale with premultiplied alpha (prevents edge
 * halos when averaging straight-alpha pixels). `src` must be `sw`×`sw`.
 */
function downscaleArea(src, sw, size) {
  const factor = sw / size;
  if (!Number.isInteger(factor) || factor < 1) {
    throw new Error(`downscale ${sw}→${size} needs an integer ratio`);
  }
  const out = Buffer.alloc(size * size * 4);
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      let r = 0;
      let g = 0;
      let b = 0;
      let a = 0;
      for (let sy = 0; sy < factor; sy++) {
        for (let sx = 0; sx < factor; sx++) {
          const i = ((y * factor + sy) * sw + x * factor + sx) * 4;
          const alpha = src[i + 3] / 255;
          r += src[i] * alpha;
          g += src[i + 1] * alpha;
          b += src[i + 2] * alpha;
          a += alpha;
        }
      }
      const o = (y * size + x) * 4;
      if (a > 0) {
        out[o] = Math.round(r / a);
        out[o + 1] = Math.round(g / a);
        out[o + 2] = Math.round(b / a);
        out[o + 3] = Math.round((a / (factor * factor)) * 255);
      }
    }
  }
  return out;
}

/* ------------------------------- tray glyphs ------------------------------ */

// MR-icon geometry in a 16-unit space, lifted verbatim from
// scripts/generate-icons.mjs (two heads, one fork, merge lines between).
const GLYPH_DOTS = [
  [4, 4],
  [12, 4],
  [8, 12.5],
];
const GLYPH_SEGMENTS = [
  [4, 6.2, 4, 8],
  [12, 6.2, 12, 8],
  [4, 8, 8, 10.3],
  [12, 8, 8, 10.3],
];
const GLYPH_DOT_R = 2.2;
const GLYPH_STROKE = 1.8;

/** Signed distance to the MR glyph (single color — dots and strokes merge). */
function glyphSdf(px, py) {
  let d = Infinity;
  for (const [cx, cy] of GLYPH_DOTS) d = Math.min(d, sdCircle(px, py, cx, cy, GLYPH_DOT_R));
  for (const [ax, ay, bx, by] of GLYPH_SEGMENTS) {
    d = Math.min(d, sdSegment(px, py, ax, ay, bx, by) - GLYPH_STROKE / 2);
  }
  return d;
}

/**
 * `scale` = pixels per unit: the glyph's distances live in the 16-unit
 * frame, but the 1px AA feather must be measured in real pixels.
 */
function traySampler(color, scale) {
  const [r, g, b] = hexToRgb(color);
  return (x, y) => [r, g, b, clamp01(0.5 - glyphSdf(x / scale, y / scale) * scale)];
}

function generateTrayIcons() {
  mkdirSync(TRAY_DIR, { recursive: true });
  for (const [name, color] of Object.entries(COLORS)) {
    for (const [suffix, size] of [
      ['', 16],
      ['@2x', 32],
    ]) {
      const out = join(TRAY_DIR, `tray-${name}${suffix}.png`);
      const scale = size / 16;
      writeFileSync(out, encodePng(size, size, rasterize(size, traySampler(color, scale), 4)));
      console.log(`Generated: ${out} (${size}x${size})`);
    }
  }
}

/* -------------------------------- app icon -------------------------------- */

const APP_SIZE = 1024;
const TILE_MARGIN = 100; // Big Sur-style inset — the tile is 824 px of 1024.
const TILE_RADIUS = 186;
const GLYPH_SCALE = 52; // glyph spans ~12.4 units wide → ~645 px
const GLYPH_CENTER = [8, 8.25]; // bbox center of the glyph in unit space

function appIconSampler() {
  const tileTop = hexToRgb('#3d4453');
  const tileBottom = hexToRgb('#20242d');
  const lineColor = hexToRgb('#eef1f6');
  const dotColor = hexToRgb('#34c759');
  const half = APP_SIZE / 2;
  const tileHw = half - TILE_MARGIN;

  return (x, y) => {
    const d = sdRoundRect(x, y, half, half, tileHw, tileHw, TILE_RADIUS);
    const tileCov = clamp01(0.5 - d);
    if (tileCov === 0) return [0, 0, 0, 0];

    // Vertical graphite gradient with a faint sheen near the top edge.
    const t = clamp01((y - TILE_MARGIN) / (2 * tileHw));
    const sheen = 0.06 * (1 - t) * (1 - t);
    let r = lerp(tileTop[0], tileBottom[0], t) + sheen * 255;
    let g = lerp(tileTop[1], tileBottom[1], t) + sheen * 255;
    let b = lerp(tileTop[2], tileBottom[2], t) + sheen * 255;

    const gx = GLYPH_CENTER[0] + (x - half) / GLYPH_SCALE;
    const gy = GLYPH_CENTER[1] + (y - half) / GLYPH_SCALE;

    // Soft contact shadow under the glyph for depth (feather in pixels).
    const shadowCov = clamp01(0.5 - glyphSdf(gx, gy + 6 / GLYPH_SCALE) * GLYPH_SCALE) * 0.35;
    r *= 1 - shadowCov;
    g *= 1 - shadowCov;
    b *= 1 - shadowCov;

    // Glyph on top: white merge lines, green status dots.
    let dDot = Infinity;
    for (const [cx, cy] of GLYPH_DOTS) dDot = Math.min(dDot, sdCircle(gx, gy, cx, cy, GLYPH_DOT_R));
    let dLine = Infinity;
    for (const [ax, ay, bx, by] of GLYPH_SEGMENTS) {
      dLine = Math.min(dLine, sdSegment(gx, gy, ax, ay, bx, by) - GLYPH_STROKE / 2);
    }
    const glyphCov = clamp01(0.5 - Math.min(dDot, dLine) * GLYPH_SCALE);
    const [gr, gg, gb] = dDot < dLine ? dotColor : lineColor;
    r = lerp(r, gr, glyphCov);
    g = lerp(g, gg, glyphCov);
    b = lerp(b, gb, glyphCov);

    return [r, g, b, tileCov];
  };
}

function generateAppIcns() {
  if (process.platform !== 'darwin') {
    console.log('Skipping app.icns (iconutil is macOS-only)');
    return;
  }

  const source = rasterize(APP_SIZE, appIconSampler(), 1);
  const sourcePath = join(ICONS_DIR, 'app-icon-1024.png');
  writeFileSync(sourcePath, encodePng(APP_SIZE, APP_SIZE, source));
  console.log(`Generated: ${sourcePath} (${APP_SIZE}x${APP_SIZE})`);

  const sizes = [
    ['icon_16x16.png', 16],
    ['icon_16x16@2x.png', 32],
    ['icon_32x32.png', 32],
    ['icon_32x32@2x.png', 64],
    ['icon_128x128.png', 128],
    ['icon_128x128@2x.png', 256],
    ['icon_256x256.png', 256],
    ['icon_256x256@2x.png', 512],
    ['icon_512x512.png', 512],
    ['icon_512x512@2x.png', 1024],
  ];

  const iconset = join(mkdtempSync(join(tmpdir(), 'gitlabradar-icons-')), 'app.iconset');
  mkdirSync(iconset, { recursive: true });
  try {
    for (const [name, size] of sizes) {
      const pixels = size === APP_SIZE ? source : downscaleArea(source, APP_SIZE, size);
      writeFileSync(join(iconset, name), encodePng(size, size, pixels));
    }
    execFileSync('iconutil', ['-c', 'icns', iconset, '-o', join(ICONS_DIR, 'app.icns')]);
    console.log(`Generated: ${join(ICONS_DIR, 'app.icns')}`);
  } finally {
    rmSync(dirname(iconset), { recursive: true, force: true });
  }
}

generateTrayIcons();
generateAppIcns();
console.log('All icons generated!');

import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';

// Pure-Node crisp RGBA PNG, multi-size ICO, and Microsoft Store MSIX asset generator
// (zero external npm dependencies — uses built-in zlib only).
const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, '..');
const iconsDir = path.join(rootDir, 'icons');
const appxDir = path.join(rootDir, 'build-resources', 'appx');
fs.mkdirSync(iconsDir, { recursive: true });
fs.mkdirSync(appxDir, { recursive: true });

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c ^= buf[i];
    for (let k = 0; k < 8; k++) {
      c = (c >>> 1) ^ (0xedb88320 & -(c & 1));
    }
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const t = Buffer.from(type, 'ascii');
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([t, data])), 0);
  return Buffer.concat([len, t, data, crcBuf]);
}

function encodePng(width, height, rgbaPixels) {
  const stride = width * 4;
  const raw = Buffer.alloc(height * (stride + 1));
  for (let y = 0; y < height; y++) {
    const rowOut = y * (stride + 1);
    raw[rowOut] = 0;
    rgbaPixels.copy(raw, rowOut + 1, y * stride, (y + 1) * stride);
  }
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  const idat = zlib.deflateSync(raw, { level: 9 });
  return Buffer.concat([
    sig,
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', idat),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
}

// Crisp Windows 11 telemetry pulse waveform points (normalized 0..1)
const WAVE_POINTS = [
  [0.14, 0.60],
  [0.26, 0.60],
  [0.34, 0.42],
  [0.43, 0.72],
  [0.52, 0.23],
  [0.61, 0.65],
  [0.69, 0.46],
  [0.77, 0.56],
  [0.86, 0.56],
];

function distToSeg(px, py, x1, y1, x2, y2) {
  const dx = x2 - x1;
  const dy = y2 - y1;
  const len2 = dx * dx + dy * dy;
  if (len2 <= 1e-6) return Math.hypot(px - x1, py - y1);
  const t = Math.max(0, Math.min(1, ((px - x1) * dx + (py - y1) * dy) / len2));
  return Math.hypot(px - (x1 + t * dx), py - (y1 + t * dy));
}

function waveDistance(nx, ny) {
  let d = 10;
  for (let i = 0; i < WAVE_POINTS.length - 1; i++) {
    const [x1, y1] = WAVE_POINTS[i];
    const [x2, y2] = WAVE_POINTS[i + 1];
    d = Math.min(d, distToSeg(nx, ny, x1, y1, x2, y2));
  }
  return d;
}

function waveYAt(nx) {
  if (nx <= WAVE_POINTS[0][0]) return WAVE_POINTS[0][1];
  for (let i = 0; i < WAVE_POINTS.length - 1; i++) {
    const [x1, y1] = WAVE_POINTS[i];
    const [x2, y2] = WAVE_POINTS[i + 1];
    if (nx >= x1 && nx <= x2) {
      const t = (nx - x1) / Math.max(1e-6, x2 - x1);
      return y1 + (y2 - y1) * t;
    }
  }
  return WAVE_POINTS[WAVE_POINTS.length - 1][1];
}

function roundedBoxSdf(px, py, cx, cy, halfW, halfH, r) {
  const qx = Math.abs(px - cx) - halfW + r;
  const qy = Math.abs(py - cy) - halfH + r;
  return Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - r;
}

function renderPixels(width, height = width, options = {}) {
  const {
    monochrome = false,
    background = null,
    padding = 0,
  } = options;

  const pixels = Buffer.alloc(width * height * 4);
  const minDim = Math.min(width, height);
  const iconSize = Math.max(1, minDim * (1 - padding * 2));
  const offsetX = (width - iconSize) / 2;
  const offsetY = (height - iconSize) / 2;
  const aa = 1.1 / iconSize;

  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const idx = (y * width + x) * 4;
      const nx = (x + 0.5 - offsetX) / iconSize;
      const ny = (y + 0.5 - offsetY) / iconSize;

      let r = background ? background[0] : 0;
      let g = background ? background[1] : 0;
      let b = background ? background[2] : 0;
      let a = background ? background[3] : 0;

      if (monochrome) {
        if (nx >= 0 && nx <= 1 && ny >= 0 && ny <= 1) {
          const d = waveDistance(nx, ny);
          const strokeAlpha = Math.max(0, Math.min(1, (0.055 - d) / Math.max(aa, 0.015)));
          if (strokeAlpha > 0) {
            r = 255;
            g = 255;
            b = 255;
            a = Math.round(strokeAlpha * 255);
          }
        }
      } else {
        const sdf = roundedBoxSdf(nx, ny, 0.5, 0.5, 0.48, 0.48, 0.22);
        const badgeAlpha = Math.max(0, Math.min(1, 0.5 - sdf / Math.max(aa, 0.008)));

        if (badgeAlpha > 0) {
          // Deep Windows 11 slate-navy gradient with steel-blue glow
          let br = 13 + (24 - 13) * nx + (12 - 13) * ny;
          let bg = 24 + (54 - 24) * (1 - ny * 0.6) + (28 - 24) * nx;
          let bb = 42 + (88 - 42) * (1 - ny * 0.45) + (18 * nx);

          // Subtle telemetry gridlines inside the badge
          if (nx > 0.14 && nx < 0.86 && ny > 0.18 && ny < 0.82) {
            const gx = Math.min(Math.abs(((nx - 0.14) / 0.18) - Math.round((nx - 0.14) / 0.18)), 1) * 0.18;
            const gy = Math.min(Math.abs(((ny - 0.18) / 0.16) - Math.round((ny - 0.18) / 0.16)), 1) * 0.16;
            if (gx < 0.008 || gy < 0.008) {
              br += 16;
              bg += 28;
              bb += 42;
            }
          }

          // Translucent area fill underneath the pulse waveform
          if (nx >= 0.14 && nx <= 0.86 && ny <= 0.78) {
            const wy = waveYAt(nx);
            if (ny >= wy) {
              const fade = Math.max(0, 1 - (ny - wy) / 0.46) * 0.34;
              br = br * (1 - fade) + 14 * fade;
              bg = bg * (1 - fade) + 165 * fade;
              bb = bb * (1 - fade) + 233 * fade;
            }
          }

          // Crisp anti-aliased cyan-to-sky waveform glow + core
          const wd = waveDistance(nx, ny);
          const glow = Math.max(0, Math.min(1, (0.095 - wd) / 0.085)) * 0.38;
          if (glow > 0) {
            br = br * (1 - glow) + 56 * glow;
            bg = bg * (1 - glow) + 189 * glow;
            bb = bb * (1 - glow) + 248 * glow;
          }

          const lineHalf = iconSize <= 28 ? 0.052 : 0.036;
          const lineAlpha = Math.max(0, Math.min(1, (lineHalf - wd) / Math.max(aa, 0.012)));
          if (lineAlpha > 0) {
            // Luminous cyan-white core gradient
            const lr = 56 + 150 * Math.pow(nx, 0.8) * 0.35;
            const lg = 205 + 42 * (1 - ny);
            const lb = 255;
            br = br * (1 - lineAlpha) + lr * lineAlpha;
            bg = bg * (1 - lineAlpha) + lg * lineAlpha;
            bb = bb * (1 - lineAlpha) + lb * lineAlpha;
          }

          // Crisp subtle inner edge highlight on badge rim
          if (sdf > -0.025 && sdf < 0.005) {
            const rim = (1 - ny * 0.5) * 0.32;
            br = br * (1 - rim) + 130 * rim;
            bg = bg * (1 - rim) + 195 * rim;
            bb = bb * (1 - rim) + 245 * rim;
          }

          const baseA = a / 255;
          const outA = badgeAlpha + baseA * (1 - badgeAlpha);
          if (outA > 0) {
            r = Math.round((br * badgeAlpha + r * baseA * (1 - badgeAlpha)) / outA);
            g = Math.round((bg * badgeAlpha + g * baseA * (1 - badgeAlpha)) / outA);
            b = Math.round((bb * badgeAlpha + b * baseA * (1 - badgeAlpha)) / outA);
            a = Math.round(outA * 255);
          }
        }
      }

      pixels[idx] = Math.max(0, Math.min(255, r));
      pixels[idx + 1] = Math.max(0, Math.min(255, g));
      pixels[idx + 2] = Math.max(0, Math.min(255, b));
      pixels[idx + 3] = Math.max(0, Math.min(255, a));
    }
  }

  return pixels;
}

function createIconPng(width, height = width, options = {}) {
  return encodePng(width, height, renderPixels(width, height, options));
}

function createMultiSizeIco(sizes) {
  const images = sizes.map((sz) => ({
    size: sz,
    png: createIconPng(sz, sz),
  }));

  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0); // reserved
  header.writeUInt16LE(1, 2); // icon type
  header.writeUInt16LE(images.length, 4);

  const dirEntries = [];
  let offset = 6 + images.length * 16;
  for (const img of images) {
    const entry = Buffer.alloc(16);
    entry[0] = img.size >= 256 ? 0 : img.size;
    entry[1] = img.size >= 256 ? 0 : img.size;
    entry[2] = 0;
    entry[3] = 0;
    entry.writeUInt16LE(1, 4); // planes
    entry.writeUInt16LE(32, 6); // bpp
    entry.writeUInt32LE(img.png.length, 8);
    entry.writeUInt32LE(offset, 12);
    dirEntries.push(entry);
    offset += img.png.length;
  }

  return Buffer.concat([header, ...dirEntries, ...images.map((i) => i.png)]);
}

// 1. Committed desktop icons
fs.writeFileSync(path.join(iconsDir, 'icon.png'), createIconPng(512, 512));
fs.writeFileSync(path.join(iconsDir, 'tray.png'), createIconPng(32, 32));
fs.writeFileSync(path.join(iconsDir, 'icon_32x32.rgba'), renderPixels(32, 32));
fs.writeFileSync(
  path.join(iconsDir, 'icon.ico'),
  createMultiSizeIco([16, 24, 32, 48, 64, 128, 256]),
);

// 2. Microsoft Store MSIX visual assets (build-resources/appx/)
const slateBg = [13, 24, 42, 255]; // #0D182A
const msixAssets = [
  ['StoreLogo.png', createIconPng(50, 50)],
  ['StoreLogo.scale-200.png', createIconPng(100, 100)],
  ['Square44x44Logo.png', createIconPng(44, 44)],
  ['Square44x44Logo.targetsize-24_altform-unplated.png', createIconPng(24, 24)],
  ['Square44x44Logo.targetsize-48_altform-unplated.png', createIconPng(48, 48)],
  ['Square150x150Logo.png', createIconPng(150, 150, { background: slateBg, padding: 0.14 })],
  ['Wide310x150Logo.png', createIconPng(310, 150, { background: slateBg, padding: 0.14 })],
  ['SmallTile.png', createIconPng(71, 71, { background: slateBg, padding: 0.12 })],
  ['LargeTile.png', createIconPng(310, 310, { background: slateBg, padding: 0.18 })],
  ['BadgeLogo.png', createIconPng(24, 24, { monochrome: true, padding: 0.08 })],
  ['SplashScreen.png', createIconPng(620, 300, { background: slateBg, padding: 0.16 })],
];

for (const [name, buf] of msixAssets) {
  fs.writeFileSync(path.join(appxDir, name), buf);
}

console.log('Generated WinPerfWidget icons (icons/) & Microsoft Store MSIX assets (build-resources/appx/).');

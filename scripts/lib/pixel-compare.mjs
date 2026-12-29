// Zero-dependency PNG decode/encode and pixel comparison for probe
// screenshots. Only 8-bit non-interlaced truecolor PNGs are accepted: opaque
// RGB (color type 2) or RGBA (color type 6), which is what the probe capture
// and baseline images use. No I/O happens here.

import { deflateSync, inflateSync } from 'node:zlib';

const SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(bytes) {
  let c = 0xffffffff;
  for (let index = 0; index < bytes.length; index += 1) {
    c = CRC_TABLE[(c ^ bytes[index]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function paeth(left, up, upperLeft) {
  const estimate = left + up - upperLeft;
  const fromLeft = Math.abs(estimate - left);
  const fromUp = Math.abs(estimate - up);
  const fromUpperLeft = Math.abs(estimate - upperLeft);
  if (fromLeft <= fromUp && fromLeft <= fromUpperLeft) return left;
  if (fromUp <= fromUpperLeft) return up;
  return upperLeft;
}

/**
 * Decode a PNG buffer into `{ width, height, data }` with RGBA bytes.
 * Throws on unsupported or corrupt input.
 */
export function decodePng(buffer) {
  if (!Buffer.isBuffer(buffer) || buffer.length < 8 || !buffer.subarray(0, 8).equals(SIGNATURE)) {
    throw new Error('not a PNG file');
  }
  let offset = 8;
  let header = null;
  const idat = [];
  while (offset + 8 <= buffer.length) {
    const length = buffer.readUInt32BE(offset);
    const type = buffer.toString('ascii', offset + 4, offset + 8);
    const start = offset + 8;
    const end = start + length;
    if (end + 4 > buffer.length) throw new Error('truncated PNG chunk');
    const body = buffer.subarray(start, end);
    const expectedCrc = buffer.readUInt32BE(end);
    if (crc32(buffer.subarray(offset + 4, end)) !== expectedCrc) {
      throw new Error(`corrupt PNG chunk ${type}`);
    }
    if (type === 'IHDR') {
      if (length !== 13) throw new Error('invalid PNG header');
      header = {
        width: body.readUInt32BE(0),
        height: body.readUInt32BE(4),
        bitDepth: body[8],
        colorType: body[9],
        compression: body[10],
        filter: body[11],
        interlace: body[12],
      };
    } else if (type === 'IDAT') {
      idat.push(body);
    } else if (type === 'IEND') {
      break;
    }
    offset = end + 4;
  }
  if (!header) throw new Error('PNG has no IHDR chunk');
  if (header.width === 0 || header.height === 0) throw new Error('PNG has an empty image');
  if (header.bitDepth !== 8 || header.compression !== 0 || header.filter !== 0 || header.interlace !== 0) {
    throw new Error('only 8-bit non-interlaced PNG images are supported');
  }
  if (header.colorType !== 2 && header.colorType !== 6) {
    throw new Error(`unsupported PNG color type ${header.colorType}`);
  }
  if (idat.length === 0) throw new Error('PNG has no image data');
  const channels = header.colorType === 6 ? 4 : 3;
  const { width, height } = header;
  const stride = width * channels;
  const raw = inflateSync(Buffer.concat(idat));
  if (raw.length !== height * (stride + 1)) {
    throw new Error('PNG image data has an unexpected length');
  }
  const pixels = new Uint8Array(height * stride);
  for (let y = 0; y < height; y += 1) {
    const filter = raw[y * (stride + 1)];
    const source = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1));
    const row = y * stride;
    for (let x = 0; x < stride; x += 1) {
      const left = x >= channels ? pixels[row + x - channels] : 0;
      const up = y > 0 ? pixels[row - stride + x] : 0;
      const upperLeft = y > 0 && x >= channels ? pixels[row - stride + x - channels] : 0;
      let value = source[x];
      if (filter === 0) {
        // No filter.
      } else if (filter === 1) {
        value = (value + left) & 0xff;
      } else if (filter === 2) {
        value = (value + up) & 0xff;
      } else if (filter === 3) {
        value = (value + ((left + up) >> 1)) & 0xff;
      } else if (filter === 4) {
        value = (value + paeth(left, up, upperLeft)) & 0xff;
      } else {
        throw new Error(`unsupported PNG filter ${filter}`);
      }
      pixels[row + x] = value;
    }
  }
  if (channels === 4) return { width, height, data: pixels };
  const rgba = new Uint8Array(width * height * 4);
  for (let index = 0; index < width * height; index += 1) {
    rgba[index * 4] = pixels[index * 3];
    rgba[index * 4 + 1] = pixels[index * 3 + 1];
    rgba[index * 4 + 2] = pixels[index * 3 + 2];
    rgba[index * 4 + 3] = 255;
  }
  return { width, height, data: rgba };
}

function chunk(type, data) {
  const length = Buffer.alloc(4);
  length.writeUInt32BE(data.length, 0);
  const body = Buffer.concat([Buffer.from(type, 'ascii'), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body), 0);
  return Buffer.concat([length, body, crc]);
}

/**
 * Encode `{ width, height, data }` RGBA bytes into a PNG buffer.
 * The output uses filter 0 on every scanline.
 */
export function encodePng({ width, height, data }) {
  if (!Number.isInteger(width) || !Number.isInteger(height) || width <= 0 || height <= 0) {
    throw new Error('PNG dimensions must be positive integers');
  }
  if (data.length !== width * height * 4) throw new Error('RGBA data length does not match the dimensions');
  const stride = width * 4;
  const raw = Buffer.alloc(height * (stride + 1));
  for (let y = 0; y < height; y += 1) {
    raw[y * (stride + 1)] = 0;
    Buffer.from(data.buffer, data.byteOffset + y * stride, stride).copy(raw, y * (stride + 1) + 1);
  }
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header[8] = 8;
  header[9] = 6;
  header[10] = 0;
  header[11] = 0;
  header[12] = 0;
  return Buffer.concat([
    SIGNATURE,
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(raw)),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}

/**
 * Compares two RGBA images. Pixels whose channel delta exceeds `tolerance`
 * count as differing; the images match when at most `maxDiffPixels` differ.
 */
export function compareImages(left, right, options = {}) {
  const tolerance = options.tolerance ?? 0;
  const maxDiffPixels = options.maxDiffPixels ?? 0;
  if (!Number.isInteger(tolerance) || tolerance < 0 || tolerance > 255) {
    throw new Error('tolerance must be an integer from 0 to 255');
  }
  if (!Number.isInteger(maxDiffPixels) || maxDiffPixels < 0) {
    throw new Error('maxDiffPixels must be a non-negative integer');
  }
  const result = {
    sameSize: left.width === right.width && left.height === right.height,
    left: { width: left.width, height: left.height },
    right: { width: right.width, height: right.height },
    totalPixels: Math.min(left.width * left.height, right.width * right.height),
    diffPixels: 0,
    maxChannelDelta: 0,
    ratio: 0,
    withinTolerance: false,
  };
  if (!result.sameSize) {
    result.maxChannelDelta = 255;
    result.ratio = 1;
    return result;
  }
  const total = left.width * left.height;
  for (let index = 0; index < total; index += 1) {
    let differs = false;
    for (let channel = 0; channel < 4; channel += 1) {
      const delta = Math.abs(left.data[index * 4 + channel] - right.data[index * 4 + channel]);
      if (delta > result.maxChannelDelta) result.maxChannelDelta = delta;
      if (delta > tolerance) differs = true;
    }
    if (differs) result.diffPixels += 1;
  }
  result.ratio = total === 0 ? 0 : result.diffPixels / total;
  result.withinTolerance = result.diffPixels <= maxDiffPixels;
  return result;
}

/**
 * Builds a visual diff of two same-sized images: differing pixels turn red,
 * matching pixels are dimmed. Returns null when the sizes differ.
 */
export function diffImage(left, right, tolerance = 0) {
  if (left.width !== right.width || left.height !== right.height) return null;
  const data = new Uint8Array(left.width * left.height * 4);
  for (let index = 0; index < left.width * left.height; index += 1) {
    let differs = false;
    for (let channel = 0; channel < 4; channel += 1) {
      if (Math.abs(left.data[index * 4 + channel] - right.data[index * 4 + channel]) > tolerance) differs = true;
    }
    if (differs) {
      data[index * 4] = 255;
      data[index * 4 + 1] = 0;
      data[index * 4 + 2] = 0;
      data[index * 4 + 3] = 255;
    } else {
      data[index * 4] = Math.round(left.data[index * 4] * 0.35);
      data[index * 4 + 1] = Math.round(left.data[index * 4 + 1] * 0.35);
      data[index * 4 + 2] = Math.round(left.data[index * 4 + 2] * 0.35);
      data[index * 4 + 3] = 255;
    }
  }
  return { width: left.width, height: left.height, data };
}
/**
 * Zero-dependency ISO/IEC 18004 QR Code encoder (Byte mode, ECC L/M, versions 1..10).
 */

/** @typedef {'L' | 'M'} QrEccLevel */

/**
 * @typedef {Object} QrMatrix
 * @property {number} version
 * @property {number} size
 * @property {Uint8Array} modules
 */

/**
 * @typedef {{
 *   totalDataCw: number;
 *   ecPerBlock: number;
 *   g1Blocks: number;
 *   g1DataCw: number;
 *   g2Blocks: number;
 *   g2DataCw: number;
 * }} EccSpec
 */

/** Alignment pattern center coordinates for versions 1..10 (index 0 unused). */
const ALIGNMENT_CENTERS = Object.freeze([
  [],
  [],
  [6, 18],
  [6, 22],
  [6, 26],
  [6, 30],
  [6, 34],
  [6, 22, 38],
  [6, 24, 42],
  [6, 26, 46],
  [6, 28, 50],
]);

/**
 * ISO/IEC 18004 Table 9 Reed-Solomon block layouts for versions 1..10.
 * @type {Record<QrEccLevel, ReadonlyArray<EccSpec | null>>}
 */
const ECC_SPECS = Object.freeze({
  L: [
    null,
    { totalDataCw: 19, ecPerBlock: 7, g1Blocks: 1, g1DataCw: 19, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 34, ecPerBlock: 10, g1Blocks: 1, g1DataCw: 34, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 55, ecPerBlock: 15, g1Blocks: 1, g1DataCw: 55, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 80, ecPerBlock: 20, g1Blocks: 1, g1DataCw: 80, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 108, ecPerBlock: 26, g1Blocks: 1, g1DataCw: 108, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 136, ecPerBlock: 18, g1Blocks: 2, g1DataCw: 68, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 156, ecPerBlock: 20, g1Blocks: 2, g1DataCw: 78, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 194, ecPerBlock: 24, g1Blocks: 2, g1DataCw: 97, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 232, ecPerBlock: 30, g1Blocks: 2, g1DataCw: 116, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 274, ecPerBlock: 18, g1Blocks: 2, g1DataCw: 68, g2Blocks: 2, g2DataCw: 69 },
  ],
  M: [
    null,
    { totalDataCw: 16, ecPerBlock: 10, g1Blocks: 1, g1DataCw: 16, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 28, ecPerBlock: 16, g1Blocks: 1, g1DataCw: 28, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 44, ecPerBlock: 26, g1Blocks: 1, g1DataCw: 44, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 64, ecPerBlock: 18, g1Blocks: 2, g1DataCw: 32, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 86, ecPerBlock: 24, g1Blocks: 2, g1DataCw: 43, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 108, ecPerBlock: 16, g1Blocks: 4, g1DataCw: 27, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 124, ecPerBlock: 18, g1Blocks: 4, g1DataCw: 31, g2Blocks: 0, g2DataCw: 0 },
    { totalDataCw: 154, ecPerBlock: 22, g1Blocks: 2, g1DataCw: 38, g2Blocks: 2, g2DataCw: 39 },
    { totalDataCw: 182, ecPerBlock: 22, g1Blocks: 3, g1DataCw: 36, g2Blocks: 2, g2DataCw: 37 },
    { totalDataCw: 216, ecPerBlock: 26, g1Blocks: 4, g1DataCw: 43, g2Blocks: 1, g2DataCw: 44 },
  ],
});

/** Format indicator bits per ECC level (ISO/IEC 18004 Table 12). */
const ECC_FORMAT_BITS = Object.freeze({
  L: 1,
  M: 0,
});

const MAX_VERSION = 10;
const utf8Encoder = new TextEncoder();

/**
 * GF(256) multiplication modulo x^8 + x^4 + x^3 + x^2 + 1 (0x11D).
 * @param {number} x
 * @param {number} y
 */
function gfMul(x, y) {
  let z = 0;
  for (let i = 7; i >= 0; i -= 1) {
    z = (z << 1) ^ ((z >>> 7) * 0x11d);
    z ^= ((y >>> i) & 1) * x;
  }
  return z;
}

/**
 * Compute Reed-Solomon generator polynomial coefficients of degree `degree` (highest omitted).
 * @param {number} degree
 */
function rsComputeDivisor(degree) {
  const result = new Uint8Array(degree);
  result[degree - 1] = 1;
  let root = 1;
  for (let i = 0; i < degree; i += 1) {
    for (let j = 0; j < degree; j += 1) {
      result[j] = gfMul(result[j], root);
      if (j + 1 < degree) {
        result[j] ^= result[j + 1];
      }
    }
    root = gfMul(root, 0x02);
  }
  return result;
}

/**
 * Compute Reed-Solomon remainder bytes for `data` with divisor polynomial `divisor`.
 * @param {Uint8Array} data
 * @param {Uint8Array} divisor
 */
function rsComputeRemainder(data, divisor) {
  const result = new Uint8Array(divisor.length);
  for (const b of data) {
    const factor = b ^ result[0];
    result.copyWithin(0, 1);
    result[result.length - 1] = 0;
    for (let i = 0; i < divisor.length; i += 1) {
      result[i] ^= gfMul(divisor[i], factor);
    }
  }
  return result;
}

/**
 * Compute 15-bit masked BCH(15, 5) format information word.
 * @param {QrEccLevel} ecc
 * @param {number} mask
 */
export function computeFormatInfo(ecc, mask) {
  const data = (ECC_FORMAT_BITS[ecc] << 3) | mask;
  let rem = data;
  for (let i = 0; i < 10; i += 1) {
    rem = (rem << 1) ^ ((rem >>> 9) * 0x537);
  }
  return ((data << 10) | rem) ^ 0x5412;
}

/**
 * Compute 18-bit BCH(18, 6) version information word (versions >= 7).
 * @param {number} version
 */
export function computeVersionInfo(version) {
  let rem = version;
  for (let i = 0; i < 12; i += 1) {
    rem = (rem << 1) ^ ((rem >>> 11) * 0x1f25);
  }
  return (version << 12) | rem;
}

/**
 * Choose the smallest QR version (1..10) that fits `byteLength` bytes in Byte mode.
 * @param {number} byteLength
 * @param {QrEccLevel} ecc
 */
export function selectQrVersion(byteLength, ecc) {
  const specs = ECC_SPECS[ecc];
  for (let v = 1; v <= MAX_VERSION; v += 1) {
    const spec = specs[v];
    if (!spec) continue;
    const countBits = v <= 9 ? 8 : 16;
    const neededBits = 4 + countBits + byteLength * 8;
    if (neededBits <= spec.totalDataCw * 8) {
      return v;
    }
  }
  throw new RangeError(
    `QR payload too large (${byteLength} bytes) for versions 1..${MAX_VERSION} ECC ${ecc}`,
  );
}

/**
 * @param {number[]} bits
 * @param {number} value
 * @param {number} length
 */
function appendBits(bits, value, length) {
  for (let i = length - 1; i >= 0; i -= 1) {
    bits.push((value >>> i) & 1);
  }
}

/**
 * Encode raw UTF-8 bytes into padded data codewords for `(version, ecc)`.
 * @param {Uint8Array} bytes
 * @param {number} version
 * @param {EccSpec} spec
 */
function encodeDataCodewords(bytes, version, spec) {
  /** @type {number[]} */
  const bits = [];
  const countBits = version <= 9 ? 8 : 16;
  appendBits(bits, 0b0100, 4); // Byte mode indicator
  appendBits(bits, bytes.length, countBits);
  for (const b of bytes) {
    appendBits(bits, b, 8);
  }

  const dataCapacityBits = spec.totalDataCw * 8;
  const termLen = Math.min(4, dataCapacityBits - bits.length);
  appendBits(bits, 0, termLen);

  // Pad to byte boundary
  const padToByte = (8 - (bits.length % 8)) % 8;
  appendBits(bits, 0, padToByte);

  // Fill remaining capacity with alternating 0xEC, 0x11 pad codewords
  const codewords = new Uint8Array(spec.totalDataCw);
  const dataByteCount = bits.length / 8;
  for (let i = 0; i < dataByteCount; i += 1) {
    let val = 0;
    for (let j = 0; j < 8; j += 1) {
      val = (val << 1) | bits[i * 8 + j];
    }
    codewords[i] = val;
  }
  for (let i = dataByteCount; i < spec.totalDataCw; i += 1) {
    codewords[i] = (i - dataByteCount) % 2 === 0 ? 0xec : 0x11;
  }
  return codewords;
}

/**
 * Split data codewords into RS blocks, append EC codewords, and interleave.
 * @param {Uint8Array} data
 * @param {EccSpec} spec
 */
function addEccAndInterleave(data, spec) {
  const numBlocks = spec.g1Blocks + spec.g2Blocks;
  const maxDataLen = spec.g2Blocks > 0 ? spec.g2DataCw : spec.g1DataCw;
  const divisor = rsComputeDivisor(spec.ecPerBlock);

  /** @type {Uint8Array[]} */
  const dataBlocks = [];
  /** @type {Uint8Array[]} */
  const eccBlocks = [];
  let offset = 0;
  for (let i = 0; i < numBlocks; i += 1) {
    const len = i < spec.g1Blocks ? spec.g1DataCw : spec.g2DataCw;
    const blk = data.subarray(offset, offset + len);
    offset += len;
    dataBlocks.push(blk);
    eccBlocks.push(rsComputeRemainder(blk, divisor));
  }

  const totalBytes = spec.totalDataCw + numBlocks * spec.ecPerBlock;
  const out = new Uint8Array(totalBytes);
  let pos = 0;

  for (let i = 0; i < maxDataLen; i += 1) {
    for (let b = 0; b < numBlocks; b += 1) {
      if (i < dataBlocks[b].length) {
        out[pos] = dataBlocks[b][i];
        pos += 1;
      }
    }
  }
  for (let i = 0; i < spec.ecPerBlock; i += 1) {
    for (let b = 0; b < numBlocks; b += 1) {
      out[pos] = eccBlocks[b][i];
      pos += 1;
    }
  }
  return out;
}

/**
 * @param {number} version
 * @param {number} size
 * @param {Uint8Array} modules
 * @param {Uint8Array} isFunction
 */
function drawFunctionPatterns(version, size, modules, isFunction) {
  /**
   * @param {number} col
   * @param {number} row
   * @param {boolean} dark
   */
  const setFn = (col, row, dark) => {
    const idx = row * size + col;
    modules[idx] = dark ? 1 : 0;
    isFunction[idx] = 1;
  };

  // Timing patterns
  for (let i = 0; i < size; i += 1) {
    setFn(6, i, i % 2 === 0);
    setFn(i, 6, i % 2 === 0);
  }

  // Finder patterns + separators
  /**
   * @param {number} cx
   * @param {number} cy
   */
  const drawFinder = (cx, cy) => {
    for (let dy = -4; dy <= 4; dy += 1) {
      for (let dx = -4; dx <= 4; dx += 1) {
        const x = cx + dx;
        const y = cy + dy;
        if (x < 0 || x >= size || y < 0 || y >= size) continue;
        const dist = Math.max(Math.abs(dx), Math.abs(dy));
        setFn(x, y, dist !== 2 && dist !== 4);
      }
    }
  };
  drawFinder(3, 3);
  drawFinder(size - 4, 3);
  drawFinder(3, size - 4);

  // Alignment patterns
  const centers = ALIGNMENT_CENTERS[version] ?? [];
  for (let i = 0; i < centers.length; i += 1) {
    for (let j = 0; j < centers.length; j += 1) {
      // Skip corners occupied by finder patterns
      if (
        (i === 0 && j === 0) ||
        (i === 0 && j === centers.length - 1) ||
        (i === centers.length - 1 && j === 0)
      ) {
        continue;
      }
      const cx = centers[i];
      const cy = centers[j];
      for (let dy = -2; dy <= 2; dy += 1) {
        for (let dx = -2; dx <= 2; dx += 1) {
          setFn(cx + dx, cy + dy, Math.max(Math.abs(dx), Math.abs(dy)) !== 1);
        }
      }
    }
  }

  // Reserve format info modules (written per mask later)
  for (let i = 0; i <= 8; i += 1) {
    if (i !== 6) {
      setFn(8, i, false);
      setFn(i, 8, false);
    }
  }
  for (let i = 0; i < 8; i += 1) {
    setFn(size - 1 - i, 8, false);
    setFn(8, size - 1 - i, false);
  }
  // Always-dark module
  setFn(8, size - 8, true);

  // Version information modules (versions >= 7)
  if (version >= 7) {
    const bits = computeVersionInfo(version);
    for (let i = 0; i < 18; i += 1) {
      const dark = ((bits >>> i) & 1) !== 0;
      const a = size - 11 + (i % 3);
      const b = Math.floor(i / 3);
      setFn(b, a, dark);
      setFn(a, b, dark);
    }
  }
}

/**
 * Draw BCH(15, 5) format bits in both redundant locations.
 * @param {number} size
 * @param {Uint8Array} modules
 * @param {QrEccLevel} ecc
 * @param {number} mask
 */
function drawFormatBits(size, modules, ecc, mask) {
  const bits = computeFormatInfo(ecc, mask);
  /**
   * @param {number} col
   * @param {number} row
   * @param {number} bitIdx
   */
  const put = (col, row, bitIdx) => {
    modules[row * size + col] = (bits >>> bitIdx) & 1;
  };

  // Copy 1: around top-left finder
  for (let i = 0; i <= 5; i += 1) put(8, i, i);
  put(8, 7, 6);
  put(8, 8, 7);
  put(7, 8, 8);
  for (let i = 9; i < 15; i += 1) put(14 - i, 8, i);

  // Copy 2: bottom-left and top-right finders
  for (let i = 0; i < 8; i += 1) put(size - 1 - i, 8, i);
  for (let i = 8; i < 15; i += 1) put(8, size - 15 + i, i);

  // Always-dark module
  modules[(size - 8) * size + 8] = 1;
}

/**
 * @param {number} size
 * @param {Uint8Array} modules
 * @param {Uint8Array} isFunction
 * @param {Uint8Array} codewords
 */
function drawCodewords(size, modules, isFunction, codewords) {
  let bitIdx = 0;
  const totalBits = codewords.length * 8;
  for (let right = size - 1; right >= 1; right -= 2) {
    if (right === 6) right = 5;
    const upward = ((right + 1) & 2) === 0;
    for (let vert = 0; vert < size; vert += 1) {
      const y = upward ? size - 1 - vert : vert;
      for (let j = 0; j < 2; j += 1) {
        const x = right - j;
        const idx = y * size + x;
        if (isFunction[idx]) continue;
        let dark = 0;
        if (bitIdx < totalBits) {
          dark = (codewords[bitIdx >>> 3] >>> (7 - (bitIdx & 7))) & 1;
          bitIdx += 1;
        }
        modules[idx] = dark;
      }
    }
  }
}

/**
 * @param {number} mask
 * @param {number} x
 * @param {number} y
 */
function maskPredicate(mask, x, y) {
  switch (mask) {
    case 0:
      return (x + y) % 2 === 0;
    case 1:
      return y % 2 === 0;
    case 2:
      return x % 3 === 0;
    case 3:
      return (x + y) % 3 === 0;
    case 4:
      return (Math.floor(x / 3) + Math.floor(y / 2)) % 2 === 0;
    case 5:
      return ((x * y) % 2) + ((x * y) % 3) === 0;
    case 6:
      return (((x * y) % 2) + ((x * y) % 3)) % 2 === 0;
    case 7:
      return (((x + y) % 2) + ((x * y) % 3)) % 2 === 0;
    default:
      return false;
  }
}

/**
 * @param {number} size
 * @param {Uint8Array} modules
 * @param {Uint8Array} isFunction
 * @param {number} mask
 */
function applyMask(size, modules, isFunction, mask) {
  for (let y = 0; y < size; y += 1) {
    for (let x = 0; x < size; x += 1) {
      const idx = y * size + x;
      if (!isFunction[idx] && maskPredicate(mask, x, y)) {
        modules[idx] ^= 1;
      }
    }
  }
}

/**
 * ISO/IEC 18004 finder-like penalty pattern counter on a run-length history of 7 elements.
 * @param {number[]} runHistory
 * @param {number} size
 */
function finderPenaltyCountPatterns(runHistory, size) {
  const n = runHistory[1];
  const core =
    n > 0 &&
    runHistory[2] === n &&
    runHistory[3] === n * 3 &&
    runHistory[4] === n &&
    runHistory[5] === n;
  let count = 0;
  if (core && runHistory[0] >= n * 4 && runHistory[6] >= n) count += 1;
  if (core && runHistory[6] >= n * 4 && runHistory[0] >= n) count += 1;
  return count > 0 && size >= 0 ? count : 0;
}

/**
 * @param {number} size
 * @param {Uint8Array} modules
 */
function computePenaltyScore(size, modules) {
  let result = 0;

  // N1 + N3 on rows
  for (let y = 0; y < size; y += 1) {
    let runColor = 0;
    let runX = 0;
    const runHistory = [0, 0, 0, 0, 0, 0, 0];
    for (let x = 0; x < size; x += 1) {
      const color = modules[y * size + x];
      if (color === runColor) {
        runX += 1;
        if (runX === 5) result += 3;
        else if (runX > 5) result += 1;
      } else {
        runHistory.pop();
        runHistory.unshift(runX);
        if (runColor === 0) result += finderPenaltyCountPatterns(runHistory, size) * 40;
        runColor = color;
        runX = 1;
      }
    }
    runHistory.pop();
    runHistory.unshift(runX);
    if (runColor === 0) runHistory[0] += size;
    else {
      runHistory.pop();
      runHistory.unshift(size);
    }
    result += finderPenaltyCountPatterns(runHistory, size) * 40;
  }

  // N1 + N3 on columns
  for (let x = 0; x < size; x += 1) {
    let runColor = 0;
    let runY = 0;
    const runHistory = [0, 0, 0, 0, 0, 0, 0];
    for (let y = 0; y < size; y += 1) {
      const color = modules[y * size + x];
      if (color === runColor) {
        runY += 1;
        if (runY === 5) result += 3;
        else if (runY > 5) result += 1;
      } else {
        runHistory.pop();
        runHistory.unshift(runY);
        if (runColor === 0) result += finderPenaltyCountPatterns(runHistory, size) * 40;
        runColor = color;
        runY = 1;
      }
    }
    runHistory.pop();
    runHistory.unshift(runY);
    if (runColor === 0) runHistory[0] += size;
    else {
      runHistory.pop();
      runHistory.unshift(size);
    }
    result += finderPenaltyCountPatterns(runHistory, size) * 40;
  }

  // N2: 2x2 solid blocks
  for (let y = 0; y < size - 1; y += 1) {
    for (let x = 0; x < size - 1; x += 1) {
      const c = modules[y * size + x];
      if (
        c === modules[y * size + x + 1] &&
        c === modules[(y + 1) * size + x] &&
        c === modules[(y + 1) * size + x + 1]
      ) {
        result += 3;
      }
    }
  }

  // N4: dark module balance around 50%
  let dark = 0;
  for (let i = 0; i < modules.length; i += 1) {
    dark += modules[i];
  }
  const total = size * size;
  const k = Math.ceil(Math.abs(dark * 20 - total * 10) / total) - 1;
  result += Math.max(0, k) * 10;

  return result;
}

/**
 * Encode `text` into a QR Code matrix (Byte mode, auto-sized versions 1..10).
 * @param {string} text
 * @param {QrEccLevel} [ecc]
 * @returns {QrMatrix}
 */
export function encodeQr(text, ecc = 'M') {
  const bytes = utf8Encoder.encode(text);
  const version = selectQrVersion(bytes.length, ecc);
  const spec = ECC_SPECS[ecc][version];
  if (!spec) {
    throw new RangeError(`Unsupported QR version ${version} for ECC ${ecc}`);
  }
  const size = version * 4 + 17;
  const data = encodeDataCodewords(bytes, version, spec);
  const codewords = addEccAndInterleave(data, spec);

  const baseModules = new Uint8Array(size * size);
  const isFunction = new Uint8Array(size * size);
  drawFunctionPatterns(version, size, baseModules, isFunction);
  drawCodewords(size, baseModules, isFunction, codewords);

  let bestPenalty = Number.POSITIVE_INFINITY;
  let bestModules = baseModules;

  for (let mask = 0; mask < 8; mask += 1) {
    const candidate = baseModules.slice();
    applyMask(size, candidate, isFunction, mask);
    drawFormatBits(size, candidate, ecc, mask);
    const penalty = computePenaltyScore(size, candidate);
    if (penalty < bestPenalty) {
      bestPenalty = penalty;
      bestModules = candidate;
    }
  }

  return { version, size, modules: bestModules };
}

/**
 * Convert a QR matrix (or URL string) into a compact run-length-merged SVG path `d` string.
 * @param {string | QrMatrix} input
 * @param {{ quietZone?: number; ecc?: QrEccLevel }} [options]
 * @returns {string}
 */
export function qrToSvgPath(input, options = {}) {
  const quietZone = options.quietZone ?? 4;
  const qr = typeof input === 'string' ? encodeQr(input, options.ecc ?? 'M') : input;
  const { size, modules } = qr;
  const parts = [];
  for (let y = 0; y < size; y += 1) {
    let x = 0;
    while (x < size) {
      if (!modules[y * size + x]) {
        x += 1;
        continue;
      }
      const start = x;
      while (x < size && modules[y * size + x]) {
        x += 1;
      }
      const run = x - start;
      parts.push(`M${start + quietZone},${y + quietZone}h${run}v1h-${run}z`);
    }
  }
  return parts.join('');
}

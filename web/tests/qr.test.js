import assert from 'node:assert/strict';
import test from 'node:test';
import {
  computeFormatInfo,
  computeVersionInfo,
  encodeQr,
  qrToSvgPath,
  selectQrVersion,
} from '../src/qr.js';

/**
 * @param {import('../src/qr.js').QrMatrix} qr
 * @param {number} col
 * @param {number} row
 */
function at(qr, col, row) {
  return qr.modules[row * qr.size + col];
}

/**
 * Verify exact 7x7 ISO/IEC 18004 finder pattern anchored at top-left `(x0, y0)`.
 * @param {import('../src/qr.js').QrMatrix} qr
 * @param {number} x0
 * @param {number} y0
 */
function assertFinderPattern(qr, x0, y0) {
  for (let dy = 0; dy < 7; dy += 1) {
    for (let dx = 0; dx < 7; dx += 1) {
      const dist = Math.max(Math.abs(dx - 3), Math.abs(dy - 3));
      const expected = dist !== 2 ? 1 : 0;
      assert.equal(
        at(qr, x0 + dx, y0 + dy),
        expected,
        `finder mismatch at (${x0 + dx}, ${y0 + dy})`,
      );
    }
  }
}

test('computeFormatInfo and computeVersionInfo match ISO/IEC 18004 reference vectors', () => {
  assert.equal(computeFormatInfo('L', 0), 0x77c4);
  assert.equal(computeFormatInfo('M', 0), 0x5412);
  assert.equal(computeVersionInfo(7), 0x07c94);
  assert.equal(computeVersionInfo(10), 0x0a4d3);
});

test('finder patterns, separators, timing patterns, dark module, and format copies are valid', () => {
  const shortUrl = 'https://example.com/';
  const qr = encodeQr(shortUrl, 'M');
  assert.equal(qr.version, 2);
  assert.equal(qr.size, 25);
  assert.equal(qr.modules.length, qr.size * qr.size);

  // All three 7x7 finder patterns
  assertFinderPattern(qr, 0, 0);
  assertFinderPattern(qr, qr.size - 7, 0);
  assertFinderPattern(qr, 0, qr.size - 7);

  // 1-module white separators around each finder
  for (let i = 0; i < 8; i += 1) {
    assert.equal(at(qr, 7, i), 0);
    assert.equal(at(qr, i, 7), 0);
    assert.equal(at(qr, qr.size - 8, i), 0);
    assert.equal(at(qr, qr.size - 1 - i, 7), 0);
    assert.equal(at(qr, 7, qr.size - 1 - i), 0);
    assert.equal(at(qr, i, qr.size - 8), 0);
  }

  // Timing patterns
  for (let i = 8; i < qr.size - 8; i += 1) {
    const expected = i % 2 === 0 ? 1 : 0;
    assert.equal(at(qr, i, 6), expected, `horizontal timing mismatch at col ${i}`);
    assert.equal(at(qr, 6, i), expected, `vertical timing mismatch at row ${i}`);
  }

  // Always-dark module at (col=8, row=size-8)
  assert.equal(at(qr, 8, qr.size - 8), 1);

  // Copy 1 and Copy 2 of 15-bit format info must match bit-for-bit
  const copy1 = [];
  for (let i = 0; i <= 5; i += 1) copy1.push(at(qr, 8, i));
  copy1.push(at(qr, 8, 7));
  copy1.push(at(qr, 8, 8));
  copy1.push(at(qr, 7, 8));
  for (let i = 9; i < 15; i += 1) copy1.push(at(qr, 14 - i, 8));

  const copy2 = [];
  for (let i = 0; i < 8; i += 1) copy2.push(at(qr, qr.size - 1 - i, 8));
  for (let i = 8; i < 15; i += 1) copy2.push(at(qr, 8, qr.size - 15 + i));

  assert.deepEqual(copy1, copy2);

  // Verify the decoded 15-bit format word matches one of the 8 valid masked ECC=M words
  let word = 0;
  for (let i = 0; i < 15; i += 1) {
    word |= copy1[i] << i;
  }
  const validWords = Array.from({ length: 8 }, (_, mask) => computeFormatInfo('M', mask));
  assert.ok(validWords.includes(word), `unexpected format word 0x${word.toString(16)}`);
});

test('version scaling handles 20-char, 110-char, and 150-char URLs and verifies version info blocks', () => {
  const url20 = 'https://a.example/x1'; // 20 chars
  assert.equal(url20.length, 20);
  const qr20 = encodeQr(url20, 'M');
  assert.equal(qr20.version, 2);
  assert.equal(qr20.size, 25);

  const url110 = `https://quick-tunnel-demo.trycloudflare.com/?token=${'a'.repeat(59)}`;
  assert.equal(url110.length, 110);
  const qr110 = encodeQr(url110, 'M');
  assert.equal(qr110.version, 7);
  assert.equal(qr110.size, 45);

  // Verify both 18-bit version info blocks match ISO/IEC 18004 BCH(18, 6) for v7
  const expectedVerBits = computeVersionInfo(qr110.version);
  for (let i = 0; i < 18; i += 1) {
    const expected = (expectedVerBits >>> i) & 1;
    const a = qr110.size - 11 + (i % 3);
    const b = Math.floor(i / 3);
    assert.equal(at(qr110, b, a), expected, `bottom-left version bit ${i}`);
    assert.equal(at(qr110, a, b), expected, `top-right version bit ${i}`);
  }

  const url150 = `https://quick-tunnel-long-name.trycloudflare.com/?token=${'0123456789abcdef'.repeat(5)}&r=12345678901`;
  assert.equal(url150.length, 150);
  const qr150M = encodeQr(url150, 'M');
  const qr150L = encodeQr(url150, 'L');
  assert.ok(qr150M.version >= 7 && qr150M.version <= 10);
  assert.ok(qr150L.version <= qr150M.version);
  assert.equal(selectQrVersion(271, 'L'), 10);
  assert.equal(selectQrVersion(213, 'M'), 10);
});

test('qrToSvgPath applies quiet zone offset and is deterministic', () => {
  const url = 'https://gtbikevi.trycloudflare.com/?token=0123456789abcdef0123456789abcdef';
  const qrA = encodeQr(url, 'M');
  const qrB = encodeQr(url, 'M');
  assert.equal(qrA.size, qrB.size);
  assert.deepEqual(qrA.modules, qrB.modules);

  const pathA = qrToSvgPath(qrA, { quietZone: 4 });
  const pathB = qrToSvgPath(url, { quietZone: 4, ecc: 'M' });
  assert.equal(pathA, pathB);
  assert.ok(
    pathA.startsWith('M4,4h7v1h-7z'),
    `expected top-left finder run at quiet zone (4,4), got ${pathA.slice(0, 32)}`,
  );

  // Every emitted coordinate stays inside [quietZone, quietZone + size - 1]
  const coords = [...pathA.matchAll(/M(\d+),(\d+)h(\d+)v1h-\3z/g)];
  assert.ok(coords.length > 0);
  for (const m of coords) {
    const x = Number(m[1]);
    const y = Number(m[2]);
    const w = Number(m[3]);
    assert.ok(x >= 4 && x + w <= qrA.size + 4);
    assert.ok(y >= 4 && y < qrA.size + 4);
  }
});

test('throws RangeError when payload exceeds version 10 capacity', () => {
  assert.throws(() => encodeQr('x'.repeat(214), 'M'), RangeError);
  assert.throws(() => encodeQr('x'.repeat(272), 'L'), RangeError);
});

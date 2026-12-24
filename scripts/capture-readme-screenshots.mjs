#!/usr/bin/env node
/**
 * Capture live `#ride` and `#routes` screenshots from a running GTBikeVI bridge
 * and save 4 standalone JPEGs (desktop 1440x900 @ 1x, mobile 390x844 @ 2x DPR)
 * directly into --out-dir (default: docs/assets).
 *
 * Strictly read-only against the bridge: never clicks Start, Stop, Delete,
 * Save, Reset Ride, or Respawn Bike. Clicking Roads and Load only updates
 * local browser state via read-only GET requests.
 *
 * Usage:
 *   bun scripts/capture-readme-screenshots.mjs [options]
 */

import fs from 'node:fs/promises';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const REPO_ROOT = path.resolve(import.meta.dirname, '..');
const PLAYWRIGHT_ENTRY = path.resolve(REPO_ROOT, 'web', 'node_modules', 'playwright', 'index.mjs');

const DEFAULTS = {
  url: 'http://127.0.0.1:47612',
  outDir: path.join(REPO_ROOT, 'docs', 'assets'),
  quality: 90,
};

const VIEWPORTS = {
  desktop: { width: 1440, height: 900, dpr: 1 },
  mobile: { width: 390, height: 844, dpr: 2 },
};

const USAGE = `Usage: bun scripts/capture-readme-screenshots.mjs [options]

Capture live #ride and #routes screenshots from a running GTBikeVI bridge and
save 4 standalone JPEGs:
  <out-dir>/gtbikevi-ride-desktop.jpg    (1440x900)
  <out-dir>/gtbikevi-ride-mobile.jpg     (780x1688, 390x844 @ 2x DPR)
  <out-dir>/gtbikevi-routes-desktop.jpg  (1440x900)
  <out-dir>/gtbikevi-routes-mobile.jpg   (780x1688, 390x844 @ 2x DPR)

Options:
  --url <baseUrl>     Bridge base URL (default: ${DEFAULTS.url})
  --out-dir <dir>     Output directory (default: docs/assets)
  --quality <1-100>   JPEG quality (default: ${DEFAULTS.quality})
  --help, -h          Show this help message

Examples:
  bun scripts/capture-readme-screenshots.mjs
  bun scripts/capture-readme-screenshots.mjs --url http://127.0.0.1:47612 --quality 92
  bun scripts/capture-readme-screenshots.mjs --out-dir ./tmp-shots
`;

function parseArgs(argv) {
  const opts = { ...DEFAULTS, help: false };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--help' || arg === '-h') {
      opts.help = true;
      continue;
    }
    if (arg === '--url') {
      const val = argv[++i];
      if (!val) throw new Error('Missing value for --url');
      opts.url = val.replace(/\/+$/, '');
      continue;
    }
    if (arg === '--out-dir') {
      const val = argv[++i];
      if (!val) throw new Error('Missing value for --out-dir');
      opts.outDir = path.resolve(val);
      continue;
    }
    if (arg === '--quality') {
      const val = argv[++i];
      const num = Number(val);
      if (!val || !Number.isInteger(num) || num < 1 || num > 100) {
        throw new Error(`Invalid --quality value "${val ?? ''}": expected integer 1-100`);
      }
      opts.quality = num;
      continue;
    }
    throw new Error(`Unknown option: ${arg}`);
  }
  return opts;
}

function chooseReadableRoute(routes) {
  if (!Array.isArray(routes) || routes.length === 0) return null;
  const compact = routes.find(
    (r) => typeof r?.anchor_count === 'number' && r.anchor_count <= 30,
  );
  if (compact) return compact;
  if (
    routes.length > 1 &&
    typeof routes[0]?.anchor_count === 'number' &&
    routes[0].anchor_count > 50
  ) {
    return routes[1];
  }
  return routes[0];
}

async function fetchRoutes(baseUrl) {
  const res = await fetch(`${baseUrl}/api/routes`);
  if (!res.ok) {
    throw new Error(`GET ${baseUrl}/api/routes failed with HTTP ${res.status}`);
  }
  const data = await res.json();
  return Array.isArray(data?.routes) ? data.routes : [];
}

async function waitFrames(page, count = 4) {
  await page.evaluate(
    (n) =>
      new Promise((resolve) => {
        let i = 0;
        const step = () => {
          i += 1;
          if (i >= n) resolve();
          else requestAnimationFrame(step);
        };
        requestAnimationFrame(step);
      }),
    count,
  );
}

async function waitForMapSettled(page, extraMs = 2000) {
  // Wait for either MapLibre canvas or SVG fallback to render
  await page
    .locator('.maplibregl-canvas, [data-testid="ride-minimap-svg"], [data-testid="routes-svg-map"]')
    .first()
    .waitFor({ state: 'visible', timeout: 15000 })
    .catch(() => {});

  // Let pending tile / API fetches finish
  await page.waitForLoadState('networkidle', { timeout: 12000 }).catch(() => {});
  await page.waitForTimeout(extraMs);
  await waitFrames(page, 6);
}

async function enableRoadsAndWait(page) {
  const toggle = page.getByTestId('toggle-roads-layer');
  await toggle.waitFor({ state: 'visible', timeout: 15000 });

  const pressed = await toggle.getAttribute('aria-pressed');
  if (pressed !== 'true') {
    const roadsRespPromise = page
      .waitForResponse(
        (resp) => resp.url().includes('/api/map/roads') && resp.request().method() === 'GET',
        { timeout: 30000 },
      )
      .catch(() => null);
    await toggle.click();
    await roadsRespPromise;
  }

  // Wait for loading text to clear on both toggle button and legend
  await page.waitForFunction(
    () => {
      const btn = document.querySelector('[data-testid="toggle-roads-layer"]');
      if (!btn || btn.getAttribute('aria-pressed') !== 'true') return false;
      if ((btn.textContent || '').includes('…')) return false;
      const legend = document.querySelector('[data-testid="roads-legend"]');
      if (legend && (legend.textContent || '').includes('Loading')) return false;
      return true;
    },
    { timeout: 30000 },
  );
}

async function loadSavedRouteOnDesktop(page, routeId) {
  const btn = page.getByTestId(`btn-route-load-${routeId}`);
  await btn.waitFor({ state: 'visible', timeout: 15000 });
  const detailRespPromise = page
    .waitForResponse(
      (resp) =>
        resp.url().includes(`/api/routes/${encodeURIComponent(routeId)}`) &&
        resp.request().method() === 'GET',
      { timeout: 15000 },
    )
    .catch(() => null);
  await btn.click();
  await detailRespPromise;
  await waitFrames(page, 6);
}

async function loadSavedRouteOnMobile(page, routeId) {
  // Open the Saved tab inside the mobile sheet if Load isn't visible yet
  const btn = page.getByTestId(`btn-route-load-${routeId}`);
  if (!(await btn.isVisible().catch(() => false))) {
    const savedTab = page.getByTestId('tab-mobile-saved');
    if (await savedTab.isVisible().catch(() => false)) {
      await savedTab.click();
      await waitFrames(page, 4);
    }
  }
  await btn.waitFor({ state: 'visible', timeout: 15000 });
  const detailRespPromise = page
    .waitForResponse(
      (resp) =>
        resp.url().includes(`/api/routes/${encodeURIComponent(routeId)}`) &&
        resp.request().method() === 'GET',
      { timeout: 15000 },
    )
    .catch(() => null);
  await btn.click();
  await detailRespPromise;
  await waitFrames(page, 4);

  // Collapse the mobile bottom sheet so the map, route, and Roads overlay are visible
  const sheetToggle = page.getByTestId('btn-toggle-mobile-sheet');
  if (await sheetToggle.isVisible().catch(() => false)) {
    const expanded = await sheetToggle.getAttribute('aria-expanded');
    if (expanded === 'true') {
      await sheetToggle.click();
      await waitFrames(page, 4);
    }
  }
}

async function captureShot(browser, { baseUrl, hash, viewport, mobile, outPath, quality, prepare }) {
  const ctx = await browser.newContext({
    viewport: { width: viewport.width, height: viewport.height },
    deviceScaleFactor: viewport.dpr,
    isMobile: mobile,
    hasTouch: mobile,
    reducedMotion: 'reduce',
  });
  const page = await ctx.newPage();
  try {
    await page.goto(`${baseUrl}/#${hash}`, { waitUntil: 'domcontentloaded', timeout: 30000 });
    await prepare(page);
    await page.screenshot({
      path: outPath,
      type: 'jpeg',
      quality,
      animations: 'disabled',
    });
  } finally {
    await ctx.close();
  }

  const stat = await fs.stat(outPath);
  const pxW = viewport.width * viewport.dpr;
  const pxH = viewport.height * viewport.dpr;
  console.log(`Saved ${outPath} (${pxW}x${pxH}, ${(stat.size / 1024).toFixed(1)} KiB)`);
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) {
    process.stdout.write(USAGE);
    return;
  }

  let playwright;
  try {
    playwright = await import(pathToFileURL(PLAYWRIGHT_ENTRY).href);
  } catch (err) {
    throw new Error(
      `Could not load Playwright from ${PLAYWRIGHT_ENTRY}. Install dependencies in web/ first.\n${err.message}`,
    );
  }
  const { chromium } = playwright;

  const routes = await fetchRoutes(opts.url);
  const chosenRoute = chooseReadableRoute(routes);
  if (chosenRoute) {
    console.log(
      `Selected route for #routes: "${chosenRoute.name}" (id=${chosenRoute.id}, anchors=${chosenRoute.anchor_count})`,
    );
  } else {
    console.log('No saved routes found on bridge; capturing #routes with Roads overlay only.');
  }

  await fs.mkdir(opts.outDir, { recursive: true });

  const browser = await chromium.launch({
    headless: true,
    args: [
      '--enable-webgl',
      '--ignore-gpu-blocklist',
      '--use-gl=angle',
      '--use-angle=swiftshader-webgl',
      '--enable-unsafe-swiftshader',
    ],
  });

  try {
    await captureShot(browser, {
      baseUrl: opts.url,
      hash: 'ride',
      viewport: VIEWPORTS.desktop,
      mobile: false,
      outPath: path.join(opts.outDir, 'gtbikevi-ride-desktop.jpg'),
      quality: opts.quality,
      prepare: async (page) => {
        await page.getByTestId('head-unit-lcd').waitFor({ state: 'visible', timeout: 15000 });
        await waitForMapSettled(page, 2200);
      },
    });

    await captureShot(browser, {
      baseUrl: opts.url,
      hash: 'ride',
      viewport: VIEWPORTS.mobile,
      mobile: true,
      outPath: path.join(opts.outDir, 'gtbikevi-ride-mobile.jpg'),
      quality: opts.quality,
      prepare: async (page) => {
        await page.getByTestId('head-unit-lcd').waitFor({ state: 'visible', timeout: 15000 });
        await waitForMapSettled(page, 1800);
      },
    });

    await captureShot(browser, {
      baseUrl: opts.url,
      hash: 'routes',
      viewport: VIEWPORTS.desktop,
      mobile: false,
      outPath: path.join(opts.outDir, 'gtbikevi-routes-desktop.jpg'),
      quality: opts.quality,
      prepare: async (page) => {
        await page.getByTestId('routes-map-frame').waitFor({ state: 'visible', timeout: 15000 });
        await enableRoadsAndWait(page);
        if (chosenRoute) {
          await loadSavedRouteOnDesktop(page, chosenRoute.id);
        }
        await waitForMapSettled(page, 2500);
      },
    });

    await captureShot(browser, {
      baseUrl: opts.url,
      hash: 'routes',
      viewport: VIEWPORTS.mobile,
      mobile: true,
      outPath: path.join(opts.outDir, 'gtbikevi-routes-mobile.jpg'),
      quality: opts.quality,
      prepare: async (page) => {
        await page.getByTestId('routes-map-frame').waitFor({ state: 'visible', timeout: 15000 });
        await enableRoadsAndWait(page);
        if (chosenRoute) {
          await loadSavedRouteOnMobile(page, chosenRoute.id);
        }
        await waitForMapSettled(page, 2500);
      },
    });
  } finally {
    await browser.close();
  }
}

main().catch((err) => {
  console.error(`Error: ${err?.message || err}`);
  process.exit(1);
});

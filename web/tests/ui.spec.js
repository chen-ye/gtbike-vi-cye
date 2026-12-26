import { expect, test } from '@playwright/test';

const SCREENSHOT_DIR = 'test-results/screenshots';

test('Option A console, quiet-dark HUD, popover respawn, 0-CLS reset, sensors, settings, and hotkeys', async ({
  page,
}) => {
  /** @type {string[]} */
  const errors = [];
  /** @type {Array<{ type?: string; action?: string; arg?: number }>} */
  const sentActions = [];

  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(msg.text());
    }
  });
  page.on('websocket', (ws) => {
    ws.on('framesent', (frame) => {
      try {
        const parsed = JSON.parse(String(frame.payload));
        if (parsed?.type === 'action') {
          sentActions.push(parsed);
        }
      } catch {
        // Ignore non-JSON frames.
      }
    });
  });

  await page.goto('/');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');

  // Clean copy & branding invariants: no WAHUU, no Autopilot, no separate ride-deck card, no holdover clutter.
  await expect(page).toHaveTitle('GTBikeVI');
  await expect(page.locator('.ride-deck')).toHaveCount(0);
  await expect(page.locator('body')).not.toContainText('WAHUU');
  await expect(page.locator('body')).not.toContainText('Autopilot');
  await expect(page.locator('body')).not.toContainText('Ctrl+C');
  await expect(page.locator('body')).not.toContainText('Target drive input');
  await expect(page.locator('body')).not.toContainText('Active ride checkpoints automatically');
  await expect(page.locator('body')).not.toContainText('Simulated HR');
  await expect(page.getByTestId('val-duration')).not.toContainText('pts');

  // Quiet-dark borderless HUD tokens & removed redundant .lcd-status-bar.
  await expect(page.locator('.lcd-status-bar')).toHaveCount(0);
  await expect(page.getByTestId('game-status')).toHaveText('GAME OFFLINE');
  await expect(page.getByTestId('hud-sensor-ftms')).toHaveText('MOCK');
  await expect(page.getByTestId('hud-sensor-hrm')).toHaveText('MOCK');
  await expect(page.getByTestId('hud-sensor-sterzo')).toHaveText('MOCK');
  await expect(page.getByTestId('hud-sensor-grade')).toBeHidden();
  await expect(page.getByTestId('zone-tag')).toHaveCount(0);
  await expect(page.locator('.led-slot.is-lit')).toHaveCount(3);
  await expect(page.locator('.led-slot.is-lit .led-label').last()).toHaveText('Z3');

  // Outer lower-bezel physical hardware toggle buttons + In-Game HUD rail.
  const btnDrive = page.getByTestId('btn-toggle-drive');
  const btnAutosteer = page.getByTestId('btn-toggle-autosteer');
  const btnPage = page.getByTestId('btn-toggle-page');
  const btnMenu = page.getByTestId('btn-toggle-menu');
  const segHud = page.getByTestId('seg-hud');
  await expect(btnDrive).toHaveAttribute('aria-pressed', 'true');
  await expect(btnDrive).toHaveText('BIKE CONTROL');
  await expect(btnAutosteer).toHaveAttribute('aria-pressed', 'false');
  await expect(btnAutosteer).toHaveText('AUTOSTEER');
  await expect(btnPage).toHaveAttribute('aria-pressed', 'false');
  await expect(btnPage).toHaveText('MAP');
  await expect(btnMenu).toHaveAttribute('aria-pressed', 'false');
  await expect(btnMenu).toHaveText('MENU');
  await expect(segHud.getByRole('button', { name: 'FULL' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );

  // Verify v5 #ride typography, labels, symmetry, and layout invariants.
  const v5Copy = await page.getByTestId('head-unit-lcd').innerText();
  expect(v5Copy).not.toContain('ROAD GRADE');
  expect(v5Copy).not.toContain('ELEVATION');
  expect(v5Copy).not.toContain('VIRTUAL SPEED');
  expect(v5Copy).not.toContain('CLIMB');
  expect(v5Copy).not.toContain('5M PWR / HR');
  expect(v5Copy).not.toContain('ELEV / GRADE');
  expect(v5Copy).not.toContain('BPM');
  expect(v5Copy).not.toContain('RPM');
  await expect(page.getByTestId('chart-power-hr')).toContainText('5 min');
  await expect(page.getByTestId('chart-power-hr')).toContainText('FTP 250 W');
  await expect(page.getByTestId('val-hr')).toContainText('bpm');
  await expect(page.getByTestId('val-cadence')).toContainText('rpm');
  await expect(page.getByTestId('cell-time')).toBeVisible();
  await expect(page.getByTestId('val-duration')).toBeVisible();
  // Symmetrical HEART header: sensor token sits strictly to the LEFT of HEART label.
  const hrmOrderOk = await page.evaluate(() => {
    const tok = document.querySelector('[data-testid="hud-sensor-hrm"]');
    const row = tok?.closest('.band-label-row');
    const lbl = row?.querySelector('.r-label');
    if (!tok || !lbl) return false;
    return tok.getBoundingClientRect().right <= lbl.getBoundingClientRect().left + 1;
  });
  expect(hrmOrderOk, 'HRM token sits left of HEART label').toBe(true);
  // Band 4 STEER sits below the 2x2 riding grid.
  const steerBelowGrid = await page.evaluate(() => {
    const grid = document.querySelector('.lcd-riding-strip')?.getBoundingClientRect();
    const steer = document.querySelector('[data-testid="band-steer"]')?.getBoundingClientRect();
    return Boolean(grid && steer && steer.top >= grid.bottom - 1);
  });
  expect(steerBelowGrid, 'STEER band sits below 2x2 grid').toBe(true);
  // Strict 3-size (32px / 22px / 11px) typography inside .head-unit-lcd on #ride.
  const badFontSizes = await page.evaluate(() => {
    const lcd = document.querySelector('[data-testid="head-unit-lcd"]');
    if (!lcd) return ['missing lcd'];
    const allowed = new Set(['32px', '22px', '11px']);
    /** @type {string[]} */
    const bad = [];
    for (const el of lcd.querySelectorAll('.lcd-page-data *')) {
      const style = getComputedStyle(el);
      if (style.display === 'none' || style.visibility === 'hidden') continue;
      if (el instanceof SVGElement) continue;
      const hasDirectText = Array.from(el.childNodes).some(
        (n) => n.nodeType === Node.TEXT_NODE && (n.textContent ?? '').trim().length > 0,
      );
      if (!hasDirectText) continue;
      if (!allowed.has(style.fontSize)) {
        bad.push(`${el.tagName}.${el.className}="${el.textContent?.trim()}" -> ${style.fontSize}`);
      }
    }
    return bad;
  });
  expect(badFontSizes, 'LCD font sizes strictly 32px / 22px / 11px').toEqual([]);
  // Selective TRAINER hidden when synced with road grade; IN-GAME stays hidden while off-bike (GAME OFFLINE).
  await expect(page.getByTestId('val-trainer-grade')).toHaveCount(0);
  await expect(page.getByTestId('val-speed-actual')).toHaveCount(0);

  // Clicking COMP on In-Game HUD sends direct set_hud_mode action with arg=1.
  await segHud.getByRole('button', { name: 'COMP' }).click();
  await expect
    .poll(() => sentActions.some((a) => a.action === 'set_hud_mode' && a.arg === 1))
    .toBe(true);
  await segHud.getByRole('button', { name: 'FULL' }).click();

  // Clicking a non-nominal HUD token jumps straight to #settings via URL hash (combined Sensors + Settings).
  await page.getByTestId('hud-sensor-ftms').click();
  await expect.poll(() => page.evaluate(() => window.location.hash)).toBe('#settings');
  // Redundant MOCK status tokens are hidden when the segmented switch is already set to Mock.
  await expect(page.getByTestId('source-ftms')).toHaveCount(0);
  await expect(page.getByTestId('source-hrm')).toHaveCount(0);
  await expect(page.getByTestId('source-sterzo')).toHaveCount(0);
  await expect(page.getByTestId('source-grade')).toHaveCount(0);

  // Hardware pairing buttons are hidden while Mock is active (mutually exclusive Hardware | Mock).
  await expect(page.getByTestId('btn-pair-ftms')).toBeHidden();
  await expect(page.getByTestId('drawer-mock-ftms')).toBeVisible();

  // Presets dynamically highlight whichever value matches (Sprint 450W is NOT hardcoded selected at 200W).
  const sprintBtn = page.getByRole('button', { name: 'Sprint 450W' });
  const coastBtn = page.getByRole('button', { name: 'Coast 0W' });
  await expect(coastBtn).toHaveAttribute('aria-pressed', 'false');
  await expect(sprintBtn).toHaveAttribute('aria-pressed', 'false');

  // Sprint preset drives power to 450 W, grade override sets +8%, and steering sets +18°.
  await sprintBtn.click();
  await expect(sprintBtn).toHaveAttribute('aria-pressed', 'true');
  await expect(coastBtn).toHaveAttribute('aria-pressed', 'false');

  await page.getByTestId('seg-grade-mode').getByRole('button', { name: 'Override' }).click();
  await expect(page.getByTestId('source-grade')).toHaveText('OVERRIDE');
  await expect(page.getByTestId('drawer-mock-grade')).toBeVisible();
  await page.locator('#mock-grade').fill('8');
  await page.locator('#mock-grade').dispatchEvent('input');
  await page.locator('#mock-steer').fill('18');
  await page.locator('#mock-steer').dispatchEvent('input');

  // Switch back to #ride and verify live Head Unit telemetry, active bare zone tag, and speed buildup.
  await page.getByTestId('nav-ride').click();
  await expect.poll(() => page.evaluate(() => window.location.hash)).toBe('#ride');
  await expect(page.getByTestId('val-power')).toContainText('450');
  await expect(page.getByTestId('zone-tag')).toHaveCount(0);
  await expect(page.locator('.led-slot.is-lit')).toHaveCount(7);
  await expect(page.locator('.led-slot.is-lit .led-label').last()).toHaveText('Z7');
  await expect(page.getByTestId('val-power-sub')).toContainText('180% FTP');
  await expect(page.getByTestId('val-grade')).toContainText('+8.0');
  await expect(page.getByTestId('val-trainer-grade')).toContainText('+4.0% TRAINER');
  await expect(page.getByTestId('hud-sensor-grade')).toHaveText('OVERRIDE');
  await expect(page.getByTestId('val-steer')).toContainText('+18.0');
  await expect(page.getByTestId('val-speed-actual')).toHaveCount(0);
  await expect
    .poll(async () => {
      const text = await page.getByTestId('val-speed').innerText();
      return Number.parseFloat(text);
    })
    .toBeGreaterThan(5);

  // LCD Map Page toggles cleanly with 0px CLS via outer bezel Map button.
  const lcdHeightData = await page
    .getByTestId('head-unit-lcd')
    .evaluate((el) => el.getBoundingClientRect().height);
  await expect(page.getByTestId('ride-minimap')).toBeHidden();
  await page.getByTestId('btn-toggle-page').click();
  await expect(page.getByTestId('btn-toggle-page')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('head-unit-lcd')).toHaveAttribute('data-page', 'map');
  await expect(page.getByTestId('ride-minimap')).toBeVisible();
  await expect(page.getByTestId('lcd-map-hud-strip')).toBeVisible();
  const lcdHeightMap = await page
    .getByTestId('head-unit-lcd')
    .evaluate((el) => el.getBoundingClientRect().height);
  expect(Math.abs(lcdHeightMap - lcdHeightData)).toBeLessThanOrEqual(0.5);
  await page.getByTestId('btn-toggle-page').click();
  await expect(page.getByTestId('head-unit-lcd')).toHaveAttribute('data-page', 'data');
  await expect(page.getByTestId('ride-minimap')).toBeHidden();

  // Configurable Sterzo deadband, scaling factor, Steering Method & Direction on #settings.
  await page.getByTestId('nav-settings').click();
  await expect(page.getByTestId('sterzo-calibration')).not.toContainText('SET_VEHICLE_STEER_BIAS');
  await expect(page.getByTestId('sterzo-calibration')).not.toContainText('pad LX');
  await expect(page.getByTestId('pipe-status')).toBeHidden();

  await page.locator('#mock-steer').fill('6');
  await page.locator('#mock-steer').dispatchEvent('input');
  await page.locator('#steer-deadband').fill('8');
  await page.locator('#steer-deadband').dispatchEvent('input');
  await page.getByTestId('nav-ride').click();
  await expect(page.getByTestId('val-steer')).toHaveAttribute('data-steer-norm', '0.00');

  await page.getByTestId('nav-settings').click();
  await page.locator('#steer-deadband').fill('1.5');
  await page.locator('#steer-deadband').dispatchEvent('input');
  await page.locator('#mock-steer').fill('18');
  await page.locator('#mock-steer').dispatchEvent('input');
  await page.getByTestId('nav-ride').click();
  await expect
    .poll(async () =>
      Number.parseFloat(
        (await page.getByTestId('val-steer').getAttribute('data-steer-norm')) ?? '0',
      ),
    )
    .toBeGreaterThan(0.25);
  const steerNormAtScale1 = Number.parseFloat(
    (await page.getByTestId('val-steer').getAttribute('data-steer-norm')) ?? '0',
  );

  await page.getByTestId('nav-settings').click();
  await page.locator('#steer-scale').fill('2');
  await page.locator('#steer-scale').dispatchEvent('input');
  await page.getByTestId('nav-ride').click();
  // SterzoCalibration::normalize damps steering above 5 m/s, so at higher mock speeds scale=2
  // can sit slightly below 1.00 (e.g. 0.94 at ~28 km/h); compare directly against scale=1.
  await expect
    .poll(async () =>
      Number.parseFloat(
        (await page.getByTestId('val-steer').getAttribute('data-steer-norm')) ?? '0',
      ),
    )
    .toBeGreaterThan(Math.max(0.65, steerNormAtScale1 * 1.5));

  await page.getByTestId('nav-settings').click();
  await page.locator('#steer-scale').fill('1');
  await page.locator('#steer-scale').dispatchEvent('input');
  await page.getByRole('button', { name: 'Center 0°' }).click();

  // Steering method (Direct | Pipe | Both) & direction (Normal | Invert) segmented controls.
  const segSteerMode = page.getByTestId('seg-steer-mode');
  const segSteerInvert = page.getByTestId('seg-steer-invert');
  await expect(segSteerMode.getByRole('button', { name: 'Direct' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await segSteerMode.getByRole('button', { name: 'Both' }).click();
  await expect(segSteerMode.getByRole('button', { name: 'Both' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await expect(page.getByTestId('pipe-status')).toBeVisible();
  await segSteerInvert.getByRole('button', { name: 'Invert' }).click();
  await expect(segSteerInvert.getByRole('button', { name: 'Invert' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await segSteerInvert.getByRole('button', { name: 'Normal' }).click();
  await segSteerMode.getByRole('button', { name: 'Direct' }).click();
  await expect(page.getByTestId('pipe-status')).toBeHidden();

  // Mutually exclusive Hardware | Mock toggling per sensor + Live All.
  await page.getByTestId('seg-mode-ftms').getByRole('button', { name: 'Hardware' }).click();
  await expect(page.getByTestId('drawer-mock-ftms')).toBeHidden();
  await expect(page.getByTestId('btn-pair-ftms')).toBeVisible();
  await expect(page.getByTestId('drawer-mock-hrm')).toBeVisible();
  await expect(page.getByTestId('drawer-mock-sterzo')).toBeVisible();

  await page.getByTestId('seg-mode-hrm').getByRole('button', { name: 'Hardware' }).click();
  await expect(page.getByTestId('drawer-mock-hrm')).toBeHidden();

  await page.getByTestId('btn-live-all').click();
  await expect(page.getByTestId('drawer-mock-sterzo')).toBeHidden();
  await expect(page.getByTestId('drawer-mock-grade')).toBeHidden();
  // No redundant scanning/grade subtitles; symmetrical per-row Scan Bridge + Pair WebBT alongside header Scan Bridge BLE.
  await expect(page.locator('body')).not.toContainText('Scanning via native BLE');
  await expect(page.locator('body')).not.toContainText('Live road slope from GTA VI');
  await expect(page.getByTestId('btn-scan-ftms')).toBeVisible();
  await expect(page.getByTestId('btn-scan-hrm')).toBeVisible();
  await expect(page.getByTestId('btn-scan-sterzo')).toBeVisible();
  await expect(page.getByTestId('btn-scan-ble')).toBeVisible();

  await page.getByTestId('nav-ride').click();
  await expect(page.getByTestId('val-power')).toContainText('0');
  await expect(page.getByTestId('zone-tag')).toHaveCount(0);
  await expect(page.locator('.led-slot.is-lit')).toHaveCount(0);
  await expect(page.getByTestId('val-hr')).toContainText('--');
  await expect(page.locator('body')).not.toContainText('Searching for HRM');
  await expect(page.getByTestId('val-steer')).toContainText('+0.0');
  await expect(page.getByTestId('ble-scan-status')).toHaveText('BLE SCAN');
  await expect(page.getByTestId('ble-scan-status')).toHaveClass(/is-warn/);
  await expect(page.getByTestId('hud-sensor-ftms')).toBeHidden();
  await expect(page.getByTestId('hud-sensor-hrm')).toBeHidden();
  await expect(page.getByTestId('hud-sensor-sterzo')).toBeHidden();

  // Restore Mock All & verify two-step Respawn Bike popover + 0-CLS Reset Ride on #ride.
  await page.getByTestId('nav-settings').click();
  await page.getByTestId('btn-mock-all').click();
  await expect(page.getByTestId('drawer-mock-ftms')).toBeVisible();
  await expect(page.getByTestId('drawer-mock-hrm')).toBeVisible();
  await expect(page.getByTestId('drawer-mock-sterzo')).toBeVisible();
  await page.getByRole('button', { name: 'Sprint 450W' }).click();

  await page.getByTestId('nav-ride').click();

  // Wait for non-zero speed before opening on-screen Pause Menu.
  await expect
    .poll(async () => {
      const text = await page.getByTestId('val-speed').innerText();
      return Number.parseFloat(text);
    })
    .toBeGreaterThan(5);

  const lcdHeightBeforePause = await page
    .getByTestId('head-unit-lcd')
    .evaluate((el) => el.getBoundingClientRect().height);

  // Open on-screen Ride Menu via bezel Menu button (0px CLS).
  await page.getByTestId('btn-toggle-menu').click();
  await expect(page.getByTestId('lcd-menu')).toBeVisible();
  await expect(page.getByTestId('head-unit-lcd')).toHaveAttribute('data-page', 'menu');
  await expect(page.getByTestId('lcd-menu')).not.toContainText('PAUSED');
  await expect(page.getByTestId('badge-session-resumed')).toHaveCount(0);
  await expect(page.getByTestId('btn-save-gpx')).toHaveAttribute('title', /active-session\.jsonl/);
  await expect(page.getByTestId('btn-spawn-bike')).toHaveText('Respawn Bike');
  const lcdHeightMenu = await page
    .getByTestId('head-unit-lcd')
    .evaluate((el) => el.getBoundingClientRect().height);
  expect(Math.abs(lcdHeightMenu - lcdHeightBeforePause)).toBeLessThanOrEqual(0.5);

  // Two-step inline Respawn Bike structured radio cards inside Ride Menu: focused sub-view, pick model, keyboard nav, Cancel reverts without sending select_bike, Escape/Confirm.
  const selectBikeBeforeRespawn = sentActions.filter((a) => a.action === 'select_bike').length;
  await page.getByTestId('btn-spawn-bike').click();
  const respawnPanel = page.getByTestId('respawn-panel');
  const radioGroup = page.getByTestId('respawn-bike-radiogroup');
  await expect(respawnPanel).toBeVisible();
  await expect(page.getByTestId('btn-menu-back')).toHaveCount(0);
  await expect(page.getByTestId('btn-reset-ride')).toHaveCount(0);
  await expect(radioGroup).toHaveAttribute('role', 'radiogroup');
  await expect(page.getByTestId('btn-spawn-bike-confirm')).toHaveText('Confirm Respawn');
  await expect(page.getByTestId('btn-spawn-bike-confirm')).toHaveClass(/primary/);
  await expect(page.getByTestId('btn-respawn-last-pos')).toHaveCount(0);
  const aerobikeCard = page.getByTestId('bike-card-tribike');
  const scorcherCard = page.getByTestId('bike-card-scorcher');
  const erodeCard = page.getByTestId('bike-card-erode');
  const cruiserCard = page.getByTestId('bike-card-cruiser');
  const bmxCard = page.getByTestId('bike-card-bmx');
  const gravelCard = page.getByTestId('bike-card-gravel');
  await expect(aerobikeCard).toHaveAttribute('role', 'radio');
  await expect(aerobikeCard).toContainText('Endurex Aerobike');
  await expect(aerobikeCard).toContainText('Road');
  await expect(aerobikeCard).toContainText('7.5 kg');
  await expect(aerobikeCard).toContainText('CdA 0.36 m²');
  await expect(aerobikeCard).toContainText('Fast on pavement');
  await expect(scorcherCard).toContainText('Del Perro Scorcher');
  await expect(scorcherCard).toContainText('Fast on dirt');
  await expect(erodeCard).toContainText('Del Perro Erode');
  await expect(erodeCard).toContainText('Fast on dirt');
  await expect(cruiserCard).toContainText('Soft sand & cruise');
  await expect(bmxCard).toContainText('Street & park');
  await expect(gravelCard).toHaveAttribute('role', 'radio');
  await expect(gravelCard).toContainText('Endurex Gravel');
  await expect(gravelCard).toContainText('Gravel');
  await expect(gravelCard).toContainText('9.0 kg');
  await expect(gravelCard).toContainText('CdA 0.41 m²');
  await expect(gravelCard).toContainText('Loose & mixed');
  await erodeCard.click();
  await expect(erodeCard).toHaveAttribute('aria-checked', 'true');
  await expect(aerobikeCard).toHaveAttribute('aria-checked', 'false');
  await scorcherCard.click();
  await expect(scorcherCard).toHaveAttribute('aria-checked', 'true');
  await scorcherCard.focus();
  await page.keyboard.press('ArrowUp');
  await expect(aerobikeCard).toHaveAttribute('aria-checked', 'true');
  // Cancel reverts selection without sending premature select_bike.
  await erodeCard.click();
  await expect(erodeCard).toHaveAttribute('aria-checked', 'true');
  await page.getByTestId('btn-spawn-bike-cancel').click();
  await expect(respawnPanel).toBeHidden();
  expect(sentActions.filter((a) => a.action === 'select_bike').length).toBe(
    selectBikeBeforeRespawn,
  );

  await page.getByTestId('btn-spawn-bike').click();
  await expect(respawnPanel).toBeVisible();
  await expect(aerobikeCard).toHaveAttribute('aria-checked', 'true');
  await page.keyboard.press('Escape');
  await expect(respawnPanel).toBeHidden();

  await page.getByTestId('btn-spawn-bike').click();
  await page.getByTestId('btn-spawn-bike-confirm').click();
  await expect(respawnPanel).toBeHidden();
  await expect
    .poll(() => sentActions.filter((a) => a.action === 'select_bike').length)
    .toBe(selectBikeBeforeRespawn + 1);

  // Guarded 2-step Reset Ride inside Ride Menu with symmetric Confirm Reset & 0px row height shift.
  const heightBeforeResetArm = await page
    .getByTestId('menu-reset-row')
    .evaluate((el) => el.getBoundingClientRect().height);

  await page.getByTestId('btn-reset-ride').click();
  await expect(page.getByTestId('btn-reset-ride-confirm')).toBeVisible();
  await expect(page.getByTestId('btn-reset-ride-confirm')).toContainText('Confirm Reset');
  await expect(page.getByTestId('btn-reset-ride-confirm')).not.toContainText('Discard');

  const heightWhileResetArmed = await page
    .getByTestId('menu-reset-row')
    .evaluate((el) => el.getBoundingClientRect().height);
  expect(Math.abs(heightWhileResetArmed - heightBeforeResetArm)).toBeLessThanOrEqual(0.5);

  // Cancel aborts reset; Escape disarms reset.
  await page.getByTestId('btn-reset-ride-cancel').click();
  await expect(page.getByTestId('btn-reset-ride')).toBeVisible();
  await page.getByTestId('btn-reset-ride').click();
  await expect(page.getByTestId('btn-reset-ride-confirm')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('btn-reset-ride')).toBeVisible();

  // Back to Ride -> speed is still > 5.
  await page.getByTestId('btn-menu-back').click();
  await expect(page.getByTestId('lcd-menu')).toBeHidden();
  expect(Number.parseFloat(await page.getByTestId('val-speed').innerText())).toBeGreaterThan(5);

  // Coast to 0W, then open Ride Menu + arm & Confirm Reset -> speed returns to 0.0 km/h.
  await page.getByTestId('nav-settings').click();
  await page.getByRole('button', { name: 'Coast 0W' }).click();
  await page.getByTestId('nav-ride').click();
  await page.getByTestId('btn-toggle-menu').click();
  await page.getByTestId('btn-reset-ride').click();
  await page.getByTestId('btn-reset-ride-confirm').click();
  await expect(page.getByTestId('btn-reset-ride')).toBeVisible();
  await page.getByTestId('btn-menu-back').click();
  await expect(page.getByTestId('val-speed')).toContainText('0.0');
  await expect(page.getByTestId('val-speed-actual')).toHaveCount(0);

  // Combined #settings view: Sensors + Physics & Trainer + Preferences & Autosteer (no config path inside Preferences card).
  await page.getByTestId('nav-settings').click();
  await expect.poll(() => page.evaluate(() => window.location.hash)).toBe('#settings');
  await expect(page.locator('body')).not.toContainText('Autopilot');
  await expect(
    page.locator('section[aria-label="Preferences and autosteer settings"]'),
  ).not.toContainText('config.toml');

  await expect(page.locator('#ftp-w')).toHaveValue('250');
  await expect(page.getByTestId('val-ftp-wkg')).toContainText('3.33 W/kg');
  await page.locator('#ftp-w').focus();
  await page.locator('#ftp-w').fill('300');
  await page.locator('#ftp-w').dispatchEvent('change');
  await page.locator('#ftp-w').blur();
  await expect(page.locator('#ftp-w')).toHaveValue('300');
  await expect(page.getByTestId('val-ftp-wkg')).toContainText('4.00 W/kg');
  await page.locator('#ftp-w').focus();
  await page.locator('#ftp-w').fill('250');
  await page.locator('#ftp-w').dispatchEvent('change');
  await page.locator('#ftp-w').blur();
  await expect(page.locator('#ftp-w')).toHaveValue('250');

  // Segmented Display Units switches weight labels in #settings and speed/distance units in #ride.
  const segUnits = page.getByTestId('seg-units');
  await expect(segUnits.getByRole('button', { name: 'Metric' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await segUnits.getByRole('button', { name: 'Imperial' }).click();
  await expect(segUnits.getByRole('button', { name: 'Imperial' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await expect(page.locator('label[for="rider-weight"]')).toHaveText('Rider (lb)');
  await expect(page.getByTestId('active-bike-weight')).toContainText('lb');
  await page.getByTestId('nav-ride').click();
  await expect(page.getByTestId('val-speed')).toContainText('mph');
  await expect(page.getByTestId('val-distance')).toContainText('mi');

  await page.getByTestId('nav-settings').click();
  await segUnits.getByRole('button', { name: 'Metric' }).click();
  await expect(segUnits.getByRole('button', { name: 'Metric' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await expect(page.locator('label[for="rider-weight"]')).toHaveText('Rider (kg)');
  const metricRiderVal = await page.locator('#rider-weight').inputValue();
  expect(metricRiderVal).toMatch(/^\d+(?:\.\d)?$/);
  await expect(page.getByTestId('active-bike-weight')).toContainText('Endurex Aerobike');
  await expect(page.getByTestId('active-bike-weight')).toContainText('kg');
  await expect(page.getByTestId('active-bike-weight')).toContainText('CdA 0.36 m²');

  // Segmented Autosteer Mode switches cleanly.
  const segAutosteerMode = page.getByTestId('seg-autosteer-mode');
  await expect(segAutosteerMode.getByRole('button', { name: 'Native AI' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await segAutosteerMode.getByRole('button', { name: 'Road Follower' }).click();
  await expect(segAutosteerMode.getByRole('button', { name: 'Road Follower' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await segAutosteerMode.getByRole('button', { name: 'Native AI' }).click();
  await expect(segAutosteerMode.getByRole('button', { name: 'Native AI' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );

  // Reload preserves URL hash tab without localStorage.
  await page.reload();
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.locator('#ftp-w')).toBeVisible();

  // Native <dialog> hotkeys modal shows autosteer and humanized bike names.
  await page.getByRole('button', { name: 'Hotkeys' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText('Endurex Aerobike');
  await expect(dialog).toContainText('Toggle Bike Control');
  await expect(dialog).toContainText('Toggle autosteer');
  await expect(dialog).not.toContainText('autopilot');
  await expect(dialog).toContainText('\\');
  await expect(dialog).not.toContainText('NumPad');
  await page.getByRole('button', { name: 'Close' }).click();
  await expect(dialog).toBeHidden();

  expect(errors).toEqual([]);
});

test('Web Bluetooth pairs FTMS (with 0x11 writeback), HRM, and Sterzo handshake', async ({
  page,
}) => {
  /** @type {string[]} */
  const errors = [];
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(msg.text());
    }
  });

  await page.addInitScript(() => {
    /** @type {Record<string, number[][]>} */
    const writes = { ftms_cp: [], sterzo_cp: [] };
    /** @type {Record<string, (bytes: number[]) => void>} */
    const emitters = {};
    /** @type {Record<string, any>} */
    const devices = {};

    /**
     * @param {string | number} uuid
     * @param {{ notify?: boolean; indicate?: boolean; write?: boolean; emitKey?: string; writeKey?: string; onWrite?: (arr: number[]) => void }} [opts]
     */
    function makeChar(uuid, opts = {}) {
      const target = new EventTarget();
      /** @type {{ uuid: string; value: DataView | undefined; properties: { notify: boolean; indicate: boolean; write: boolean; writeWithoutResponse: boolean }; startNotifications(): Promise<any>; stopNotifications(): Promise<any>; writeValueWithResponse(data: Uint8Array | ArrayBufferView): Promise<void>; writeValue(data: Uint8Array | ArrayBufferView): Promise<void> } & EventTarget} */
      const ch = Object.assign(target, {
        uuid: String(uuid),
        value: /** @type {DataView | undefined} */ (undefined),
        properties: {
          notify: Boolean(opts.notify),
          indicate: Boolean(opts.indicate),
          write: Boolean(opts.write),
          writeWithoutResponse: false,
        },
        async startNotifications() {
          if (opts.emitKey) {
            emitters[opts.emitKey] = (bytes) => {
              ch.value = new DataView(new Uint8Array(bytes).buffer);
              ch.dispatchEvent(new Event('characteristicvaluechanged'));
            };
          }
          return ch;
        },
        async stopNotifications() {
          return ch;
        },
        /** @param {Uint8Array | ArrayBufferView} data */
        async writeValueWithResponse(data) {
          const arr = Array.from(
            data instanceof Uint8Array
              ? data
              : new Uint8Array(data.buffer, data.byteOffset, data.byteLength),
          );
          if (opts.writeKey) {
            writes[opts.writeKey].push(arr);
          }
          if (opts.onWrite) {
            opts.onWrite(arr);
          }
        },
        /** @param {Uint8Array | ArrayBufferView} data */
        async writeValue(data) {
          return ch.writeValueWithResponse(data);
        },
      });
      return ch;
    }

    /**
     * @param {string} id
     * @param {string} name
     * @param {string | number} serviceUuid
     * @param {Record<string, any>} chars
     */
    function makeDevice(id, name, serviceUuid, chars) {
      const target = new EventTarget();
      const gatt = {
        /** @type {any} */
        device: null,
        connected: false,
        async connect() {
          this.connected = true;
          return this;
        },
        disconnect() {
          if (!this.connected) return;
          this.connected = false;
          target.dispatchEvent(new Event('gattserverdisconnected'));
        },
        /** @param {string | number} req */
        async getPrimaryService(req) {
          if (String(req).toLowerCase() !== String(serviceUuid).toLowerCase()) {
            throw new Error(`Unexpected service ${req}`);
          }
          return {
            uuid: String(serviceUuid),
            /** @param {string | number} chUuid */
            async getCharacteristic(chUuid) {
              const key = String(chUuid).toLowerCase();
              if (!chars[key]) throw new Error(`Missing char ${chUuid}`);
              return chars[key];
            },
          };
        },
      };
      const dev = Object.assign(target, { id, name, gatt });
      gatt.device = dev;
      devices[id] = dev;
      return dev;
    }

    const ftmsDevice = makeDevice('ftms-1', 'Mock Kickr Core', 0x1826, {
      [String(0x2ad2)]: makeChar(0x2ad2, { notify: true, emitKey: 'ftms_data' }),
      [String(0x2ad9)]: makeChar(0x2ad9, { indicate: true, write: true, writeKey: 'ftms_cp' }),
    });

    const hrmDevice = makeDevice('hrm-1', 'Mock Polar H10', 0x180d, {
      [String(0x2a37)]: makeChar(0x2a37, { notify: true, emitKey: 'hrm_data' }),
    });

    const sterzoCpRead = makeChar('347b0032-7635-408b-8918-8ff3949ce592', {
      indicate: true,
      emitKey: 'sterzo_cp_read',
    });
    const sterzoDevice = makeDevice(
      'sterzo-1',
      'Mock Sterzo Smart',
      '347b0001-7635-408b-8918-8ff3949ce592',
      {
        '347b0030-7635-408b-8918-8ff3949ce592': makeChar('347b0030-7635-408b-8918-8ff3949ce592', {
          notify: true,
          emitKey: 'sterzo_angle',
        }),
        '347b0031-7635-408b-8918-8ff3949ce592': makeChar('347b0031-7635-408b-8918-8ff3949ce592', {
          write: true,
          writeKey: 'sterzo_cp',
          onWrite(arr) {
            if (arr[0] === 0x03 && arr[1] === 0x10) {
              queueMicrotask(() => emitters.sterzo_cp_read?.([0x03, 0x10, 0x34, 0x12]));
            }
            if (arr[0] === 0x03 && arr[1] === 0x11) {
              queueMicrotask(() => emitters.sterzo_cp_read?.([0x03, 0x11]));
            }
          },
        }),
        '347b0032-7635-408b-8918-8ff3949ce592': sterzoCpRead,
      },
    );

    Object.defineProperty(navigator, 'bluetooth', {
      configurable: true,
      value: {
        async requestDevice(/** @type {RequestDeviceOptions} */ opts) {
          const svc = opts?.filters?.[0]?.services?.[0];
          if (svc === 0x1826) return ftmsDevice;
          if (svc === 0x180d) return hrmDevice;
          if (svc === '347b0001-7635-408b-8918-8ff3949ce592') return sterzoDevice;
          throw new Error(`No fake device for ${svc}`);
        },
      },
    });

    // @ts-ignore
    window.__fakeBle = { writes, emitters, devices };
  });

  await page.goto('/#sensors');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  // Switch to Hardware mode to reveal WebBT pairing buttons.
  await page.getByTestId('btn-live-all').click();

  // Pair FTMS -> streams power/cadence, writes grade 0x11.
  await page.getByTestId('btn-pair-ftms').click();
  await expect(page.getByTestId('btn-disconnect-ftms')).toBeVisible();
  await expect(page.getByTestId('source-ftms')).toHaveText('WEBBT');

  await page.evaluate(() => {
    // 320 W, 94 RPM (188 * 0.5), 36.00 km/h (3600 * 0.01)
    const flags = 0x0004 | 0x0040;
    // @ts-ignore
    window.__fakeBle.emitters.ftms_data([
      flags & 0xff,
      (flags >>> 8) & 0xff,
      0x10,
      0x0e,
      0xbc,
      0x00,
      0x40,
      0x01,
    ]);
  });

  // Enable grade override -> +6% raw * 0.5 slope scale = +3.0% trainer grade (300 in 0x11 frame).
  await page.getByTestId('seg-grade-mode').getByRole('button', { name: 'Override' }).click();
  await page.locator('#mock-grade').fill('6');
  await page.locator('#mock-grade').dispatchEvent('input');
  await expect
    .poll(async () =>
      page.evaluate(() => {
        // @ts-ignore
        const writes = window.__fakeBle.writes.ftms_cp;
        const simFrames = writes.filter(
          (/** @type {number[]} */ w) => w.length === 7 && w[0] === 0x11,
        );
        return simFrames.at(-1) ?? null;
      }),
    )
    .toEqual([0x11, 0, 0, 0x2c, 0x01, 40, 44]);
  await page.getByTestId('seg-grade-mode').getByRole('button', { name: 'Live' }).click();

  // Pair HRM -> drives live heart rate independently.
  await page.getByTestId('btn-pair-hrm').click();
  await expect(page.getByTestId('source-hrm')).toHaveText('WEBBT');
  await page.evaluate(() => {
    // @ts-ignore
    window.__fakeBle.emitters.hrm_data([0x00, 162]);
  });

  // Pair Sterzo -> completes challenge-response handshake and drives steering angle.
  await page.getByTestId('btn-pair-sterzo').click();
  await expect(page.getByTestId('source-sterzo')).toHaveText('WEBBT');
  await expect
    .poll(async () =>
      page.evaluate(() => {
        // @ts-ignore
        return window.__fakeBle.writes.sterzo_cp;
      }),
    )
    .toEqual([
      [0x03, 0x10],
      [0x03, 0x11, 0xc3, 0xb2],
      [0x02, 0x02],
    ]);

  await page.evaluate(() => {
    const buf = new ArrayBuffer(4);
    new DataView(buf).setFloat32(0, -12.5, true);
    // @ts-ignore
    window.__fakeBle.emitters.sterzo_angle(Array.from(new Uint8Array(buf)));
  });

  // Jump to #ride and verify live values + quiet-dark silent nominal state (zero HUD status tokens!).
  await page.getByTestId('nav-ride').click();
  await expect(page.getByTestId('val-power')).toContainText('320');
  await expect(page.getByTestId('val-cadence')).toContainText('94');
  await expect(page.getByTestId('val-hr')).toContainText('162');
  await expect(page.getByTestId('val-steer')).toContainText('-12.5');
  await expect(page.getByTestId('hud-sensor-ftms')).toBeHidden();
  await expect(page.getByTestId('hud-sensor-hrm')).toBeHidden();
  await expect(page.getByTestId('hud-sensor-sterzo')).toBeHidden();
  await expect(page.getByTestId('hud-sensor-grade')).toBeHidden();
  await expect(page.getByTestId('nav-sensors-led')).toHaveAttribute('data-state', 'nominal');

  // Disconnect FTMS -> returns to Hardware Pair button and stops being WEBBT.
  await page.getByTestId('nav-settings').click();
  await page.getByTestId('btn-disconnect-ftms').click();
  await expect(page.getByTestId('btn-pair-ftms')).toBeVisible();
  await expect(page.getByTestId('source-ftms')).not.toHaveText('WEBBT');

  expect(errors).toEqual([]);
});

test('insecure context shows Web Bluetooth notice and disables Pair buttons', async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(window, 'isSecureContext', {
      configurable: true,
      value: false,
    });
  });

  await page.goto('/#settings');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await page.getByTestId('btn-live-all').click();
  await expect(page.getByTestId('webbt-notice')).toContainText('HTTPS');
  await expect(page.getByTestId('btn-pair-ftms')).toBeDisabled();
  await expect(page.getByTestId('btn-pair-hrm')).toBeDisabled();
  await expect(page.getByTestId('btn-pair-sterzo')).toBeDisabled();
});

test('responsive viewports have no horizontal overflow and capture screenshots', async ({
  page,
}) => {
  await page.goto('/#settings');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await page.getByTestId('btn-mock-all').click();
  await page.getByRole('button', { name: 'Sprint 450W' }).click();
  await page.getByTestId('seg-grade-mode').getByRole('button', { name: 'Override' }).click();
  await page.locator('#mock-grade').fill('7.5');
  await page.locator('#mock-grade').dispatchEvent('input');
  await page.locator('#mock-steer').fill('14');
  await page.locator('#mock-steer').dispatchEvent('input');

  // Capture #ride across desktop, tablet, and mobile viewports.
  await page.getByTestId('nav-ride').click();
  await expect(page.getByTestId('val-power')).toContainText('450');

  const rideViewports = [
    { name: 'ride-dual-pane', width: 1440, height: 900 },
    { name: 'ride-desktop', width: 1280, height: 800 },
    { name: 'ride-tablet', width: 820, height: 900 },
    { name: 'ride-mobile', width: 390, height: 844 },
    { name: 'ride-mobile-360', width: 360, height: 800 },
  ];

  let rideDesktopHeaderH = 0;

  for (const vp of rideViewports) {
    await page.setViewportSize({ width: vp.width, height: vp.height });
    await page.waitForTimeout(150);
    const metrics = await page.evaluate(() => {
      const allowed = new Set(['32px', '22px', '11px']);
      const badSizes = [];
      const fontSizes = new Set();
      for (const el of document.querySelectorAll(
        '[data-testid="head-unit-lcd"] .lcd-page-data *',
      )) {
        const s = getComputedStyle(el);
        if (s.display === 'none' || s.visibility === 'hidden' || el instanceof SVGElement) continue;
        const hasText = Array.from(el.childNodes).some(
          (n) => n.nodeType === Node.TEXT_NODE && (n.textContent ?? '').trim().length > 0,
        );
        if (hasText) {
          fontSizes.add(s.fontSize);
          if (!allowed.has(s.fontSize)) {
            badSizes.push(`${el.tagName}.${el.className}:${s.fontSize}`);
          }
        }
      }
      const primaryGaps = Array.from(
        document.querySelectorAll('.band-primary, .band-secondary'),
      ).map((el) => getComputedStyle(el).rowGap);
      const sizeOf = (/** @type {string} */ sel) => {
        const el = document.querySelector(sel);
        return el ? getComputedStyle(el).fontSize : '';
      };
      return {
        overflow: document.documentElement.scrollWidth - window.innerWidth,
        scrollHeight: document.documentElement.scrollHeight,
        headerHeight: document.querySelector('header.topbar')?.getBoundingClientRect().height ?? 0,
        powerRowHeight:
          document.querySelector('.lcd-band .band-label-row')?.getBoundingClientRect().height ?? 0,
        badSizes,
        uniqueSizes: Array.from(fontSizes).sort(),
        primaryGaps,
        powerSize: sizeOf('[data-testid="val-power"] .hw-num'),
        heartSize: sizeOf('[data-testid="val-hr"] .hw-num'),
        gradeSize: sizeOf('[data-testid="val-grade"] .hw-num'),
        elevSize: sizeOf('[data-testid="val-elev"] .hw-num'),
      };
    });
    expect(metrics.overflow, `${vp.name} horizontal overflow`).toBeLessThanOrEqual(0);
    expect(metrics.badSizes, `${vp.name} strict 32/22/11 LCD font sizes`).toEqual([]);
    expect(metrics.uniqueSizes, `${vp.name} exactly 3 font sizes`).toEqual([
      '11px',
      '22px',
      '32px',
    ]);
    expect(metrics.powerSize, `${vp.name} POWER hero size`).toBe('32px');
    expect(metrics.heartSize, `${vp.name} HEART hero size`).toBe('32px');
    expect(metrics.gradeSize, `${vp.name} GRADE val size`).toBe('22px');
    expect(metrics.elevSize, `${vp.name} ELEV val size`).toBe('22px');
    expect(metrics.primaryGaps, `${vp.name} label->value gap`).toEqual([
      '20px',
      '20px',
      '20px',
      '20px',
    ]);
    expect(
      metrics.powerRowHeight,
      `${vp.name} POWER label row stays single line`,
    ).toBeLessThanOrEqual(28);
    if (vp.name === 'ride-dual-pane') {
      await expect(page.getByTestId('lcd-side-map')).toBeVisible();
      await expect(page.getByTestId('ride-minimap')).toBeVisible();
      await expect(page.getByTestId('btn-toggle-page')).toHaveCount(0);
      const dualClip = await page.evaluate(() => {
        const lcd = document
          .querySelector('[data-testid="head-unit-lcd"]')
          ?.getBoundingClientRect();
        const strip = document.querySelector('.lcd-riding-strip')?.getBoundingClientRect();
        const steer = document.querySelector('[data-testid="band-steer"]')?.getBoundingClientRect();
        const hudRail = document.querySelector('.bezel-hud-rail')?.getBoundingClientRect();
        return {
          scrollHeight: document.documentElement.scrollHeight,
          lcdBottom: lcd?.bottom ?? 0,
          stripBottom: strip?.bottom ?? 0,
          steerBottom: steer?.bottom ?? 0,
          hudRailBottom: hudRail?.bottom ?? 0,
        };
      });
      expect(dualClip.stripBottom, 'dual-pane riding strip not clipped').toBeLessThanOrEqual(
        dualClip.lcdBottom + 0.5,
      );
      expect(dualClip.steerBottom, 'dual-pane STEER band not clipped').toBeLessThanOrEqual(
        dualClip.lcdBottom + 0.5,
      );
      expect(dualClip.scrollHeight, 'dual-pane 1440x900 fits above fold').toBeLessThanOrEqual(900);
      expect(dualClip.hudRailBottom, 'dual-pane IN-GAME HUD rail visible').toBeLessThanOrEqual(900);
    }
    if (vp.name === 'ride-desktop') {
      rideDesktopHeaderH = metrics.headerHeight;
      expect(metrics.scrollHeight, 'desktop #ride fits above the fold').toBeLessThanOrEqual(800);
    }
    if (vp.name === 'ride-mobile') {
      expect(metrics.headerHeight, 'mobile topbar stays compact').toBeLessThanOrEqual(116);
      expect(metrics.scrollHeight, 'mobile #ride fits single viewport').toBeLessThanOrEqual(844);
    }
    await page.screenshot({
      path: `${SCREENSHOT_DIR}/gtbikevi-${vp.name}.png`,
      fullPage: true,
    });
  }

  // Capture #ride Map Page and Ride Menu screenshots on desktop (1280x800).
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.getByTestId('btn-toggle-page').click();
  await expect(page.getByTestId('ride-minimap')).toBeVisible();
  await page.waitForTimeout(150);
  await page.screenshot({
    path: `${SCREENSHOT_DIR}/gtbikevi-ride-map-desktop.png`,
    fullPage: true,
  });
  await page.getByTestId('btn-toggle-menu').click();
  await expect(page.getByTestId('lcd-menu')).toBeVisible();
  await page.waitForTimeout(150);
  await page.screenshot({
    path: `${SCREENSHOT_DIR}/gtbikevi-ride-menu-desktop.png`,
    fullPage: true,
  });
  await page.getByTestId('btn-toggle-menu').click();
  await page.getByTestId('btn-toggle-page').click();

  // Capture #routes and #settings on desktop, tablet, and mobile with zero horizontal overflow.
  for (const tab of ['routes', 'settings']) {
    await page.getByTestId(`nav-${tab}`).click();
    for (const vp of [
      { name: `${tab}-desktop`, width: 1280, height: 800 },
      { name: `${tab}-tablet`, width: 820, height: 900 },
      { name: `${tab}-mobile`, width: 390, height: 844 },
    ]) {
      await page.setViewportSize({ width: vp.width, height: vp.height });
      await page.waitForTimeout(150);
      const metrics = await page.evaluate(() => {
        const frame = document.querySelector('[data-testid="routes-map-frame"]');
        const rect = frame?.getBoundingClientRect();
        return {
          overflow: document.documentElement.scrollWidth - window.innerWidth,
          scrollHeight: document.documentElement.scrollHeight,
          headerHeight:
            document.querySelector('header.topbar')?.getBoundingClientRect().height ?? 0,
          mapWidth: rect?.width ?? 0,
          mapHeight: rect?.height ?? 0,
        };
      });
      expect(metrics.overflow, `${vp.name} horizontal overflow`).toBeLessThanOrEqual(0);
      if (vp.name === 'routes-desktop') {
        expect(metrics.mapWidth, 'desktop #routes map fills viewport width').toBeGreaterThanOrEqual(
          1200,
        );
        expect(
          metrics.mapHeight,
          'desktop #routes map fills viewport height',
        ).toBeGreaterThanOrEqual(650);
        expect(metrics.scrollHeight, 'desktop #routes has zero outer scroll').toBeLessThanOrEqual(
          800,
        );
        expect(
          Math.abs(metrics.headerHeight - rideDesktopHeaderH),
          'topbar height matches #ride',
        ).toBeLessThanOrEqual(1);
      }
      if (vp.name === 'settings-desktop') {
        await expect(page.locator('.settings-hotkeys-disclosure')).toBeHidden();
      }
      if (vp.name === 'settings-mobile') {
        await expect(page.locator('.settings-hotkeys-disclosure')).toBeVisible();
      }
      await page.screenshot({
        path: `${SCREENSHOT_DIR}/gtbikevi-${vp.name}.png`,
        fullPage: true,
      });
    }
  }
});

test('interactive Bridge BLE scan and pick synchronizes across multiple web clients', async ({
  browser,
}) => {
  const ctxA = await browser.newContext();
  const ctxB = await browser.newContext();
  const pageA = await ctxA.newPage();
  const pageB = await ctxB.newPage();

  /** @type {string[]} */
  const errors = [];
  for (const p of [pageA, pageB]) {
    p.on('pageerror', (err) => errors.push(err.message));
    p.on('console', (msg) => {
      if (msg.type() === 'error') errors.push(msg.text());
    });
  }

  await pageA.goto('/#sensors');
  await pageB.goto('/#sensors');

  await expect(pageA.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(pageB.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(pageA.getByTestId('client-count')).toHaveText('2 CLIENTS');
  await expect(pageB.getByTestId('client-count')).toHaveText('2 CLIENTS');

  await pageA.getByTestId('btn-live-all').click();

  // Client A scans Bridge BLE -> both clients see the discovered peripherals.
  await pageA.getByTestId('btn-scan-ble').click();
  await expect(pageA.getByTestId('ble-device-sim-kickr')).toBeVisible();
  await expect(pageB.getByTestId('ble-device-sim-kickr')).toBeVisible();
  await expect(pageA.getByTestId('ble-device-sim-neo')).toBeVisible();
  await expect(pageA.getByTestId('ble-device-sim-polar')).toBeVisible();
  await expect(pageA.getByTestId('ble-device-sim-sterzo')).toBeVisible();

  // Client A connects Wahoo KICKR CORE (FTMS) and Polar H10 (HRM) via native bridge BLE.
  await pageA.getByTestId('btn-connect-native-ftms-sim-kickr').click();
  await pageA.getByTestId('btn-connect-native-hrm-sim-polar').click();

  for (const p of [pageA, pageB]) {
    await expect(p.getByTestId('source-ftms')).toHaveText('NATIVE');
    await expect(p.getByTestId('meta-ftms')).toHaveText('Wahoo KICKR CORE');
    await expect(p.getByTestId('btn-switch-native-ftms')).toBeVisible();
    await expect(p.getByTestId('btn-disconnect-native-ftms')).toBeVisible();

    await expect(p.getByTestId('source-hrm')).toHaveText('NATIVE');
    await expect(p.getByTestId('meta-hrm')).toHaveText('Polar H10');
    await expect(p.getByTestId('btn-switch-native-hrm')).toBeVisible();
  }

  // Client B checks #ride -> sees live native telemetry + silent nominal HUD tokens.
  await pageB.getByTestId('nav-ride').click();
  await expect(pageB.getByTestId('val-power')).toContainText('275');
  await expect(pageB.getByTestId('val-cadence')).toContainText('90');
  await expect(pageB.getByTestId('val-hr')).toContainText('154');
  await expect(pageB.getByTestId('hud-sensor-ftms')).toBeHidden();
  await expect(pageB.getByTestId('hud-sensor-hrm')).toBeHidden();

  // Client B returns to #settings and clears the scan tray -> clears on Client A too.
  await pageB.getByTestId('nav-settings').click();
  await pageB.getByTestId('btn-clear-scan').click();
  await expect(pageA.getByTestId('ble-scan-tray')).toBeHidden();

  // Client B disconnects native FTMS -> both clients return to IDLE with Auto-Scan (OFF on #ride).
  await pageB.getByTestId('btn-disconnect-native-ftms').click();
  for (const p of [pageA, pageB]) {
    await expect(p.getByTestId('source-ftms')).toHaveText('IDLE');
    await expect(p.getByTestId('btn-native-auto-ftms')).toBeVisible();
  }
  await pageA.getByTestId('nav-ride').click();
  await expect(pageA.getByTestId('hud-sensor-ftms')).toHaveText('OFF');
  await expect(pageA.getByTestId('hud-sensor-ftms')).toHaveClass(/is-off/);
  await pageA.getByTestId('nav-settings').click();

  // Client B enables Mock Sterzo and sets +18° -> Client A mirrors immediately.
  await pageB.getByTestId('seg-mode-sterzo').getByRole('button', { name: 'Mock' }).click();
  await pageB.locator('#mock-steer').fill('18');
  await pageB.locator('#mock-steer').dispatchEvent('input');
  await expect(pageA.getByTestId('drawer-mock-sterzo')).toBeVisible();
  await pageA.getByTestId('nav-ride').click();
  await expect(pageA.getByTestId('val-steer')).toContainText('+18.0');

  await ctxA.close();
  await ctxB.close();
  expect(errors).toEqual([]);
});

test('multi-client WebBT ownership, remote release, and tab-close cleanup', async ({ browser }) => {
  const ctxA = await browser.newContext();
  const ctxB = await browser.newContext();
  const pageA = await ctxA.newPage();
  const pageB = await ctxB.newPage();

  /** @type {string[]} */
  const errors = [];
  for (const p of [pageA, pageB]) {
    p.on('pageerror', (err) => errors.push(err.message));
    p.on('console', (msg) => {
      if (msg.type() === 'error') errors.push(msg.text());
    });
  }

  // Give Client A a virtual WebBT FTMS trainer.
  await pageA.addInitScript(() => {
    const target = new EventTarget();
    /** @type {{ uuid: string; value: DataView | undefined; properties: { notify: boolean; indicate: boolean; write: boolean; writeWithoutResponse: boolean }; startNotifications(): Promise<any>; stopNotifications(): Promise<any>; writeValueWithResponse(): Promise<void>; writeValue(): Promise<void> } & EventTarget} */
    const bikeData = Object.assign(new EventTarget(), {
      uuid: String(0x2ad2),
      value: /** @type {DataView | undefined} */ (undefined),
      properties: { notify: true, indicate: false, write: false, writeWithoutResponse: false },
      async startNotifications() {
        return bikeData;
      },
      async stopNotifications() {
        return bikeData;
      },
      async writeValueWithResponse() {},
      async writeValue() {},
    });
    const gatt = {
      /** @type {any} */
      device: null,
      connected: false,
      async connect() {
        this.connected = true;
        return this;
      },
      disconnect() {
        if (!this.connected) return;
        this.connected = false;
        target.dispatchEvent(new Event('gattserverdisconnected'));
      },
      async getPrimaryService() {
        return {
          uuid: String(0x1826),
          /** @param {string | number} chUuid */
          async getCharacteristic(chUuid) {
            if (String(chUuid) === String(0x2ad2)) return bikeData;
            throw new Error(`Missing ${chUuid}`);
          },
        };
      },
    };
    const dev = Object.assign(target, { id: 'mc-ftms', name: 'Tab A Kickr', gatt });
    gatt.device = dev;

    Object.defineProperty(navigator, 'bluetooth', {
      configurable: true,
      value: {
        async requestDevice() {
          return dev;
        },
      },
    });

    // @ts-ignore
    window.__mcBle = { dev, bikeData };
  });

  await pageA.goto('/#sensors');
  await pageB.goto('/#sensors');
  await expect(pageA.getByTestId('client-count')).toHaveText('2 CLIENTS');
  await expect(pageB.getByTestId('client-count')).toHaveText('2 CLIENTS');
  await pageA.getByTestId('btn-live-all').click();

  // Client A pairs FTMS via WebBT.
  await pageA.getByTestId('btn-pair-ftms').click();
  await expect(pageA.getByTestId('source-ftms')).toHaveText('WEBBT');
  await expect(pageA.getByTestId('meta-ftms')).toContainText('this tab');
  await expect(pageA.getByTestId('btn-disconnect-ftms')).toBeVisible();

  // Client B sees ownership belongs to another tab and shows Release button.
  await expect(pageB.getByTestId('source-ftms')).toHaveText('WEBBT');
  await expect(pageB.getByTestId('meta-ftms')).toContainText('another tab');
  await expect(pageB.getByTestId('btn-release-webbt-ftms')).toBeVisible();

  // Client B clicks Release -> Client A drops GATT cleanly and stays released.
  await pageB.getByTestId('btn-release-webbt-ftms').click();
  await expect
    .poll(async () =>
      pageA.evaluate(() => {
        // @ts-ignore
        return window.__mcBle.dev.gatt.connected;
      }),
    )
    .toBe(false);
  await expect(pageA.getByTestId('notice-ftms')).toContainText('Released');
  await expect(pageB.getByTestId('source-ftms')).not.toHaveText('WEBBT');
  await expect(pageA.getByTestId('source-ftms')).not.toHaveText('WEBBT');

  // Client A re-pairs and closes its tab -> Client B sees 1 client and WebBT cleared.
  await pageA.getByTestId('btn-pair-ftms').click();
  await expect(pageB.getByTestId('source-ftms')).toHaveText('WEBBT');
  await pageA.close();
  await expect(pageB.getByTestId('client-count')).toBeHidden();
  await expect(pageB.getByTestId('source-ftms')).not.toHaveText('WEBBT');

  await ctxA.close();
  await ctxB.close();
  expect(errors).toEqual([]);
});

test('Routes builder, snap/save/activate/delete, Route-Mode distance cell, and egocentric minimap', async ({
  page,
}) => {
  /** @type {string[]} */
  const errors = [];
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(msg.text());
    }
  });

  await page.goto('/#routes');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('routes-maplibre')).toBeVisible();
  await expect(page.locator('.routes-maplibre-host canvas.maplibregl-canvas')).toBeVisible();
  await expect(page.locator('body')).not.toContainText('NODES');
  await expect(page.getByTestId('route-profile-chart')).toBeHidden();

  // Starts in calm view mode: clicking the map must NOT drop pins.
  await expect(page.getByTestId('routes-view-bar')).toBeVisible();
  const mapEl = page.locator('.routes-maplibre-host');
  const box = await mapEl.boundingBox();
  expect(box).not.toBeNull();
  if (box) {
    expect(box.width).toBeGreaterThanOrEqual(1200);
    expect(box.height).toBeGreaterThanOrEqual(650);
    await page.mouse.click(box.x + box.width * 0.38, box.y + box.height * 0.42);
  }
  await expect(page.locator('.map-anchor-pin')).toHaveCount(0);

  // Enter edit mode via New Route and plot three points on the full-bleed interactive map.
  await page.getByTestId('btn-new-route').click();
  await expect(page.getByTestId('routes-view-bar')).toHaveCount(0);
  await expect(page.getByTestId('btn-exit-edit')).toBeVisible();
  if (box) {
    await page.mouse.click(box.x + box.width * 0.38, box.y + box.height * 0.42);
    await page.mouse.click(box.x + box.width * 0.52, box.y + box.height * 0.48);
    await page.mouse.click(box.x + box.width * 0.62, box.y + box.height * 0.56);
  }

  await expect(page.getByTestId('route-profile-stats')).toBeVisible();
  await expect(page.getByTestId('route-points-section')).toContainText('ROUTE POINTS');
  await expect(page.getByTestId('route-points-list')).toBeVisible();
  await expect(page.getByTestId('route-point-0')).toContainText('Start');
  await expect(page.getByTestId('route-point-2')).toContainText('Finish');

  // Exercise Route Points reorder and single-point removal.
  await page.getByTestId('btn-point-up-2').click();
  await page.getByTestId('btn-point-remove-1').click();
  await expect(page.getByTestId('route-point-2')).toHaveCount(0);
  await expect(page.getByTestId('route-point-1')).toContainText('Finish');

  // Toggle Loop and Reverse switches cleanly.
  await page.getByTestId('seg-route-loop').getByRole('button', { name: 'Loop' }).click();
  await expect(
    page.getByTestId('seg-route-loop').getByRole('button', { name: 'Loop' }),
  ).toHaveAttribute('aria-pressed', 'true');
  await page.getByTestId('seg-route-reverse').getByRole('button', { name: 'Reverse' }).click();
  await expect(
    page.getByTestId('seg-route-reverse').getByRole('button', { name: 'Reverse' }),
  ).toHaveAttribute('aria-pressed', 'true');

  // Name the draft -> verify it survives switching to #ride and back AND full page reload!
  await page.getByTestId('input-route-name').fill('Vice Beach Test Loop');
  await page.getByTestId('nav-ride').click();
  await expect(page.getByTestId('val-power')).toBeVisible();
  await page.getByTestId('nav-routes').click();
  await expect(page.getByTestId('input-route-name')).toHaveValue('Vice Beach Test Loop');
  await expect(page.getByTestId('route-point-0')).toContainText('Start');
  await expect(page.getByTestId('route-point-1')).toContainText('Finish');
  await expect(page.getByTestId('route-profile-stats')).toBeVisible();

  await page.reload();
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('input-route-name')).toHaveValue('Vice Beach Test Loop');
  await expect(page.getByTestId('route-point-0')).toContainText('Start');
  await expect(page.getByTestId('route-point-1')).toContainText('Finish');
  await expect(page.getByTestId('route-profile-stats')).toBeVisible();

  // Save the route -> saves AND exits Edit mode cleanly, appearing in Saved Routes with 2D shape silhouette.
  await page.getByTestId('btn-route-save').click();
  await expect(page.getByTestId('routes-view-bar')).toBeVisible();
  await expect(page.getByTestId('saved-routes-list')).toContainText('Vice Beach Test Loop');
  await expect(page.locator('.route-shape-thumb').first()).toBeVisible();

  // Start the route -> pins active route in Saved Routes (no duplicate banner), shows progress bar.
  const startBtn = page.locator('[data-testid^="btn-route-start-"]').first();
  await startBtn.click();
  await expect(page.getByTestId('routes-active-banner')).toHaveCount(0);
  await expect(page.getByTestId('routes-active-progress')).toBeVisible();
  await expect(page.getByTestId('route-active-progress-bar')).toBeVisible();
  await expect(page.getByTestId('saved-routes-list')).toContainText('Vice Beach Test Loop');

  // View mode shows live rider progress cursor on active route profile and cleared draft storage.
  await expect(page.getByTestId('routes-view-bar')).toBeVisible();
  await expect(page.getByTestId('route-profile-progress-cursor')).toBeVisible();
  const storedAfterDone = await page.evaluate(() =>
    window.localStorage.getItem('gtbikevi.routeDraft.v1'),
  );
  expect(storedAfterDone).toBeNull();

  // Mobile #routes: Elevation Profile docks visibly between map and sheet inside 844px viewport, and Saved Routes h2 stays accessible.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(150);
  const mobileSavedHeadingVisible = await page.evaluate(() => {
    const h2 = document.querySelector('.routes-float-saved h2');
    if (!h2) return false;
    return (
      getComputedStyle(h2).display !== 'none' &&
      getComputedStyle(h2.parentElement ?? h2).display !== 'none'
    );
  });
  expect(mobileSavedHeadingVisible, 'mobile #routes Saved Routes h2 remains in a11y tree').toBe(
    true,
  );
  const mobileProfileRect = await page
    .locator('.routes-float-profile')
    .evaluate((el) => el.getBoundingClientRect().toJSON());
  expect(
    mobileProfileRect.bottom,
    'mobile #routes elevation profile fits inside 844px',
  ).toBeLessThanOrEqual(844);
  expect(mobileProfileRect.height, 'mobile #routes elevation profile is visible').toBeGreaterThan(
    60,
  );
  const activeCardMetrics = await page.evaluate(() => {
    const card = document.querySelector('.route-card.is-active');
    const prog = card?.querySelector('.route-active-progress');
    if (!card || !prog) return null;
    return {
      cardHeight: card.getBoundingClientRect().height,
      cardText: card.textContent ?? '',
      progHeight: prog.getBoundingClientRect().height,
    };
  });
  expect(activeCardMetrics).not.toBeNull();
  expect(activeCardMetrics?.cardHeight ?? 999).toBeLessThanOrEqual(124);
  expect(activeCardMetrics?.cardText ?? '').not.toContain('WP');
  expect(activeCardMetrics?.progHeight ?? 999).toBeLessThanOrEqual(18);
  await page.setViewportSize({ width: 1280, height: 800 });

  await page.getByTestId('nav-ride').click();
  await expect(page.getByTestId('hud-route-name')).toHaveText('Vice Beach Test Loop');
  await expect(page.getByTestId('val-distance-left')).toContainText('LEFT');
  await expect(page.getByTestId('val-route-wp')).toHaveCount(0);
  await expect(page.getByTestId('cell-distance')).not.toContainText('WP');
  await expect(page.getByTestId('route-sparkline')).toBeVisible();

  // Flip LCD to Map Page -> egocentric minimap fills LCD with live route overlay strip (no WP noise).
  await page.getByTestId('btn-toggle-page').click();
  await expect(page.getByTestId('ride-minimap')).toBeVisible();
  await expect(page.getByTestId('lcd-map-hud-strip')).toContainText('ROUTE');
  await expect(page.getByTestId('lcd-map-hud-strip')).not.toContainText('WP');
  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(100);
  const hudStripMetrics = await page.evaluate(() => {
    const strip = document.querySelector('[data-testid="lcd-map-hud-strip"]');
    if (!strip) return null;
    const cells = Array.from(strip.querySelectorAll('.map-hud-cell')).map((c) => {
      const r = c.getBoundingClientRect();
      return { left: r.left, right: r.right };
    });
    let overlap = false;
    for (let i = 1; i < cells.length; i += 1) {
      if (cells[i].left < cells[i - 1].right - 0.5) overlap = true;
    }
    return { scrollWidth: strip.scrollWidth, clientWidth: strip.clientWidth, overlap };
  });
  expect(hudStripMetrics).not.toBeNull();
  expect(hudStripMetrics?.scrollWidth ?? 999).toBeLessThanOrEqual(
    (hudStripMetrics?.clientWidth ?? 0) + 0.5,
  );
  expect(hudStripMetrics?.overlap).toBe(false);
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.getByTestId('btn-toggle-page').click();
  await expect(page.getByTestId('ride-minimap')).toBeHidden();

  // Verify zero horizontal overflow and aligned DIST/TIME cells on Route-Mode #ride at 390x844 mobile.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(100);
  const mobileOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(mobileOverflow).toBeLessThanOrEqual(0);
  const rideAlign = await page.evaluate(() => {
    const routeCell = document.querySelector('.lcd-cell.is-route');
    const timeCell = routeCell?.nextElementSibling;
    if (!routeCell || !timeCell) return null;
    const routeLabelRow = routeCell.querySelector('.cell-label-row');
    const timeLabelRow = timeCell.querySelector('.cell-label-row');
    const routeVal = routeCell.querySelector('.hw-val-row');
    const timeVal = timeCell.querySelector('.hw-val-row');
    const routePrefix = routeCell.querySelector('.hw-route-prefix');
    const routeLink = routeCell.querySelector('.route-name-link');
    const timeLabel = timeCell.querySelector('.r-label');
    const stopBtn = routeCell.querySelector('.hud-route-stop');
    const stopTxt = routeCell.querySelector('.hw-stop-txt');
    const spark = routeCell.querySelector('[data-testid="route-sparkline"]');
    if (
      !routeLabelRow ||
      !timeLabelRow ||
      !routeVal ||
      !timeVal ||
      !routePrefix ||
      !routeLink ||
      !timeLabel ||
      !stopBtn ||
      !stopTxt ||
      !spark
    ) {
      return null;
    }
    const linkStyle = getComputedStyle(routeLink);
    const stopRect = stopBtn.getBoundingClientRect();
    const stopTxtRect = stopTxt.getBoundingClientRect();
    const prefixRect = routePrefix.getBoundingClientRect();
    const linkRect = routeLink.getBoundingClientRect();
    const timeLblRect = timeLabel.getBoundingClientRect();
    const stopPadTop = stopTxtRect.top - stopRect.top;
    const stopPadBot = stopRect.bottom - stopTxtRect.bottom;
    return {
      labelRowTopDiff: Math.abs(
        routeLabelRow.getBoundingClientRect().top - timeLabelRow.getBoundingClientRect().top,
      ),
      valTopDiff: Math.abs(
        routeVal.getBoundingClientRect().top - timeVal.getBoundingClientRect().top,
      ),
      valBottomDiff: Math.abs(
        routeVal.getBoundingClientRect().bottom - timeVal.getBoundingClientRect().bottom,
      ),
      stopHeight: stopRect.height,
      stopPadTop,
      stopPadBot,
      stopPadDiff: Math.abs(stopPadTop - stopPadBot),
      stopToPrefixBottomDiff: Math.abs(stopTxtRect.bottom - prefixRect.bottom),
      stopToLinkBottomDiff: Math.abs(stopTxtRect.bottom - linkRect.bottom),
      stopToTimeBottomDiff: Math.abs(stopTxtRect.bottom - timeLblRect.bottom),
      prefixToTimeBottomDiff: Math.abs(prefixRect.bottom - timeLblRect.bottom),
      stopClippedTop: stopRect.top < routeCell.getBoundingClientRect().top,
      sparkHeight: spark.getBoundingClientRect().height,
      sparkTop: spark.getBoundingClientRect().top,
      valBottom: routeVal.getBoundingClientRect().bottom,
      linkBottom: linkRect.bottom,
      valTop: routeVal.getBoundingClientRect().top,
      linkOverflow: linkStyle.overflow,
      linkTextOverflow: linkStyle.textOverflow,
      linkWhiteSpace: linkStyle.whiteSpace,
    };
  });
  expect(rideAlign).not.toBeNull();
  expect(rideAlign?.labelRowTopDiff).toBeLessThanOrEqual(2);
  expect(rideAlign?.valTopDiff).toBeLessThanOrEqual(2);
  expect(rideAlign?.valBottomDiff).toBeLessThanOrEqual(2);
  expect(rideAlign?.stopHeight).toBeGreaterThanOrEqual(10);
  expect(rideAlign?.stopHeight).toBeLessThanOrEqual(20);
  expect(rideAlign?.stopClippedTop, 'STOP pill is not clipped by cell top edge').toBe(false);
  expect(
    rideAlign?.stopPadDiff,
    `STOP top/bottom padding balanced (${rideAlign?.stopPadTop.toFixed(2)} vs ${rideAlign?.stopPadBot.toFixed(2)})`,
  ).toBeLessThanOrEqual(0.5);
  expect(rideAlign?.stopToPrefixBottomDiff, 'STOP baseline aligns with DIST ·').toBeLessThanOrEqual(
    1,
  );
  expect(
    rideAlign?.stopToLinkBottomDiff,
    'STOP baseline aligns with route name',
  ).toBeLessThanOrEqual(1);
  expect(
    rideAlign?.stopToTimeBottomDiff,
    'STOP baseline aligns with TIME label',
  ).toBeLessThanOrEqual(1);
  expect(
    rideAlign?.prefixToTimeBottomDiff,
    'DIST · baseline aligns with TIME label',
  ).toBeLessThanOrEqual(1);
  const routeCellBox = await page.locator('.lcd-cell.is-route').boundingBox();
  if (routeCellBox) {
    await page.screenshot({
      path: `${SCREENSHOT_DIR}/gtbikevi-route-stop-pill.png`,
      clip: {
        x: Math.max(0, routeCellBox.x - 4),
        y: Math.max(0, routeCellBox.y - 4),
        width: Math.min(390, routeCellBox.width + 8),
        height: Math.min(200, routeCellBox.height + 8),
      },
    });
  }
  expect(rideAlign?.sparkHeight).toBeLessThanOrEqual(16);
  expect(rideAlign?.valBottom ?? 999).toBeLessThanOrEqual((rideAlign?.sparkTop ?? 0) + 1);
  expect(rideAlign?.linkBottom ?? 999).toBeLessThanOrEqual((rideAlign?.valTop ?? 0) + 0.5);
  expect(rideAlign?.linkOverflow).toBe('hidden');
  expect(rideAlign?.linkTextOverflow).toBe('ellipsis');
  expect(rideAlign?.linkWhiteSpace).toBe('nowrap');
  await page.setViewportSize({ width: 1280, height: 800 });

  // Stop the route directly from the #ride Head Unit.
  await page.getByTestId('btn-hud-stop-route').click();
  await expect(page.getByTestId('hud-route-name')).toBeHidden();

  // Return to #routes and verify Edit enters edit mode (no Clear button), Cancel discards draft, and Delete works.
  await page.getByTestId('nav-routes').click();
  await page.locator('[data-testid^="btn-route-load-"]').first().click();
  await expect(page.getByTestId('btn-exit-edit')).toBeVisible();
  await expect(page.getByTestId('btn-exit-edit')).toHaveText('Cancel');
  await expect(page.getByTestId('btn-route-save')).toHaveText('Save');
  await expect(page.getByTestId('btn-route-clear')).toHaveCount(0);
  await expect(page.getByTestId('input-route-name')).toHaveValue('Vice Beach Test Loop');

  // Clicking Cancel explicitly discards the draft and returns to view mode.
  await page.getByTestId('btn-exit-edit').click();
  await expect(page.getByTestId('routes-view-bar')).toBeVisible();
  const storedDraft = await page.evaluate(() =>
    window.localStorage.getItem('gtbikevi.routeDraft.v1'),
  );
  expect(storedDraft).toBeNull();

  // Exercise 2-step guarded Delete.
  const deleteBtn = page.locator('[data-testid^="btn-route-delete-"]').first();
  await deleteBtn.click();
  const cancelBtn = page.locator('[data-testid^="btn-route-delete-cancel-"]').first();
  await expect(cancelBtn).toBeVisible();
  await cancelBtn.click();
  await expect(page.getByTestId('saved-routes-list')).toContainText('Vice Beach Test Loop');

  await deleteBtn.click();
  const confirmBtn = page.locator('[data-testid^="btn-route-delete-confirm-"]').first();
  await confirmBtn.click();
  await expect(page.getByTestId('saved-routes-empty')).toBeVisible();

  await expect(page.getByTestId('routes-view-bar')).toBeVisible();

  expect(errors).toEqual([]);
});

test('Routes drag anchor then click appends third point cleanly', async ({ page }) => {
  /** @type {string[]} */
  const errors = [];
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(msg.text());
    }
  });

  await page.goto('/#routes');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('routes-maplibre')).toBeVisible();

  // Enter edit mode before plotting.
  await page.getByTestId('btn-new-route').click();

  const mapEl = page.locator('.routes-maplibre-host');
  const box = await mapEl.boundingBox();
  expect(box).not.toBeNull();
  if (!box) return;

  // Plot 2 points on the map.
  await page.mouse.click(box.x + box.width * 0.4, box.y + box.height * 0.44);
  await page.mouse.click(box.x + box.width * 0.56, box.y + box.height * 0.5);
  await expect(page.getByTestId('route-point-0')).toBeVisible();
  await expect(page.getByTestId('route-point-1')).toBeVisible();
  await expect(page.getByTestId('route-point-2')).toHaveCount(0);

  // Drag point 1 (index 0) to a new position and verify it actually moved.
  const handle0 = page.locator('.map-anchor-pin').first();
  const beforeTransform = await handle0.evaluate((el) => el.style.transform);
  const hBox = await handle0.boundingBox();
  expect(hBox).not.toBeNull();
  if (!hBox) return;

  const startX = hBox.x + hBox.width / 2;
  const startY = hBox.y + hBox.height / 2;
  await page.mouse.move(startX, startY);
  await page.mouse.down();
  await page.mouse.move(startX - 48, startY - 36, { steps: 5 });
  await page.mouse.up();

  await expect.poll(() => handle0.evaluate((el) => el.style.transform)).not.toBe(beforeTransform);

  // Wait past the 250 ms just-committed cooldown, then click the map to append point 3.
  await page.waitForTimeout(300);
  await page.mouse.click(box.x + box.width * 0.66, box.y + box.height * 0.58);
  await expect(page.getByTestId('route-point-2')).toBeVisible();
  await expect(page.getByTestId('route-point-2')).toContainText('Finish');

  expect(errors).toEqual([]);
});

test('Routes road-graph overlay toggle caches payload, shows legend, and renders surface breakdown', async ({
  page,
}) => {
  /** @type {string[]} */
  const errors = [];
  let roadsFetches = 0;

  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(msg.text());
    }
  });

  await page.route('**/api/map/roads', async (route) => {
    roadsFetches += 1;
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        has_meta: true,
        classes: ['paved', 'highway', 'dirt', 'tunnel', 'rail'],
        lines: {
          paved: [[-4000, -1000, -1000, 1000, 500, 1200]],
          highway: [[-6000, 0, -2000, 2000]],
          dirt: [[-3000, -2000, -500, -500]],
          tunnel: [[-1000, 1000, 200, 1100]],
          rail: [[-5000, -2500, 1000, -2500]],
        },
      }),
    });
  });

  await page.route('**/api/routes/snap', async (route) => {
    const req = route.request().postDataJSON();
    const anchors = Array.isArray(req?.anchors) ? req.anchors : [];
    const mapped = anchors.map(
      (/** @type {{ x: number; y: number }} */ a, /** @type {number} */ i) => ({
        x: a.x,
        y: a.y,
        z: 10 + i * 25,
      }),
    );
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        anchors: mapped,
        waypoints: mapped.map((/** @type {{ x: number; y: number; z: number }} */ p) => ({
          x: p.x,
          y: p.y,
          z: p.z,
          radius_m: 18,
        })),
        geometry: mapped,
        total_distance_m: 1000,
        elev_gain_m: 25,
        profile_samples: [20, 220],
        surface: {
          paved_m: 680,
          highway_m: 80,
          dirt_m: 240,
          tunnel_m: 0,
          rail_m: 0,
        },
        surface_spans: [
          { start_m: 0, end_m: 680, class: 0 },
          { start_m: 680, end_m: 920, class: 2 },
          { start_m: 920, end_m: 1000, class: 1 },
        ],
        snapped_to_graph: true,
      }),
    });
  });

  await page.route('**/api/routes', async (route) => {
    if (route.request().method() !== 'GET') {
      await route.continue();
      return;
    }
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        active_id: null,
        graph_loaded: true,
        routes: [
          {
            id: 'surf-demo',
            name: 'Coastal Gravel Mix',
            description: '',
            loop_route: false,
            reverse: false,
            waypoint_count: 2,
            anchor_count: 2,
            total_distance_m: 1000,
            elev_gain_m: 25,
            profile_samples: [20, 120, 220],
            surface: {
              paved_m: 720,
              highway_m: 0,
              dirt_m: 280,
              tunnel_m: 0,
              rail_m: 0,
            },
            updated_at_unix_s: 1700000000,
          },
        ],
      }),
    });
  });

  await page.goto('/#routes');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('routes-maplibre')).toBeVisible();

  // Saved route card renders compact surface bar with full breakdown tooltip & accessible label.
  await expect(page.getByTestId('route-card-surface-surf-demo')).toHaveAttribute(
    'title',
    '72% Paved · 28% Dirt',
  );
  await expect(page.getByTestId('route-card-surface-surf-demo')).toHaveAttribute(
    'aria-label',
    '72% Paved · 28% Dirt',
  );

  // Open Layers popover -> toggle Roads overlay on -> legend and MapLibre road layers appear; fetched once.
  await page.getByTestId('btn-map-layers').click();
  await expect(page.getByTestId('map-layers-popover')).toBeVisible();
  const toggleBtn = page.getByTestId('toggle-roads-layer');
  await expect(toggleBtn).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByTestId('roads-legend')).toBeHidden();
  const readRoadLayerState = () =>
    page.evaluate(() => {
      const rv = /** @type {any} */ (document.querySelector('gtb-routes-view'));
      const map = rv?.mapInstance;
      if (!map) return null;
      return {
        highwayVis: map.getLayoutProperty('road-graph-highway', 'visibility'),
        dirtVis: map.getLayoutProperty('road-graph-dirt', 'visibility'),
        dirtColor: map.getPaintProperty('road-graph-dirt', 'line-color'),
        pavedColor: map.getPaintProperty('road-graph-paved', 'line-color'),
      };
    });
  await expect.poll(readRoadLayerState).toMatchObject({ dirtVis: 'none' });

  await toggleBtn.click();
  await expect(toggleBtn).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('roads-legend')).toBeVisible();
  await expect(page.getByTestId('roads-legend')).toContainText('Highway');
  await expect(page.getByTestId('roads-legend')).toContainText('Paved');
  await expect(page.getByTestId('roads-legend')).toContainText('Dirt');
  await expect(page.getByTestId('roads-legend')).toContainText('Tunnel');
  await expect(page.getByTestId('roads-legend')).toContainText('Rail');
  await expect.poll(readRoadLayerState).toMatchObject({
    highwayVis: 'visible',
    dirtVis: 'visible',
    dirtColor: '#c48b6c',
  });
  await expect(page.locator('[data-road-legend="dirt"] line')).toHaveAttribute('stroke', '#c48b6c');
  expect(roadsFetches).toBe(1);

  // Switch to Day theme -> dirt surface and legend swatch deepen to high-contrast sienna #8f4a2a on frosted daylight popover.
  await page.getByTestId('seg-map-theme').getByRole('button', { name: 'Day' }).click();
  await expect(page.getByTestId('roads-legend')).toHaveAttribute('data-map-theme', 'day');
  const dayLegendBg = await page
    .getByTestId('map-layers-popover')
    .evaluate((el) => getComputedStyle(el).backgroundColor);
  expect(dayLegendBg).toContain('244, 241, 234');
  await expect.poll(readRoadLayerState).toMatchObject({
    dirtColor: '#8f4a2a',
    pavedColor: '#4b6584',
  });
  await expect(page.locator('[data-road-legend="dirt"] line')).toHaveAttribute('stroke', '#8f4a2a');
  await expect(page.locator('[data-road-legend="highway"] line')).toHaveAttribute(
    'stroke',
    '#c93b32',
  );
  await page.getByTestId('seg-map-theme').getByRole('button', { name: 'Night' }).click();
  await expect.poll(readRoadLayerState).toMatchObject({ dirtColor: '#c48b6c' });
  await expect(page.locator('[data-road-legend="dirt"] line')).toHaveAttribute('stroke', '#c48b6c');

  // Toggle off and back on -> memoized cache prevents duplicate /api/map/roads fetch.
  await toggleBtn.click();
  await expect(toggleBtn).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByTestId('roads-legend')).toBeHidden();
  await expect.poll(readRoadLayerState).toMatchObject({ dirtVis: 'none' });

  await toggleBtn.click();
  await expect(toggleBtn).toHaveAttribute('aria-pressed', 'true');
  await expect.poll(readRoadLayerState).toMatchObject({ dirtVis: 'visible' });
  expect(roadsFetches).toBe(1);
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('map-layers-popover')).toBeHidden();

  // Plot two points -> Elevation profile card displays surface strip and summary breakdown.
  await page.getByTestId('btn-new-route').click();
  const mapEl = page.locator('.routes-maplibre-host');
  const box = await mapEl.boundingBox();
  expect(box).not.toBeNull();
  if (box) {
    await page.mouse.click(box.x + box.width * 0.4, box.y + box.height * 0.44);
    await page.mouse.click(box.x + box.width * 0.56, box.y + box.height * 0.5);
  }
  await expect(page.getByTestId('route-surface-summary')).toBeVisible();
  await expect(page.locator('.route-surface-bar')).toHaveCount(0);
  await expect(page.getByTestId('route-surface-summary')).toContainText('68% Paved');
  await expect(page.getByTestId('route-surface-summary')).toContainText('24% Dirt');
  await expect(page.getByTestId('route-surface-summary')).toContainText('8% Highway');
  await expect(page.getByTestId('route-profile-surface-strip')).toBeVisible();
  await expect(page.locator('[data-testid="route-profile-surface-strip"] rect')).toHaveCount(3);

  // Reverse flips the surface strip order without dropping it.
  const firstRectFillBefore = await page
    .locator('[data-testid="route-profile-surface-strip"] rect')
    .first()
    .getAttribute('fill');
  await page.getByTestId('seg-route-reverse').getByRole('button', { name: 'Reverse' }).click();
  await expect
    .poll(() =>
      page.locator('[data-testid="route-profile-surface-strip"] rect').first().getAttribute('fill'),
    )
    .not.toBe(firstRectFillBefore);

  // Cancel edit mode so localStorage draft stays clean.
  await page.getByTestId('btn-exit-edit').click();
  expect(errors).toEqual([]);
});

test('Advanced settings accordion patches fields over WS and At Last Ride Pos respawn works', async ({
  page,
}) => {
  /** @type {string[]} */
  const errors = [];
  /** @type {Array<{ type?: string; patch?: Record<string, unknown> }>} */
  const sentPatches = [];
  /** @type {Array<{ type?: string; action?: string; bike_index?: number }>} */
  const sentActions = [];

  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(msg.text());
    }
  });

  await page.routeWebSocket('**/ws', (ws) => {
    const server = ws.connectToServer();
    server.onMessage((msg) => {
      if (typeof msg === 'string') {
        try {
          const parsed = JSON.parse(msg);
          if (parsed?.type !== 'welcome' && parsed?.type !== 'sensor_released') {
            parsed.last_ride_pos = [125.5, -340.25, 14.0];
            ws.send(JSON.stringify(parsed));
            return;
          }
        } catch {
          // Pass through unmodified.
        }
      }
      ws.send(msg);
    });
    ws.onMessage((msg) => {
      if (typeof msg === 'string') {
        try {
          const parsed = JSON.parse(msg);
          if (parsed?.type === 'patch') {
            sentPatches.push(parsed);
          } else if (parsed?.type === 'action') {
            sentActions.push(parsed);
          }
        } catch {
          // Ignore non-JSON frames.
        }
      }
      server.send(msg);
    });
  });

  await page.goto('/#settings');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');

  // Advanced accordion starts collapsed on #settings.
  const advanced = page.getByTestId('settings-advanced');
  await expect(advanced).toBeVisible();
  await expect(advanced).not.toHaveAttribute('open', '');
  await expect(page.getByTestId('input-trainer-filter')).toBeHidden();

  // Open Advanced accordion and verify all fields and captions render.
  const summary = advanced.locator('summary');
  await summary.click();
  await expect(advanced).toHaveAttribute('open', '');
  const trainerInput = page.getByTestId('input-trainer-filter');
  const minDistInput = page.getByTestId('input-min-distance');
  const bikeOverrideInput = page.getByTestId('input-bike-weight-override');
  await expect(bikeOverrideInput).toBeVisible();
  await expect(bikeOverrideInput).toHaveAttribute('placeholder', 'Auto by bike');
  await expect(trainerInput).toBeVisible();
  await expect(page.getByTestId('input-hrm-filter')).toBeVisible();
  await expect(page.getByTestId('input-sterzo-filter')).toBeVisible();
  await expect(page.getByTestId('input-out-dir')).toBeVisible();
  await expect(minDistInput).toBeVisible();
  await expect(page.getByTestId('input-web-addr')).toBeVisible();
  await expect(advanced).toContainText('Optional substring match');
  await expect(advanced).toContainText('Takes effect after restarting the bridge.');

  // Setting bike weight override sends numeric patch; clearing sends null.
  await bikeOverrideInput.focus();
  await bikeOverrideInput.fill('9.5');
  await bikeOverrideInput.dispatchEvent('change');
  await bikeOverrideInput.blur();
  await expect
    .poll(() => sentPatches.some((p) => p.patch?.bike_weight_override_kg === 9.5))
    .toBe(true);
  await bikeOverrideInput.focus();
  await bikeOverrideInput.fill('');
  await bikeOverrideInput.dispatchEvent('change');
  await bikeOverrideInput.blur();
  await expect
    .poll(() => sentPatches.some((p) => p.patch?.bike_weight_override_kg === null))
    .toBe(true);

  // Editing BLE filter sends patch over WS; clearing sends empty string.
  await trainerInput.focus();
  await trainerInput.fill('KICKR');
  await trainerInput.dispatchEvent('change');
  await trainerInput.blur();
  await expect.poll(() => sentPatches.some((p) => p.patch?.trainer_filter === 'KICKR')).toBe(true);
  await expect(trainerInput).toHaveValue('KICKR');

  await trainerInput.focus();
  await trainerInput.fill('');
  await trainerInput.dispatchEvent('change');
  await trainerInput.blur();
  await expect.poll(() => sentPatches.some((p) => p.patch?.trainer_filter === '')).toBe(true);

  // Editing min_distance_m sends numeric patch over WS (and restores initial value).
  const initialMinDist = await minDistInput.inputValue();
  const nextMinDist = initialMinDist === '150' ? '200' : '150';
  await minDistInput.focus();
  await minDistInput.fill(nextMinDist);
  await minDistInput.dispatchEvent('change');
  await minDistInput.blur();
  await expect
    .poll(() => sentPatches.some((p) => p.patch?.min_distance_m === Number(nextMinDist)))
    .toBe(true);
  await expect(minDistInput).toHaveValue(nextMinDist);
  await minDistInput.focus();
  await minDistInput.fill(initialMinDist);
  await minDistInput.dispatchEvent('change');
  await minDistInput.blur();

  // Verify zero horizontal overflow and >=44px summary touch target on 390px mobile.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(100);
  const mobileAdv = await page.evaluate(() => {
    const sum = document.querySelector('[data-testid="settings-advanced"] summary');
    return {
      overflow: document.documentElement.scrollWidth - window.innerWidth,
      summaryHeight: sum?.getBoundingClientRect().height ?? 0,
    };
  });
  expect(mobileAdv.overflow, 'mobile #settings advanced overflow').toBeLessThanOrEqual(0);
  expect(mobileAdv.summaryHeight, 'mobile advanced summary height').toBeGreaterThanOrEqual(44);

  // Verify At Last Ride Pos respawn option when last_ride_pos is present.
  await page.getByTestId('nav-ride').click();
  await page.getByTestId('btn-toggle-menu').click();
  await page.getByTestId('btn-spawn-bike').click();
  const respawnPanel = page.getByTestId('respawn-panel');
  await expect(respawnPanel).toBeVisible();
  await expect(page.getByTestId('btn-spawn-bike-confirm')).toHaveText('Respawn Here');
  const lastPosBtn = page.getByTestId('btn-respawn-last-pos');
  await expect(lastPosBtn).toBeVisible();
  await expect(lastPosBtn).toHaveText('At Last Ride Pos');

  // Verify zero horizontal overflow and zero internal vertical scroll on 390px and 360px mobile with all 6 bike cards visible.
  await expect(respawnPanel.locator('[role="radio"]')).toHaveCount(6);
  for (const vp of [
    { width: 390, height: 844 },
    { width: 360, height: 800 },
  ]) {
    await page.setViewportSize(vp);
    await page.waitForTimeout(100);
    await expect(respawnPanel.getByTestId('bike-card-gravel')).toBeVisible();
    const mobileRespawnMetrics = await page.evaluate(() => {
      const menu = document.querySelector('[data-testid="lcd-menu"]');
      return {
        overflow: document.documentElement.scrollWidth - window.innerWidth,
        menuScrollOverflow: menu ? menu.scrollHeight - menu.clientHeight : 0,
      };
    });
    expect(
      mobileRespawnMetrics.overflow,
      `${vp.width}px respawn panel overflow`,
    ).toBeLessThanOrEqual(0);
    expect(
      mobileRespawnMetrics.menuScrollOverflow,
      `${vp.width}px respawn panel fits without internal vertical scroll`,
    ).toBeLessThanOrEqual(1);
  }

  // Select Scorcher (MTB) and respawn at last ride position -> sends WS action & closes picker.
  await respawnPanel.locator('[data-bike-model="1"]').click();
  await lastPosBtn.click();
  await expect(respawnPanel).toBeHidden();
  await expect
    .poll(() => sentActions.some((a) => a.action === 'respawn_at_last_pos' && a.bike_index === 1))
    .toBe(true);

  expect(errors).toEqual([]);
});

test('Upcoming 2 km terrain profile renders in #ride Band 3 when active route includes upcoming_elev_m', async ({
  page,
}) => {
  /** @type {string[]} */
  const errors = [];
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(msg.text());
    }
  });

  await page.routeWebSocket('**/ws', (ws) => {
    const server = ws.connectToServer();
    server.onMessage((msg) => {
      if (typeof msg === 'string') {
        try {
          const parsed = JSON.parse(msg);
          if (parsed?.type !== 'welcome' && parsed?.type !== 'sensor_released') {
            parsed.history = [
              { power_w: 200, hr_bpm: 138, elev_m: 12, grade_pct: 1.5 },
              { power_w: 215, hr_bpm: 141, elev_m: 16, grade_pct: 2.0 },
              { power_w: 230, hr_bpm: 145, elev_m: 20, grade_pct: 2.5 },
            ];
            parsed.active_route = {
              id: 'upcoming-demo',
              name: 'Key Biscayne Climb',
              current_wp: 1,
              total_wps: 4,
              distance_done_m: 600,
              distance_remaining_m: 2400,
              total_distance_m: 3000,
              distance_to_next_m: 350,
              loop_route: false,
              reverse: false,
              finished: false,
              profile_samples: [40, 80, 120, 180, 220],
              upcoming_step_m: 500,
              upcoming_elev_m: [20, 32, 48, 56, 62],
            };
            ws.send(JSON.stringify(parsed));
            return;
          }
        } catch {
          // Pass through unmodified.
        }
      }
      ws.send(msg);
    });
  });

  await page.goto('/#ride');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('chart-elev-grade')).toHaveAttribute('data-has-upcoming', 'true');
  await expect(page.getByTestId('chart-elev-grade')).not.toContainText('ELEV / GRADE');
  await expect(page.getByTestId('elev-chart-upcoming')).toContainText('NEXT 2.0 km');
  await expect(page.getByTestId('elev-chart-upcoming')).toContainText('Δ 42 m');

  expect(errors).toEqual([]);
});

test('desktop mode (?desktop=1) hides Web Bluetooth controls, ownership tags, and insecure notice', async ({
  page,
}) => {
  await page.addInitScript(() => {
    Object.defineProperty(window, 'isSecureContext', {
      configurable: true,
      value: false,
    });
  });

  await page.routeWebSocket('**/ws', (ws) => {
    const server = ws.connectToServer();
    ws.onMessage((msg) => server.send(msg));
    server.onMessage((msg) => {
      if (typeof msg === 'string') {
        try {
          const parsed = JSON.parse(msg);
          if (parsed?.type !== 'welcome' && parsed?.type !== 'sensor_released') {
            parsed.ftms_status = {
              source: 'webbt',
              connected: true,
              device_name: 'Phone Trainer',
              native_scanning: false,
              owner_client_id: 99,
              native_target: 'auto',
              pinned_device_name: null,
            };
            ws.send(JSON.stringify(parsed));
            return;
          }
        } catch {
          // Pass through unmodified.
        }
      }
      ws.send(msg);
    });
  });

  await page.goto('/?desktop=1#settings');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await page.getByTestId('btn-live-all').click();

  await expect(page.getByTestId('webbt-notice')).toHaveCount(0);
  await expect(page.getByTestId('btn-pair-ftms')).toHaveCount(0);
  await expect(page.getByTestId('btn-pair-hrm')).toHaveCount(0);
  await expect(page.getByTestId('btn-pair-sterzo')).toHaveCount(0);
  await expect(page.getByTestId('btn-release-webbt-ftms')).toHaveCount(0);
  await expect(page.getByTestId('meta-ftms')).not.toContainText('another tab');
  await expect(page.getByTestId('meta-ftms')).not.toContainText('this tab');
  await expect(page.getByTestId('btn-scan-ble')).toBeVisible();
  await expect(page.getByTestId('btn-scan-sterzo')).toBeVisible();
});

test('first-run Rider Setup screen shows when config_exists is false and confirms profile', async ({
  page,
}) => {
  /** @type {Array<{ type?: string; action?: string; patch?: Record<string, unknown> }>} */
  const sent = [];

  await page.routeWebSocket('**/ws', (ws) => {
    const server = ws.connectToServer();
    server.onMessage((msg) => {
      if (typeof msg === 'string') {
        try {
          const parsed = JSON.parse(msg);
          if (parsed?.type !== 'welcome' && parsed?.type !== 'sensor_released') {
            parsed.config_exists = false;
            ws.send(JSON.stringify(parsed));
            return;
          }
        } catch {
          // Pass through unmodified.
        }
      }
      ws.send(msg);
    });
    ws.onMessage((msg) => {
      if (typeof msg === 'string') {
        try {
          const parsed = JSON.parse(msg);
          if (parsed?.type === 'patch' || parsed?.type === 'action') {
            sent.push(parsed);
          }
        } catch {
          // Ignore non-JSON frames.
        }
      }
      server.send(msg);
    });
  });

  await page.goto('/');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  const setupCard = page.getByTestId('rider-setup-screen');
  await expect(setupCard).toBeVisible();
  await expect(setupCard.getByRole('heading', { name: 'Rider Setup' })).toBeVisible();

  await page.getByTestId('input-setup-rider-weight').fill('80');
  await page.getByTestId('input-setup-ftp-w').fill('320');
  await expect(page.getByTestId('setup-ftp-wkg')).toHaveText('4.00 W/kg');

  await page.getByTestId('setup-seg-units').getByRole('button', { name: 'Imperial' }).click();
  await page.getByTestId('btn-save-rider-setup').click();

  await expect(page.getByTestId('rider-setup-screen')).toBeHidden();
  await expect(page.getByTestId('val-power')).toBeVisible();
  await expect
    .poll(() =>
      sent.some(
        (m) =>
          m.type === 'patch' &&
          m.patch?.units === 'imperial' &&
          m.patch?.rider_weight_kg === 80 &&
          m.patch?.ftp_w === 320,
      ),
    )
    .toBe(true);
  await expect
    .poll(() => sent.some((m) => m.type === 'action' && m.action === 'confirm_profile'))
    .toBe(true);
});

test('routes shows inline download banner when road graph is missing and road-meta note when absent', async ({
  page,
}) => {
  let synced = false;
  let syncPosts = 0;

  await page.route('**/api/map/config', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        graph_loaded: synced,
        graph_loading: false,
        graph_nodes: synced ? 59186 : 0,
        has_basemap: false,
        has_road_meta: false,
        map_sync_status: 'idle',
        map_sync_error: null,
      }),
    });
  });

  await page.route('**/api/map/sync', async (route) => {
    syncPosts += 1;
    synced = true;
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({ ok: true, map_sync_status: 'syncing' }),
    });
  });

  await page.route('**/api/map/roads', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        has_meta: false,
        classes: ['paved', 'highway', 'dirt', 'tunnel', 'rail'],
        lines: { paved: [[0, 0, 1000, 1000]] },
      }),
    });
  });

  await page.goto('/#routes');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('routes-map-download-banner')).toBeVisible();
  await expect(page.getByTestId('btn-download-road-graph')).toContainText('Download (~8 MB)');

  await page.getByTestId('btn-map-layers').click();
  await page.getByTestId('toggle-roads-layer').click();
  await expect(page.getByTestId('roads-meta-note')).toContainText(
    'Download road graph to view roads',
  );
  await page.keyboard.press('Escape');

  await page.getByTestId('btn-download-road-graph').click();
  await expect.poll(() => syncPosts).toBe(1);
  await expect(page.getByTestId('routes-map-download-banner')).toBeHidden();
  await page.getByTestId('btn-map-layers').click();
  await expect(page.getByTestId('roads-meta-note')).toContainText(
    'Surface types unavailable (showing all as paved).',
  );
});

test('settings Remote Phone Access toggles quick tunnel and renders QR code and error state', async ({
  page,
}) => {
  /** @type {{ state: string; public_url?: string | null; connect_url?: string | null; error?: string | null }} */
  let tunnelState = { state: 'off', public_url: null, connect_url: null, error: null };
  let startCalls = 0;
  let stopCalls = 0;

  await page.route('**/api/tunnel/start', async (route) => {
    startCalls += 1;
    tunnelState = {
      state: 'running',
      public_url: 'https://demo-ride.trycloudflare.com',
      connect_url: 'https://demo-ride.trycloudflare.com/?token=0123456789abcdef0123456789abcdef',
      error: null,
    };
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify(tunnelState),
    });
  });

  await page.route('**/api/tunnel/stop', async (route) => {
    stopCalls += 1;
    tunnelState = { state: 'off', public_url: null, connect_url: null, error: null };
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify(tunnelState),
    });
  });

  await page.routeWebSocket('**/ws', (ws) => {
    const server = ws.connectToServer();
    server.onMessage((msg) => {
      if (typeof msg === 'string') {
        try {
          const parsed = JSON.parse(msg);
          if (parsed?.type !== 'welcome' && parsed?.type !== 'sensor_released') {
            parsed.remote_tunnel = tunnelState;
            ws.send(JSON.stringify(parsed));
            return;
          }
        } catch {
          // Pass through unmodified.
        }
      }
      ws.send(msg);
    });
  });

  await page.goto('/#settings');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  const card = page.getByTestId('settings-remote-access');
  await expect(card).toBeVisible();
  await expect(page.getByTestId('btn-tunnel-toggle')).toHaveText('Start Quick Tunnel');

  await page.getByTestId('btn-tunnel-toggle').click();
  await expect.poll(() => startCalls).toBe(1);
  await expect(page.getByTestId('remote-tunnel-live')).toHaveText('LIVE');
  await expect(page.getByTestId('remote-tunnel-url')).toContainText(
    'https://demo-ride.trycloudflare.com',
  );
  await expect(page.getByTestId('btn-tunnel-toggle')).toHaveText('Stop Tunnel');
  await expect(page.getByTestId('remote-tunnel-qr')).toBeVisible();
  await expect(page.getByTestId('btn-copy-tunnel-url')).toBeVisible();
  await expect(card).toContainText('per-session token');
  const firstActionTestId = await card
    .locator('.remote-access-actions button')
    .first()
    .getAttribute('data-testid');
  expect(firstActionTestId).toBe('btn-copy-tunnel-url');

  await page.getByTestId('btn-tunnel-toggle').click();
  await expect.poll(() => stopCalls).toBe(1);
  await expect(page.getByTestId('remote-tunnel-qr')).toBeHidden();
  await expect(page.getByTestId('btn-tunnel-toggle')).toHaveText('Start Quick Tunnel');
});

test('settings Game Plugin inline deploy card shows when missing and stays silent when up_to_date', async ({
  page,
}) => {
  /** @type {{ embedded_available: boolean; status: 'not_bundled' | 'missing' | 'outdated' | 'disabled' | 'up_to_date'; mods_dir: string | null; vicehook_present: boolean; installed_path: string | null; candidates?: string[] }} */
  let pluginStatus = {
    embedded_available: true,
    status: 'missing',
    mods_dir: 'C:\\Games\\GTA VI\\mods',
    vicehook_present: false,
    installed_path: null,
  };
  /** @type {Array<{ mods_dir?: string }>} */
  const installBodies = [];

  await page.route('**/api/plugin/install', async (route) => {
    const body = route.request().postDataJSON() ?? {};
    installBodies.push(body);
    const destDir = body.mods_dir || pluginStatus.mods_dir || '';
    pluginStatus = {
      embedded_available: true,
      status: 'up_to_date',
      mods_dir: destDir,
      vicehook_present: true,
      installed_path: `${destDir}\\GTBikeVI.asi`,
    };
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        ok: true,
        ...pluginStatus,
      }),
    });
  });

  await page.routeWebSocket('**/ws', (ws) => {
    const server = ws.connectToServer();
    server.onMessage((msg) => {
      if (typeof msg === 'string') {
        try {
          const parsed = JSON.parse(msg);
          if (parsed?.type !== 'welcome' && parsed?.type !== 'sensor_released') {
            parsed.plugin_status = pluginStatus;
            ws.send(JSON.stringify(parsed));
            return;
          }
        } catch {
          // Pass through unmodified.
        }
      }
      ws.send(msg);
    });
  });

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/#settings');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  const card = page.getByTestId('plugin-deploy-card');
  await expect(card).toBeVisible();
  const pluginBottom = await card.evaluate((el) => el.getBoundingClientRect().bottom);
  expect(pluginBottom, 'Game Plugin card visible above 900px desktop fold').toBeLessThanOrEqual(
    900,
  );
  await expect(page.getByTestId('plugin-status-token')).toHaveText('NOT INSTALLED');
  const modsInput = page.getByTestId('input-plugin-mods-dir');
  await expect(modsInput).toHaveValue('C:\\Games\\GTA VI\\mods');
  await expect(modsInput).toHaveAttribute('aria-describedby', 'plugin-vicehook-warning');
  await expect(page.getByTestId('plugin-vicehook-warning')).toContainText(
    'ViceHook.dll not found in this folder',
  );
  await expect(page.getByTestId('btn-install-plugin')).toHaveText('Install Plugin');
  await expect(page.getByTestId('btn-install-plugin')).toHaveClass(/primary/);

  // Editing the path switches to dirty verification copy cleanly.
  await modsInput.fill('D:\\VODKA\\mods');
  await expect(page.getByTestId('plugin-vicehook-warning')).toContainText(
    'Path edited. Click Install Plugin to verify and install.',
  );
  await modsInput.fill('C:\\Games\\GTA VI\\mods');

  await page.getByTestId('btn-install-plugin').click();
  await expect.poll(() => installBodies.length).toBe(1);
  expect(installBodies[0]).toEqual({ mods_dir: 'C:\\Games\\GTA VI\\mods' });
  await expect(page.getByTestId('plugin-deploy-card')).toHaveCount(0);
  await expect(page.getByTestId('plugin-deploy-success')).toContainText(
    'C:\\Games\\GTA VI\\mods\\GTBikeVI.asi',
  );

  // Fresh load when plugin is already up_to_date -> completely silent.
  await page.reload();
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('plugin-deploy-card')).toHaveCount(0);
  await expect(page.getByTestId('plugin-deploy-success')).toHaveCount(0);
});

test('settings Game Plugin multiple candidates selector, disabled note, and Advanced folder switch', async ({
  page,
}) => {
  const dirA = 'C:\\VODKA-A\\mods';
  const dirB = 'D:\\VODKA-B\\mods';
  const customDir = 'E:\\Custom\\mods';

  /** @type {{ embedded_available: boolean; status: 'not_bundled' | 'missing' | 'outdated' | 'disabled' | 'up_to_date'; mods_dir: string | null; vicehook_present: boolean; installed_path: string | null; candidates?: string[] }} */
  let pluginStatus = {
    embedded_available: true,
    status: 'missing',
    mods_dir: dirA,
    vicehook_present: true,
    installed_path: null,
    candidates: [dirA, dirB],
  };
  /** @type {Array<{ mods_dir?: string }>} */
  const installBodies = [];

  await page.route('**/api/plugin/install', async (route) => {
    const body = route.request().postDataJSON() ?? {};
    installBodies.push(body);
    const destDir = body.mods_dir || pluginStatus.mods_dir || '';
    pluginStatus = {
      ...pluginStatus,
      status: 'up_to_date',
      mods_dir: destDir,
      vicehook_present: true,
      installed_path: `${destDir}\\GTBikeVI.asi`,
    };
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        ok: true,
        ...pluginStatus,
      }),
    });
  });

  await page.routeWebSocket('**/ws', (ws) => {
    const server = ws.connectToServer();
    server.onMessage((msg) => {
      if (typeof msg === 'string') {
        try {
          const parsed = JSON.parse(msg);
          if (parsed?.type !== 'welcome' && parsed?.type !== 'sensor_released') {
            parsed.plugin_status = pluginStatus;
            ws.send(JSON.stringify(parsed));
            return;
          }
        } catch {
          // Pass through unmodified.
        }
      }
      ws.send(msg);
    });
  });

  // 1. Multiple candidates render a <select> and send the chosen mods_dir.
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/#settings');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  const select = page.getByTestId('select-plugin-mods-dir');
  await expect(select).toBeVisible();
  await expect(select).toHaveValue(dirA);
  await expect(page.getByTestId('input-plugin-mods-dir')).toHaveCount(0);

  await select.selectOption(dirB);
  await page.getByTestId('btn-install-plugin').click();
  await expect.poll(() => installBodies.length).toBe(1);
  expect(installBodies[0]).toEqual({ mods_dir: dirB });

  // 2. Disabled status renders quiet note (.off/.disabled) with normal Install Plugin button.
  pluginStatus = {
    embedded_available: true,
    status: 'disabled',
    mods_dir: dirA,
    vicehook_present: true,
    installed_path: null,
    candidates: [dirA],
  };
  await page.reload();
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('plugin-status-token')).toHaveText('DISABLED');
  await expect(page.getByTestId('plugin-disabled-note')).toContainText('.off');
  await expect(page.getByTestId('plugin-disabled-note')).toContainText('.disabled');
  await expect(page.getByTestId('btn-install-plugin')).toHaveText('Install Plugin');
  await expect(page.getByTestId('btn-install-plugin')).not.toHaveClass(/primary/);
  await expect(page.getByTestId('select-plugin-mods-dir')).toHaveCount(0);

  // Clicking "Change folder" reveals the <select> + Custom path input.
  await page.getByTestId('btn-change-plugin-folder').click();
  await expect(page.getByTestId('select-plugin-mods-dir')).toBeVisible();
  await page.getByTestId('select-plugin-mods-dir').selectOption('__custom__');
  await page.getByTestId('input-plugin-mods-dir').fill(customDir);
  await page.getByTestId('btn-install-plugin').click();
  await expect.poll(() => installBodies.length).toBe(2);
  expect(installBodies[1]).toEqual({ mods_dir: customDir });

  // 3. Single candidate + up_to_date is silent on main card, but switchable in Advanced.
  pluginStatus = {
    embedded_available: true,
    status: 'up_to_date',
    mods_dir: dirA,
    vicehook_present: true,
    installed_path: `${dirA}\\GTBikeVI.asi`,
    candidates: [dirA],
  };
  await page.reload();
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('plugin-deploy-card')).toHaveCount(0);

  await page.getByTestId('settings-advanced').locator('summary').click();
  await expect(page.getByTestId('adv-plugin-mods-path')).toHaveText(dirA);
  await page.getByTestId('btn-adv-change-plugin-folder').click();
  await page.getByTestId('adv-select-plugin-mods-dir').selectOption('__custom__');
  await page.getByTestId('adv-input-plugin-mods-dir').fill(customDir);
  await page.getByTestId('btn-adv-install-plugin').click();
  await expect.poll(() => installBodies.length).toBe(3);
  expect(installBodies[2]).toEqual({ mods_dir: customDir });
});

test('Routes regions, shields attribution, Landmarks default ON, ?landmarks=0 opt-out, and cache reuse', async ({
  page,
}) => {
  /** @type {string[]} */
  const errors = [];
  let landmarksFetches = 0;

  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(msg.text());
    }
  });

  await page.route('**/api/map/regions', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify([
        {
          key: 'districts',
          markers: [
            { key: 'r0', title: 'Leonida', x: -3773, y: 951, minZoom: 8, maxZoom: 9 },
            {
              key: 'r1',
              title: 'Vice City',
              x: -3200,
              y: 1200,
              minZoom: 8,
              importance: 'major',
            },
            {
              key: 'r2',
              title: 'Ocean Beach',
              x: -2400,
              y: 400,
              minZoom: 10,
              importance: 'regional',
            },
            { key: 'r3', title: 'Tiny Block', x: -2000, y: 200, minZoom: 13 },
          ],
        },
      ]),
    });
  });

  await page.route('**/api/map/shields', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify([{ ref: 'I-97', kind: 'interstate', x: -3000, y: 800 }]),
    });
  });

  await page.route('**/api/map/landmarks', async (route) => {
    landmarksFetches += 1;
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify([
        {
          id: 'lm-pier',
          name: 'Vice Pier Overlook',
          category: 'native_waink_landmarks',
          x: -2800,
          y: 600,
          z: 12,
          screenshot: 'media/gtavi/test-pier.webp',
        },
        {
          id: 'lm-mural',
          name: 'Neon Wall Mural',
          category: 'native_1010_murals',
          x: -1800,
          y: 900,
          z: 8,
        },
      ]),
    });
  });

  await page.route('https://map-tiles.b-cdn.net/media/gtavi/test-pier.webp', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'image/svg+xml',
      body: '<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="80" height="40" fill="#38bdf8"/></svg>',
    });
  });

  await page.goto('/#routes');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('routes-maplibre')).toBeVisible();

  // Attribution chip shows because shields & landmarks loaded.
  await expect(page.getByTestId('map-attribution')).toContainText(
    'Map data: GTAVIMap · Open GTA 6 Map (CC BY 4.0)',
  );

  // Landmarks are ON by default and eagerly fetched alongside regions/shields.
  await page.getByTestId('btn-map-layers').click();
  const toggleBtn = page.getByTestId('toggle-landmarks-layer');
  await expect(toggleBtn).toHaveAttribute('aria-pressed', 'true');
  await expect.poll(() => landmarksFetches).toBe(1);

  const readMetaSources = () =>
    page.evaluate(() => {
      const rv = /** @type {any} */ (document.querySelector('gtb-routes-view'));
      const map = rv?.mapInstance;
      if (!map) return null;
      const getFeatures = (/** @type {string} */ id) => {
        const src = map.getSource(id);
        return src?.serialize?.()?.data?.features ?? [];
      };
      return {
        regionTitles: getFeatures('region-labels').map(
          (/** @type {any} */ f) => f.properties?.title,
        ),
        shields: getFeatures('highway-shields').map((/** @type {any} */ f) => ({
          ref: f.properties?.ref,
          shieldNum: f.properties?.shieldNum,
          kind: f.properties?.kind,
        })),
        landmarks: getFeatures('scenic-landmarks').map((/** @type {any} */ f) => ({
          id: f.properties?.id,
          icon: f.properties?.icon,
        })),
        landmarksVis: map.getLayoutProperty('landmarks-layer', 'visibility'),
      };
    });

  await expect.poll(readMetaSources).toMatchObject({
    regionTitles: ['Leonida', 'Vice City', 'Ocean Beach', 'Tiny Block'],
    shields: [{ ref: 'I-97', shieldNum: '97', kind: 'interstate' }],
    landmarks: [
      { id: 'lm-pier', icon: 'poi-landmark' },
      { id: 'lm-mural', icon: 'poi-mural' },
    ],
    landmarksVis: 'visible',
  });

  // Consolidated 4-bucket landmarks icon legend shows when Landmarks is ON.
  const lmLegend = page.getByTestId('landmarks-legend');
  await expect(lmLegend).toBeVisible();
  await expect(lmLegend.locator('.landmark-poi-icon')).toHaveCount(4);
  await expect(lmLegend).toContainText('Scenic');
  await expect(lmLegend).toContainText('Curiosities');
  await expect(lmLegend).toContainText('Arts & Culture');
  await expect(lmLegend).toContainText('Recreation');

  // Toggling Landmarks off sets hash to landmarks=0 and hides layer; toggling ON reuses cached payload.
  await toggleBtn.click();
  await expect(toggleBtn).toHaveAttribute('aria-pressed', 'false');
  await expect.poll(() => page.evaluate(() => window.location.hash)).toContain('landmarks=0');
  await expect.poll(readMetaSources).toMatchObject({ landmarksVis: 'none' });
  await toggleBtn.click();
  await expect(toggleBtn).toHaveAttribute('aria-pressed', 'true');
  await expect.poll(() => page.evaluate(() => window.location.hash)).not.toContain('landmarks=');
  await expect.poll(readMetaSources).toMatchObject({ landmarksVis: 'visible' });
  expect(landmarksFetches).toBe(1);

  // Explicit ?landmarks=0 skips eager fetch on a fresh load until toggled ON.
  landmarksFetches = 0;
  await page.goto('about:blank');
  await page.goto('/#routes?landmarks=0');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await page.getByTestId('btn-map-layers').click();
  await expect(toggleBtn).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByTestId('landmarks-legend')).toBeHidden();
  expect(landmarksFetches).toBe(0);
  await toggleBtn.click();
  await expect.poll(() => landmarksFetches).toBe(1);
  await expect.poll(readMetaSources).toMatchObject({ landmarksVis: 'visible' });

  expect(errors).toEqual([]);
});

test('settings Equip Cycling Kit and Start at Windows login toggles', async ({ page }) => {
  /** @type {string[]} */
  const errors = [];
  /** @type {Array<{ type?: string; patch?: Record<string, unknown> }>} */
  const sentPatches = [];
  /** @type {Array<{ enabled?: boolean }>} */
  const autostartPosts = [];
  let autostartSupported = false;
  let autostartEnabled = false;

  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(msg.text());
    }
  });

  await page.route('**/api/desktop/autostart', async (route) => {
    if (route.request().method() === 'POST') {
      const body = route.request().postDataJSON() ?? {};
      autostartPosts.push(body);
      autostartEnabled = Boolean(body.enabled);
    }
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({ supported: autostartSupported, enabled: autostartEnabled }),
    });
  });

  await page.routeWebSocket('**/ws', (ws) => {
    const server = ws.connectToServer();
    server.onMessage((msg) => {
      if (typeof msg === 'string') {
        try {
          const parsed = JSON.parse(msg);
          if (parsed?.type !== 'welcome' && parsed?.type !== 'sensor_released') {
            parsed.autostart_supported = autostartSupported;
            parsed.autostart_enabled = autostartEnabled;
            ws.send(JSON.stringify(parsed));
            return;
          }
        } catch {
          // Pass through unmodified.
        }
      }
      ws.send(msg);
    });
    ws.onMessage((msg) => {
      if (typeof msg === 'string') {
        try {
          const parsed = JSON.parse(msg);
          if (parsed?.type === 'patch') {
            sentPatches.push(parsed);
          }
        } catch {
          // Ignore non-JSON frames.
        }
      }
      server.send(msg);
    });
  });

  // Headless mode (autostart_supported: false): Desktop App card hidden; Equip Cycling Kit visible.
  await page.goto('/#settings');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('settings-desktop-app')).toHaveCount(0);
  await expect(page.getByTestId('toggle-autostart')).toHaveCount(0);
  await expect(
    page.locator('section[aria-label="Preferences and autosteer settings"] .panel-sub'),
  ).toHaveText('Display units, autosteer, and rider kit');

  const kitSeg = page.getByTestId('toggle-cycling-kit');
  await expect(kitSeg).toBeVisible();
  await kitSeg.getByRole('button', { name: 'On' }).click();
  await expect.poll(() => sentPatches.some((p) => p.patch?.equip_cycling_kit === true)).toBe(true);
  await expect(kitSeg.getByRole('button', { name: 'On' })).toHaveAttribute('aria-pressed', 'true');
  await kitSeg.getByRole('button', { name: 'Off' }).click();
  await expect.poll(() => sentPatches.some((p) => p.patch?.equip_cycling_kit === false)).toBe(true);

  // Desktop mode (autostart_supported: true): Desktop App card renders in left column with Title Case label.
  autostartSupported = true;
  await page.reload();
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  const desktopCard = page.locator('.settings-main-stack [data-testid="settings-desktop-app"]');
  await expect(desktopCard).toBeVisible();
  await expect(desktopCard).toContainText('Desktop App');
  await expect(desktopCard).toContainText('Start at Windows Login');
  const autostartSeg = page.getByTestId('toggle-autostart');
  await expect(autostartSeg).toBeVisible();
  await expect(autostartSeg.getByRole('button', { name: 'Off' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await autostartSeg.getByRole('button', { name: 'On' }).click();
  await expect.poll(() => autostartPosts.length).toBe(1);
  expect(autostartPosts[0]).toEqual({ enabled: true });
  await expect(autostartSeg.getByRole('button', { name: 'On' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );

  // Verify Bike Control bezel button does not clip horizontally on 360px mobile.
  await page.getByTestId('nav-ride').click();
  await page.setViewportSize({ width: 360, height: 800 });
  await page.waitForTimeout(100);
  const clipCheck = await page.getByTestId('btn-toggle-drive').evaluate((el) => ({
    scrollWidth: el.scrollWidth,
    clientWidth: el.clientWidth,
  }));
  expect(clipCheck.scrollWidth, 'Bike Control fits without clipping at 360px').toBeLessThanOrEqual(
    clipCheck.clientWidth,
  );

  expect(errors).toEqual([]);
});

test('MapLibre anchor & hover markers preserve maplibregl-marker positioning across updates and POI/shield icons register cleanly', async ({
  page,
}) => {
  await page.route('https://map-tiles.b-cdn.net/**', async (route) => {
    await route.abort();
  });

  await page.goto('/#routes');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');

  const result = await page.evaluate(async () => {
    const { RoutesMapLibreController } = /** @type {typeof import('../src/routes-maplibre.js')} */ (
      await import(new URL('/src/routes-maplibre.js', window.location.origin).href)
    );
    const { buildLandmarksGeoJson, buildShieldsGeoJson, buildShieldSymbolLayer } =
      /** @type {typeof import('../src/map-common.js')} */ (
        await import(new URL('/src/map-common.js', window.location.origin).href)
      );
    const {
      ALL_POI_ICON_DEFS,
      HIGHWAY_SHIELD_KINDS,
      landmarkIconId,
      registerHighwayShieldIcons,
      registerMapPoiIcons,
    } = /** @type {typeof import('../src/map-icons.js')} */ (
      await import(new URL('/src/map-icons.js', window.location.origin).href)
    );

    // 1. Verify all 9 landmark categories map to valid icon definitions and rasterize at 48x48 (2x DPR).
    /** @type {Map<string, { width: number; height: number; pixelRatio: number; stretchX?: unknown; stretchY?: unknown; content?: unknown }>} */
    const registered = new Map();
    const fakeMap = {
      /** @param {string} id */
      hasImage(id) {
        return registered.has(id);
      },
      /** @param {string} id @param {ImageData} img @param {{ pixelRatio?: number; stretchX?: unknown; stretchY?: unknown; content?: unknown }} [opts] */
      addImage(id, img, opts) {
        registered.set(id, {
          width: img.width,
          height: img.height,
          pixelRatio: opts?.pixelRatio ?? 1,
          stretchX: opts?.stretchX,
          stretchY: opts?.stretchY,
          content: opts?.content,
        });
      },
    };
    registerMapPoiIcons(/** @type {any} */ (fakeMap));
    const poiCount = registered.size;
    const poiDims = Array.from(registered.values());
    registerHighwayShieldIcons(/** @type {any} */ (fakeMap), 'night');
    registerHighwayShieldIcons(/** @type {any} */ (fakeMap), 'day');
    const shieldEntries = Array.from(registered.entries()).filter(([id]) =>
      id.startsWith('shield-'),
    );
    const shieldsGeo = buildShieldsGeoJson([
      { ref: 'I-97', kind: 'interstate', x: 0, y: 0 },
      { ref: 'US-628', kind: 'us', x: 1, y: 1 },
      { ref: 'SR-1A', kind: 'state', x: 2, y: 2 },
      { ref: 'CR-62', kind: 'county', x: 3, y: 3 },
      { ref: 'SR-1A', kind: 'toll', x: 4, y: 4 },
    ]);
    const shieldLayer = buildShieldSymbolLayer('night');
    const sampleGeo = buildLandmarksGeoJson([
      { id: '1', name: 'A', category: 'native_waink_landmarks', x: 0, y: 0, z: 0 },
      { id: '2', name: 'B', category: 'challenge_skyscrapers', x: 1, y: 1, z: 0 },
      { id: '3', name: 'C', category: 'native_waink_curiosities', x: 2, y: 2, z: 0 },
      { id: '4', name: 'D', category: 'native_meditations', x: 3, y: 3, z: 0 },
      { id: '5', name: 'E', category: 'native_waink_sculptures', x: 4, y: 4, z: 0 },
      { id: '6', name: 'F', category: 'native_1010_murals', x: 5, y: 5, z: 0 },
      { id: '7', name: 'G', category: 'native_book_swaps', x: 6, y: 6, z: 0 },
      { id: '8', name: 'H', category: 'native_golf_courses', x: 7, y: 7, z: 0 },
      { id: '9', name: 'I', category: 'native_minigolf_venues', x: 8, y: 8, z: 0 },
    ]);
    const featureIcons = sampleGeo.features.map((f) => f.properties?.icon);

    // 2. Verify real MapLibre Marker elements keep maplibregl-marker + position: absolute on update/focus.
    const host = document.createElement('div');
    host.style.cssText = 'position:relative;width:400px;height:400px;';
    document.body.appendChild(host);

    /** @type {number | null} */
    let focusedIdx = null;
    const ctrl = new RoutesMapLibreController({
      getTheme: () => 'night',
      getTileVersions: () => undefined,
      getViewMode: () => 'edit',
      getRouteView: () => /** @type {any} */ ({ displayPoints: [], geometry: [] }),
      getControlPointCount: () => 3,
      getReverseRoute: () => false,
      getFocusedAnchorIdx: () => focusedIdx,
      getHoveredAnchorIdx: () => null,
      getInteraction: () => ({ kind: 'idle' }),
      setInteraction: () => {},
      transitionInteraction: () => {},
      cancelInteraction: () => {},
      findClosestLeg: () => null,
      neighborAnchors: () => ({ prev: null, next: null }),
      rubberBandPts: () => [],
      onAppendAnchor: () => {},
      onInsertAnchor: () => false,
      onMoveAnchor: () => false,
      onFocusAnchor: () => {},
      onHoverAnchor: () => {},
      onSelectLandmark: () => {},
      onDismissLandmark: () => {},
      onClearMarkersDirty: () => {},
      onAutoFrameLock: () => {},
      onStyleLoaded: () => {},
      onWebGLUnavailable: () => {},
    });

    ctrl.init(host);

    const view1 = /** @type {any} */ ({
      displayPoints: [
        { id: 'p0', x: -3000, y: 500, z: 10 },
        { id: 'p1', x: -2500, y: 600, z: 10 },
      ],
      geometry: [],
    });
    ctrl.syncAnchorMarkers(view1);
    const pinsAfterCreate = Array.from(host.querySelectorAll('.map-anchor-pin'));
    const pin1 = pinsAfterCreate[1];
    const beforeClasses = pin1 ? Array.from(pin1.classList) : [];

    // Transition pin 1 from is-end to middle + is-focused (the exact update path that wiped maplibregl-marker).
    focusedIdx = 1;
    const view2 = /** @type {any} */ ({
      displayPoints: [
        { id: 'p0', x: -3000, y: 500, z: 10 },
        { id: 'p1', x: -2500, y: 600, z: 10 },
        { id: 'p2', x: -2000, y: 700, z: 10 },
      ],
      geometry: [],
    });
    ctrl.syncAnchorMarkers(view2);
    const pin1ClassesAfter = pin1 ? Array.from(pin1.classList) : [];
    const pin1PosAfter = pin1 ? getComputedStyle(pin1).position : '';

    // Verify line hover marker also keeps maplibregl-marker + position: absolute when toggling dragging.
    ctrl.updateLineHoverMarker({ x: -2700, y: 550 }, false);
    ctrl.updateLineHoverMarker({ x: -2600, y: 580 }, true);
    const hoverEl = host.querySelector('.map-line-hover-dot');
    const hoverClasses = hoverEl ? Array.from(hoverEl.classList) : [];
    const hoverPos = hoverEl ? getComputedStyle(hoverEl).position : '';

    ctrl.destroy();
    host.remove();

    return {
      registeredCount: poiCount,
      expectedCount: ALL_POI_ICON_DEFS.length,
      registeredDims: poiDims,
      shieldCount: shieldEntries.length,
      expectedShieldKinds: HIGHWAY_SHIELD_KINDS.length,
      shieldMeta: shieldEntries.map(([id, m]) => ({ id, ...m })),
      shieldNums: shieldsGeo.features.map((f) => f.properties?.shieldNum),
      shieldIconFit: shieldLayer.layout?.['icon-text-fit'],
      featureIcons,
      fallbackIcon: landmarkIconId('unknown_cat'),
      beforeClasses,
      pin1ClassesAfter,
      pin1PosAfter,
      hoverClasses,
      hoverPos,
    };
  });

  expect(result.registeredCount).toBe(result.expectedCount);
  expect(result.expectedCount).toBe(8);
  for (const dim of result.registeredDims) {
    expect(dim).toEqual({ width: 48, height: 48, pixelRatio: 2 });
  }
  expect(result.shieldCount).toBe(result.expectedShieldKinds * 2);
  expect(result.shieldIconFit).toBe('both');
  expect(result.shieldNums).toEqual(['97', '628', '1A', '62', '1A']);
  for (const s of result.shieldMeta) {
    expect(s.width).toBe(44);
    expect(s.height).toBe(38);
    expect(s.pixelRatio).toBe(2);
    expect(Array.isArray(s.stretchX)).toBe(true);
    expect(Array.isArray(s.stretchY)).toBe(true);
    expect(Array.isArray(s.content)).toBe(true);
  }
  expect(result.featureIcons).toEqual([
    'poi-landmark',
    'poi-skyscraper',
    'poi-curiosity',
    'poi-meditation',
    'poi-sculpture',
    'poi-mural',
    'poi-book',
    'poi-golf',
    'poi-golf',
  ]);
  expect(result.fallbackIcon).toBe('poi-landmark');

  expect(result.beforeClasses).toContain('maplibregl-marker');
  expect(result.beforeClasses).toContain('is-end');
  expect(result.pin1ClassesAfter).toContain('maplibregl-marker');
  expect(result.pin1ClassesAfter).toContain('maplibregl-marker-anchor-center');
  expect(result.pin1ClassesAfter).toContain('is-focused');
  expect(result.pin1ClassesAfter).not.toContain('is-end');
  expect(result.pin1PosAfter).toBe('absolute');

  expect(result.hoverClasses).toContain('maplibregl-marker');
  expect(result.hoverClasses).toContain('maplibregl-marker-anchor-center');
  expect(result.hoverClasses).toContain('is-dragging');
  expect(result.hoverPos).toBe('absolute');
});

test('Routes URL hash state persists camera, theme, and overlays across reload without polluting #ride/#settings', async ({
  page,
}) => {
  await page.route('**/api/map/roads', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        has_meta: true,
        classes: ['paved', 'highway', 'dirt', 'tunnel', 'rail'],
        lines: { paved: [[-3000, 0, -2000, 500]], highway: [], dirt: [], tunnel: [], rail: [] },
      }),
    });
  });

  await page.route('**/api/map/landmarks', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify([
        {
          id: 'lm-short',
          name: 'Vice Beach Pier',
          category: 'native_waink_landmarks',
          x: -2500,
          y: 200,
          z: 5,
        },
        {
          id: 'lm-long',
          name: 'Head behind the neon laundromat wall to spot the hidden mural next to the dumpster',
          category: 'native_1010_murals',
          x: -2200,
          y: 300,
          z: 6,
        },
      ]),
    });
  });

  await page.goto('/#routes?x=-1200&y=450&z=12.5&theme=day&roads=1&landmarks=1');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('routes-map-frame')).toHaveAttribute('data-map-theme', 'day');
  await page.getByTestId('btn-map-layers').click();
  await expect(page.getByTestId('toggle-roads-layer')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('toggle-landmarks-layer')).toHaveAttribute('aria-pressed', 'true');
  await page.keyboard.press('Escape');
  const readVis = () =>
    page.evaluate(() => {
      const rv = /** @type {any} */ (document.querySelector('gtb-routes-view'));
      const map = rv?.mapInstance;
      if (!map) return null;
      return {
        roads: map.getLayoutProperty('road-graph-paved', 'visibility'),
        landmarks: map.getLayoutProperty('landmarks-layer', 'visibility'),
      };
    });
  await expect.poll(readVis).toMatchObject({ roads: 'visible', landmarks: 'visible' });

  // Switching to #ride and #settings keeps those hashes clean, then switching back preserves #routes?...
  await page.getByTestId('nav-ride').click();
  await expect.poll(() => page.evaluate(() => window.location.hash)).toBe('#ride');
  await page.getByTestId('nav-settings').click();
  await expect.poll(() => page.evaluate(() => window.location.hash)).toBe('#settings');
  await page.getByTestId('nav-routes').click();
  await expect
    .poll(() => page.evaluate(() => window.location.hash))
    .toContain('#routes?x=-1200&y=450&z=12.5&theme=day&roads=1');

  // Zoom in -> hash updates after debounce (default landmarks=true omitted), reload restores theme/overlays/zoom cleanly
  await page.getByTestId('btn-map-zoom-in').click();
  await expect
    .poll(() => page.evaluate(() => window.location.hash))
    .toMatch(/#routes\?x=-1200&y=450&z=13\.5&theme=day&roads=1$/);

  await page.reload();
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('routes-map-frame')).toHaveAttribute('data-map-theme', 'day');
  await page.getByTestId('btn-map-layers').click();
  await expect(page.getByTestId('toggle-roads-layer')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('toggle-landmarks-layer')).toHaveAttribute('aria-pressed', 'true');
  await page.keyboard.press('Escape');

  // Verify P2-1 mapLabel suppression on >36-char walkthrough landmark names while preserving full popover name.
  const mapLabels = await page.evaluate(async () => {
    const { buildLandmarksGeoJson } = /** @type {typeof import('../src/map-common.js')} */ (
      await import(new URL('/src/map-common.js', window.location.origin).href)
    );
    const fc = buildLandmarksGeoJson([
      {
        id: 'short',
        name: 'Vice Beach Pier',
        category: 'native_waink_landmarks',
        x: 0,
        y: 0,
        z: 0,
      },
      {
        id: 'long',
        name: 'Head behind the neon laundromat wall to spot the hidden mural next to the dumpster',
        category: 'native_1010_murals',
        x: 10,
        y: 10,
        z: 0,
      },
    ]);
    return fc.features.map((f) => ({
      id: f.properties?.id,
      name: f.properties?.name,
      mapLabel: f.properties?.mapLabel,
    }));
  });
  expect(mapLabels[0].mapLabel).toBe('Vice Beach Pier');
  expect(mapLabels[1].mapLabel).toBe('');
  expect(mapLabels[1].name.length).toBeGreaterThan(36);
});

test('Routes collapsible Routing controls snap/save options and Elevation Profile <-> Map hover cursor syncs', async ({
  page,
}) => {
  /** @type {Array<Record<string, any>>} */
  const snapBodies = [];
  /** @type {Array<Record<string, any>>} */
  const saveBodies = [];
  /** @type {Record<string, any> | null} */
  let storedRoute = null;

  await page.route('**/api/routes/snap', async (route) => {
    const body = route.request().postDataJSON();
    snapBodies.push(body);
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        anchors: body.anchors,
        waypoints: [
          { x: -3000, y: 500, z: 10, radius_m: 18 },
          { x: -2000, y: 500, z: 35, radius_m: 18 },
        ],
        geometry: [
          { x: -3000, y: 500, z: 10 },
          { x: -2500, y: 500, z: 30 },
          { x: -2000, y: 500, z: 35 },
        ],
        total_distance_m: 1001,
        elev_gain_m: 25,
        profile_samples: [20, 200, 240],
        surface: { paved_m: 800, highway_m: 0, dirt_m: 201, tunnel_m: 0, rail_m: 0 },
        surface_spans: [
          { start_m: 0, end_m: 800, class: 0 },
          { start_m: 800, end_m: 1001, class: 2 },
        ],
        snapped_to_graph: true,
        routing: body.routing,
      }),
    });
  });

  await page.route('**/api/routes', async (route) => {
    if (route.request().method() === 'POST') {
      const body = route.request().postDataJSON();
      saveBodies.push(body);
      storedRoute = {
        id: 'rt-routing-test',
        name: body.name,
        description: '',
        loop_route: body.loop_route,
        reverse: body.reverse,
        anchors: body.anchors,
        waypoints: body.waypoints ?? [],
        geometry: body.geometry ?? [],
        total_distance_m: 1001,
        elev_gain_m: 25,
        profile_samples: [20, 200, 240],
        surface: body.surface,
        surface_spans: body.surface_spans,
        routing: body.routing,
        created_at_unix_s: 1700000000,
        updated_at_unix_s: 1700000000,
      };
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify(storedRoute),
      });
      return;
    }
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        routes: storedRoute
          ? [
              {
                id: storedRoute.id,
                name: storedRoute.name,
                description: '',
                loop_route: storedRoute.loop_route,
                reverse: storedRoute.reverse,
                waypoint_count: storedRoute.waypoints.length,
                anchor_count: storedRoute.anchors.length,
                total_distance_m: storedRoute.total_distance_m,
                elev_gain_m: storedRoute.elev_gain_m,
                profile_samples: storedRoute.profile_samples,
                surface: storedRoute.surface,
                updated_at_unix_s: storedRoute.updated_at_unix_s,
              },
            ]
          : [],
        active_id: null,
        graph_loaded: true,
      }),
    });
  });

  await page.route('**/api/routes/rt-routing-test', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify(storedRoute),
    });
  });

  /**
   * @param {import('@playwright/test').Locator} host
   */
  const readSegStyles = async (host) =>
    host.evaluate(async (el) => {
      const anims = el.getAnimations({ subtree: true });
      await Promise.all(anims.map((a) => a.finished.catch(() => {})));
      const track = el.querySelector('.seg-control');
      const active = el.querySelector('.seg-btn[aria-pressed="true"], .seg-btn.is-active');
      if (!track || !active) return null;
      const ts = getComputedStyle(track);
      const as = getComputedStyle(active);
      return {
        track: {
          backgroundColor: ts.backgroundColor,
          borderTopWidth: ts.borderTopWidth,
          borderTopColor: ts.borderTopColor,
        },
        active: {
          backgroundColor: as.backgroundColor,
          borderTopWidth: as.borderTopWidth,
          borderTopColor: as.borderTopColor,
        },
        trackHeight: track.getBoundingClientRect().height,
        activeHeight: active.getBoundingClientRect().height,
      };
    });

  await page.goto('/#settings');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  const unitsSegStyles = await readSegStyles(page.getByTestId('seg-units'));
  expect(unitsSegStyles).not.toBeNull();

  await page.goto('/#routes');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await page.getByTestId('btn-new-route').click();

  // Routing section starts collapsed with Default badge.
  await expect(page.getByTestId('routing-panel')).toHaveCount(0);
  await expect(page.getByTestId('routing-summary-badge')).toHaveText('Default');

  // Click two points on the MapLibre map to create a draft route.
  const mapEl = page.locator('.routes-maplibre-host');
  const box = await mapEl.boundingBox();
  expect(box).not.toBeNull();
  if (!box) return;
  await page.mouse.click(box.x + box.width * 0.4, box.y + box.height * 0.45);
  await page.mouse.click(box.x + box.width * 0.6, box.y + box.height * 0.45);
  await expect(page.getByTestId('route-profile-chart')).toBeVisible();

  // Expand Routing controls, pick Paved + Avoid highways -> debounced re-snap carries routing options.
  await page.getByTestId('btn-toggle-routing').click();
  await expect(page.getByTestId('routing-panel')).toBeVisible();

  // Routing segmented controls match canonical .seg-control track & active thumb styles.
  const loopSegStyles = await readSegStyles(page.getByTestId('seg-route-loop'));
  const surfaceSegStyles = await readSegStyles(page.getByTestId('seg-routing-surface'));
  const highwaysSegStyles = await readSegStyles(page.getByTestId('seg-routing-highways'));
  expect(loopSegStyles).not.toBeNull();
  expect(surfaceSegStyles?.track).toEqual(loopSegStyles?.track);
  expect(highwaysSegStyles?.track).toEqual(loopSegStyles?.track);
  expect(surfaceSegStyles?.track).toEqual(unitsSegStyles?.track);
  expect(highwaysSegStyles?.track).toEqual(unitsSegStyles?.track);
  expect(surfaceSegStyles?.active).toEqual(loopSegStyles?.active);
  expect(highwaysSegStyles?.active).toEqual(loopSegStyles?.active);
  expect(surfaceSegStyles?.active).toEqual(unitsSegStyles?.active);
  expect(highwaysSegStyles?.active).toEqual(unitsSegStyles?.active);
  expect(unitsSegStyles?.activeHeight).toBe(28);
  expect(loopSegStyles?.activeHeight).toBe(26);
  expect(surfaceSegStyles?.activeHeight).toBe(26);
  expect(highwaysSegStyles?.activeHeight).toBe(26);

  await page.screenshot({
    path: `${SCREENSHOT_DIR}/gtbikevi-routes-builder-routing-night.png`,
    fullPage: true,
  });
  await page.getByTestId('btn-map-layers').click();
  await page.getByTestId('seg-map-theme').getByRole('button', { name: 'Day' }).click();
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('routes-map-frame')).toHaveAttribute('data-map-theme', 'day');
  await page.waitForTimeout(100);
  await page.screenshot({
    path: `${SCREENSHOT_DIR}/gtbikevi-routes-builder-routing-day.png`,
    fullPage: true,
  });
  await page.getByTestId('btn-map-layers').click();
  await page.getByTestId('seg-map-theme').getByRole('button', { name: 'Night' }).click();
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('routes-map-frame')).toHaveAttribute('data-map-theme', 'night');
  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(150);
  await page.screenshot({
    path: `${SCREENSHOT_DIR}/gtbikevi-routes-builder-routing-mobile.png`,
    fullPage: true,
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.waitForTimeout(100);

  await page.getByTestId('seg-routing-surface').getByRole('button', { name: 'Paved' }).click();
  await page.getByTestId('seg-routing-highways').getByRole('button', { name: 'Avoid' }).click();
  await expect(page.getByTestId('routing-summary-badge')).toHaveText('Paved · Avoid Hwys');

  await expect
    .poll(() =>
      snapBodies.some(
        (b) =>
          b.routing?.surface_preference === 'prefer_paved' && b.routing?.highway_penalty === 3.5,
      ),
    )
    .toBe(true);

  // Bidirectional hover sync: hovering Elevation Profile shows crosshair, readout chip, and MapLibre hover cursor.
  const elevSvg = page.locator('.routes-elevation-svg');
  const elevBox = await elevSvg.boundingBox();
  expect(elevBox).not.toBeNull();
  if (!elevBox) return;
  const readHoverCount = () =>
    page.evaluate(() => {
      const rv = /** @type {any} */ (document.querySelector('gtb-routes-view'));
      return (
        rv?.mapInstance?.getSource('route-hover-cursor')?.serialize?.()?.data?.features?.length ?? 0
      );
    });
  await page.mouse.move(elevBox.x + elevBox.width * 0.5, elevBox.y + elevBox.height * 0.5);
  await expect(page.getByTestId('route-hover-hairline')).toBeVisible();
  await expect(page.getByTestId('route-hover-readout')).toBeVisible();
  await expect.poll(readHoverCount).toBe(1);

  // Leaving clears both Elevation Profile crosshair and MapLibre hover cursor.
  await page.mouse.move(elevBox.x + elevBox.width * 0.5, elevBox.y - 40);
  await expect(page.getByTestId('route-hover-hairline')).toHaveCount(0);
  await expect(page.getByTestId('route-hover-readout')).toHaveCount(0);
  await expect.poll(readHoverCount).toBe(0);

  // Save route -> verify outgoing POST /api/routes contains routing options and reload restores them.
  await page.getByTestId('input-route-name').fill('Quiet Paved Loop');
  await page.getByTestId('btn-route-save').click();
  await expect.poll(() => saveBodies.length).toBe(1);
  expect(saveBodies[0].routing.surface_preference).toBe('prefer_paved');
  expect(saveBodies[0].routing.highway_penalty).toBe(3.5);
  await expect(page.getByTestId('routes-view-bar')).toBeVisible();

  await page.reload();
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('routes-view-bar')).toBeVisible();
  await page.getByTestId('btn-route-load-rt-routing-test').click();
  await expect(page.getByTestId('routing-summary-badge')).toHaveText('Paved · Avoid Hwys');
});

test('Zero-CLS audit for #routes floating toast, overlays, and #ride telemetry/Save GPX', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.addInitScript(() => {
    // @ts-ignore
    window.__clsTotal = 0;
    // @ts-ignore
    window.__clsEntries = [];
    const obs = new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        const ls = /** @type {PerformanceEntry & { value: number; hadRecentInput: boolean }} */ (
          entry
        );
        if (!ls.hadRecentInput) {
          // @ts-ignore
          window.__clsTotal += ls.value;
          // @ts-ignore
          window.__clsEntries.push({ value: ls.value, startTime: ls.startTime });
        }
      }
    });
    obs.observe({ type: 'layout-shift', buffered: true });
  });

  await page.route('**/api/map/roads', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        lines: {
          highway: [
            [
              [0, 0],
              [500, 0],
            ],
          ],
          paved: [
            [
              [0, 100],
              [500, 100],
            ],
          ],
          dirt: [],
          tunnel: [],
          rail: [],
        },
      }),
    });
  });
  await page.route('**/api/map/landmarks', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify([
        {
          id: 'lm-cls-1',
          name: 'Vice Pier',
          category: 'native_waink_landmarks',
          x: 100,
          y: 100,
          z: 5,
        },
      ]),
    });
  });
  await page.route('**/api/routes/snap', async (route) => {
    const body = route.request().postDataJSON();
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        anchors: body.anchors,
        waypoints: [
          { x: -1000, y: 200, z: 10, radius_m: 18 },
          { x: 0, y: 200, z: 22, radius_m: 18 },
        ],
        geometry: [
          { x: -1000, y: 200, z: 10 },
          { x: -500, y: 200, z: 18 },
          { x: 0, y: 200, z: 22 },
        ],
        total_distance_m: 1000,
        elev_gain_m: 12,
        profile_samples: [20, 120, 200],
        surface: { paved_m: 1000, highway_m: 0, dirt_m: 0, tunnel_m: 0, rail_m: 0 },
        surface_spans: [{ start_m: 0, end_m: 1000, class: 0 }],
        snapped_to_graph: true,
        routing: body.routing,
      }),
    });
  });
  await page.route('**/api/routes', async (route) => {
    if (route.request().method() === 'POST') {
      const body = route.request().postDataJSON();
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify({
          id: 'rt-round-and-round',
          name: body.name,
          description: '',
          loop_route: body.loop_route,
          reverse: body.reverse,
          routing: body.routing,
          anchors: body.anchors,
          waypoints: body.waypoints ?? [],
          geometry: body.geometry ?? [],
          total_distance_m: 1000,
          elev_gain_m: 12,
          profile_samples: [20, 120, 200],
          updated_at_unix_s: 1700000000,
        }),
      });
      return;
    }
    await route.continue();
  });

  await page.goto('/#routes');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await page.getByTestId('btn-new-route').click();

  const mapEl = page.locator('.routes-maplibre-host');
  const box = await mapEl.boundingBox();
  expect(box).not.toBeNull();
  if (!box) return;
  await page.mouse.click(box.x + box.width * 0.42, box.y + box.height * 0.45);
  await page.mouse.click(box.x + box.width * 0.56, box.y + box.height * 0.45);
  await expect(page.getByTestId('btn-route-save')).toBeEnabled();

  // Reset CLS baseline right before transient toast & overlay checks.
  await page.evaluate(() => {
    // @ts-ignore
    window.__clsTotal = 0;
    // @ts-ignore
    window.__clsEntries = [];
  });

  const savedHeading = page.locator('.routes-float-saved h2');
  const savedTopBefore = await savedHeading.evaluate((el) => el.getBoundingClientRect().top);

  await page.getByTestId('input-route-name').fill('round and round');
  await page.getByTestId('btn-route-save').click();

  const toast = page.getByTestId('routes-feedback');
  await expect(toast).toBeVisible();
  await expect(toast).toContainText('Saved "round and round"');
  expect(await toast.evaluate((el) => getComputedStyle(el).position)).toBe('absolute');

  // Verify the floating toast caused ZERO vertical shift in the Saved Routes card.
  const savedTopDuring = await savedHeading.evaluate((el) => el.getBoundingClientRect().top);
  expect(Math.abs(savedTopDuring - savedTopBefore)).toBeLessThanOrEqual(0.5);

  // Switch Day/Night while toast is open, verify frosted Day toast glass.
  await page.getByTestId('btn-map-layers').click();
  await page.getByTestId('seg-map-theme').getByRole('button', { name: 'Day' }).click();
  await expect(toast).toHaveAttribute('data-map-theme', 'day');
  const dayToastBg = await toast.evaluate((el) => getComputedStyle(el).backgroundColor);
  expect(dayToastBg).toContain('220, 252, 231');
  await page.getByTestId('seg-map-theme').getByRole('button', { name: 'Night' }).click();
  await page.keyboard.press('Escape');

  // Dismiss toast and verify Saved Routes card never moved.
  await toast.getByRole('button', { name: 'Dismiss message' }).click();
  await expect(toast).toBeHidden();
  const savedTopAfter = await savedHeading.evaluate((el) => el.getBoundingClientRect().top);
  expect(Math.abs(savedTopAfter - savedTopBefore)).toBeLessThanOrEqual(0.5);

  // Open Layers popover -> toggle Roads (default OFF -> ON -> OFF) and Landmarks (default ON -> OFF -> ON) overlays.
  await page.getByTestId('btn-map-layers').click();
  await page.getByTestId('toggle-roads-layer').click();
  await expect(page.getByTestId('roads-legend')).toBeVisible();
  await expect(page.getByTestId('landmarks-legend')).toBeVisible();
  await page.getByTestId('toggle-landmarks-layer').click();
  await expect(page.getByTestId('landmarks-legend')).toBeHidden();
  await page.getByTestId('toggle-roads-layer').click();
  await page.getByTestId('toggle-landmarks-layer').click();
  await expect(page.getByTestId('landmarks-legend')).toBeVisible();
  await page.keyboard.press('Escape');

  const routesCls = await page.evaluate(() => {
    // @ts-ignore
    return /** @type {number} */ (window.__clsTotal);
  });
  expect(routesCls).toBeLessThan(0.005);

  // Navigate to #ride and verify telemetry updates + floating Save GPX feedback cause 0.000 CLS.
  await page.getByTestId('nav-ride').click();
  await expect(page.getByTestId('val-power')).toBeVisible();
  await page.evaluate(() => {
    // @ts-ignore
    window.__clsTotal = 0;
  });
  await page.waitForTimeout(800);
  await page.getByTestId('btn-toggle-menu').click();
  await expect(page.getByTestId('lcd-menu')).toBeVisible();
  const backBtnTopBefore = await page
    .getByTestId('btn-menu-back')
    .evaluate((el) => el.getBoundingClientRect().top);
  await page.getByTestId('btn-save-gpx').click();
  await page.waitForTimeout(300);
  const backBtnTopAfter = await page
    .getByTestId('btn-menu-back')
    .evaluate((el) => el.getBoundingClientRect().top);
  expect(Math.abs(backBtnTopAfter - backBtnTopBefore)).toBeLessThanOrEqual(0.5);

  const rideCls = await page.evaluate(() => {
    // @ts-ignore
    return /** @type {number} */ (window.__clsTotal);
  });
  expect(rideCls).toBeLessThan(0.005);
});

test('#routes map tools bar uses non-wrapping SVG icon buttons on desktop and mobile 360px/390px', async ({
  page,
}) => {
  /** @param {number} width @param {number} height @param {number} minBtnSize */
  async function assertSingleRowIconToolbar(width, height, minBtnSize) {
    await page.setViewportSize({ width, height });
    await page.goto('/#routes');
    await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
    const toolbar = page.getByTestId('routes-map-tools');
    await expect(toolbar).toBeVisible();

    const metrics = await toolbar.evaluate((el) => {
      const buttons = Array.from(el.querySelectorAll('button')).filter((b) => {
        const style = getComputedStyle(b);
        return style.display !== 'none' && style.visibility !== 'hidden';
      });
      const rects = buttons.map((b) => {
        const r = b.getBoundingClientRect();
        return {
          top: Math.round(r.top),
          left: Math.round(r.left),
          right: Math.round(r.right),
          width: r.width,
          height: r.height,
          ariaLabel: b.getAttribute('aria-label') ?? '',
          title: b.getAttribute('title') ?? '',
          hasSvg: Boolean(b.querySelector('svg')),
          text: b.textContent?.trim() ?? '',
        };
      });
      const tbRect = el.getBoundingClientRect();
      return {
        rects,
        tbRight: tbRect.right,
        scrollWidth: document.documentElement.scrollWidth,
        viewportWidth: window.innerWidth,
      };
    });

    expect(metrics.rects.length).toBe(4);
    const firstTop = metrics.rects[0].top;
    for (const btn of metrics.rects) {
      expect(btn.top).toBe(firstTop);
      expect(btn.width).toBeGreaterThanOrEqual(minBtnSize);
      expect(btn.height).toBeGreaterThanOrEqual(minBtnSize);
      expect(btn.ariaLabel.length).toBeGreaterThan(0);
      expect(btn.title.length).toBeGreaterThan(0);
      expect(btn.hasSvg).toBe(true);
      expect(btn.text).toBe('');
    }
    expect(metrics.tbRight).toBeLessThanOrEqual(metrics.viewportWidth + 0.5);
    expect(metrics.scrollWidth).toBeLessThanOrEqual(metrics.viewportWidth + 0.5);
  }

  await assertSingleRowIconToolbar(1280, 800, 40);
  await assertSingleRowIconToolbar(390, 844, 44);
  await assertSingleRowIconToolbar(360, 800, 44);

  // Verify Layers popover opens cleanly on mobile, switches theme Night <-> Day, and closes on Escape.
  await page.getByTestId('btn-map-layers').click();
  await expect(page.getByTestId('map-layers-popover')).toBeVisible();
  const dayBtn = page.getByTestId('seg-map-theme').getByRole('button', { name: 'Day' });
  await expect(dayBtn).toHaveAttribute('aria-pressed', 'false');
  await dayBtn.click();
  await expect(page.getByTestId('routes-map-frame')).toHaveAttribute('data-map-theme', 'day');
  const nightBtn = page.getByTestId('seg-map-theme').getByRole('button', { name: 'Night' });
  await expect(nightBtn).toHaveAttribute('aria-pressed', 'false');
  await expect(dayBtn).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('routes-map-tools')).toHaveAttribute('data-map-theme', 'day');
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('map-layers-popover')).toBeHidden();
});

test('#routes mobile center control & distilled route-card layout', async ({ page }) => {
  // 1) Fresh offline session (no trail, no live pos): Center button stays visible & disabled on mobile.
  await page.route('**/api/ride/trail', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({ points: [] }),
    });
  });
  await page.route('**/api/routes', async (route) => {
    if (route.request().method() !== 'GET') {
      await route.continue();
      return;
    }
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        active_id: null,
        graph_loaded: true,
        routes: [
          {
            id: 'round-and-round',
            name: 'Round And Round',
            description: '',
            loop_route: true,
            reverse: false,
            waypoint_count: 2884,
            anchor_count: 14,
            total_distance_m: 265380,
            elev_gain_m: 5312,
            profile_samples: [40, 120, 210, 90, 180],
            surface: {
              paved_m: 122075,
              highway_m: 13269,
              dirt_m: 130036,
              tunnel_m: 0,
              rail_m: 0,
            },
            updated_at_unix_s: 1700000000,
          },
        ],
      }),
    });
  });

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/#routes');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  const centerBtn = page.getByTestId('btn-center-rider');
  await expect(centerBtn).toBeVisible();
  await expect(centerBtn).toBeDisabled();
  await expect(centerBtn).toHaveAttribute('data-rider-state', 'none');
  await expect(page.locator('.map-rider-pin')).toHaveCount(0);

  // Distilled route card: compact height, zero WP noise, icon buttons with accessible names.
  const card = page.getByTestId('route-item-round-and-round');
  await expect(card).toBeVisible();
  await expect(card).not.toContainText('WP');
  await expect(card).toContainText('Ride');
  await expect(card).toContainText('Edit');
  await expect(page.getByTestId('btn-route-export-round-and-round')).toHaveAttribute(
    'aria-label',
    'Export GPX',
  );
  await expect(page.getByTestId('btn-route-delete-round-and-round')).toHaveAttribute(
    'aria-label',
    'Delete route',
  );
  const cardBox = await card.boundingBox();
  expect(cardBox).not.toBeNull();
  expect(cardBox?.height ?? 999).toBeLessThanOrEqual(124);

  // 2) Offline session WITH ride trail: muted last-known marker renders & Center button enables.
  await page.unroute('**/api/ride/trail');
  await page.route('**/api/ride/trail', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        points: [
          { x: -1200, y: 400, z: 12 },
          { x: -800, y: 650, z: 18 },
        ],
      }),
    });
  });
  await page.reload();
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(centerBtn).toBeVisible();
  await expect(centerBtn).toBeEnabled();
  await expect(centerBtn).toHaveAttribute('data-rider-state', 'last-known');
  await expect(page.locator('.map-rider-pin')).toHaveAttribute('data-rider-state', 'last-known');
  await centerBtn.click();
  await expect(centerBtn).toHaveAttribute('aria-pressed', 'true');
});

test('#ride heading-up bearing, amber route + direction arrows, [x, y] trail breadcrumbs z-order, and #routes follow/unfollow on pan', async ({
  page,
}) => {
  /** @type {string[]} */
  const errors = [];
  page.on('pageerror', (err) => errors.push(err.message));

  // Intercept WebSocket to feed deterministic live GTA VI radian headings & active route state.
  await page.addInitScript(() => {
    const OrigWS = window.WebSocket;
    /** @type {Array<(msg: string) => void>} */
    const listeners = [];
    // @ts-ignore
    window.__pushSnap = (/** @type {Record<string, unknown>} */ snap) => {
      for (const fn of listeners) fn(JSON.stringify(snap));
    };
    // @ts-ignore
    window.WebSocket = class MockWS extends EventTarget {
      constructor(/** @type {string | URL} */ url, /** @type {string | string[] | undefined} */ p) {
        super();
        this.url = String(url);
        this.protocol = typeof p === 'string' ? p : '';
        this.readyState = 0;
        this.bufferedAmount = 0;
        this.extensions = '';
        this.binaryType = 'blob';
        /** @type {((ev: Event) => void) | null} */
        this.onopen = null;
        /** @type {((ev: MessageEvent) => void) | null} */
        this.onmessage = null;
        /** @type {((ev: CloseEvent) => void) | null} */
        this.onclose = null;
        /** @type {((ev: Event) => void) | null} */
        this.onerror = null;
        const deliver = (/** @type {string} */ data) => {
          const ev = new MessageEvent('message', { data });
          this.onmessage?.(ev);
          this.dispatchEvent(ev);
        };
        listeners.push(deliver);
        setTimeout(() => {
          this.readyState = 1;
          const openEv = new Event('open');
          this.onopen?.(openEv);
          this.dispatchEvent(openEv);
          deliver(JSON.stringify({ type: 'welcome', client_id: 1 }));
        }, 10);
      }
      send() {}
      close() {
        this.readyState = 3;
      }
      static CONNECTING = 0;
      static OPEN = 1;
      static CLOSING = 2;
      static CLOSED = 3;
    };
    void OrigWS;
  });

  // Rust /api/ride/trail returns [[x, y], ...] 2-element tuples!
  await page.route('**/api/ride/trail', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        points: [
          [-1500, 200],
          [-1200, 200],
          [-900, 200],
        ],
      }),
    });
  });

  const mockRouteDef = {
    id: 'rt-heading-test',
    name: 'East Coast Line',
    description: '',
    loop_route: false,
    reverse: false,
    anchors: [
      { x: -1600, y: 200 },
      { x: -600, y: 200 },
    ],
    waypoints: [
      { x: -1600, y: 200, z: 10, radius_m: 18 },
      { x: -600, y: 200, z: 10, radius_m: 18 },
    ],
    geometry: [
      { x: -1600, y: 200, z: 10 },
      { x: -1100, y: 200, z: 10 },
      { x: -600, y: 200, z: 10 },
    ],
    total_distance_m: 1000,
    elev_gain_m: 0,
    profile_samples: [20, 20, 20],
    updated_at_unix_s: 1700000000,
  };

  await page.route('**/api/routes/rt-heading-test', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify(mockRouteDef),
    });
  });
  await page.route('**/api/routes', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        active_id: 'rt-heading-test',
        graph_loaded: true,
        routes: [
          {
            id: mockRouteDef.id,
            name: mockRouteDef.name,
            description: '',
            loop_route: false,
            reverse: false,
            waypoint_count: 2,
            anchor_count: 2,
            total_distance_m: 1000,
            elev_gain_m: 0,
            profile_samples: [20, 20, 20],
            updated_at_unix_s: 1700000000,
          },
        ],
      }),
    });
  });

  const makeSnap = (
    /** @type {number} */ posX,
    /** @type {number} */ posY,
    /** @type {number} */ headingRad,
    /** @type {'WAIT' | 'BIKE'} */ gameState = 'BIKE',
  ) => ({
    game_state: gameState,
    on_bike: gameState === 'BIKE',
    in_air: false,
    override_enabled: true,
    autopilot: false,
    show_hud: true,
    hud_mode: 'full',
    bike_model: 'road',
    bike_index: 0,
    pipe_connected: false,
    trainer_connected: true,
    sterzo_connected: true,
    hr_connected: true,
    ftms_status: 'mock',
    hrm_status: 'mock',
    sterzo_status: 'mock',
    sim_target: { grade_pct: 0, wind_mps: 0, crr: 0.004, cw: 0.35 },
    web_clients: 1,
    ble_scan: { active: false, devices: [] },
    recording: false,
    power_w: 200,
    cadence_rpm: 85,
    heart_rate_bpm: 140,
    target_speed_kmh: 32,
    actual_speed_kmh: 32,
    raw_grade_pct: 0,
    trainer_grade_pct: 0,
    steer_angle_deg: 0,
    steer_norm: 0,
    distance_m: 100,
    elapsed_s: 15,
    trackpoints: 3,
    last_saved_gpx: null,
    pos_x: posX,
    pos_y: posY,
    heading_rad: headingRad,
    config_exists: true,
    active_route: {
      id: mockRouteDef.id,
      name: mockRouteDef.name,
      loop_route: false,
      reverse: false,
      finished: false,
      current_wp: 1,
      total_wps: 2,
      distance_done_m: 400,
      distance_remaining_m: 600,
      distance_to_next_m: 600,
      total_distance_m: 1000,
      profile_samples: [20, 20, 20],
    },
    control: {
      mock_ftms: true,
      mock_hrm: true,
      mock_sterzo: true,
      mock_grade_override: false,
      mock_power_w: 200,
      mock_cadence_rpm: 85,
      mock_hr_bpm: 140,
      mock_grade_pct: 0,
      mock_steer_deg: 0,
      mock_brake: 0,
      rider_weight_kg: 75,
      ftp_w: 250,
      steer_deadband_deg: 1.5,
      steer_scale: 1,
      steer_mode: 'direct',
      steer_invert: false,
      units: 'metric',
      difficulty: 0.5,
      trainer_mode: 'sim',
      erg_target_w: 200,
      equip_kit: false,
    },
  });

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/#ride');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  // First verify offline active route display & framing (WAIT state).
  // @ts-ignore
  await page.evaluate((s) => window.__pushSnap(s), makeSnap(-1200, 200, 0, 'WAIT'));
  await page.getByTestId('btn-toggle-page').click();
  const minimap = page.getByTestId('ride-minimap');
  await expect(minimap).toBeVisible();
  await expect(page.getByTestId('ride-minimap-maplibre')).toBeVisible();
  const readMinimapState = () =>
    page.evaluate(() => {
      const mm = /** @type {any} */ (document.querySelector('gtb-ride-minimap'));
      const map = mm?.mapInstance;
      if (!map) return null;
      const layerIds = (map.getStyle()?.layers ?? []).map((/** @type {any} */ l) => l.id);
      const getCount = (/** @type {string} */ id) =>
        map.getSource(id)?.serialize?.()?.data?.features?.length ?? 0;
      return {
        bearing: Math.round(map.getBearing() * 10) / 10,
        zoom: Math.round(map.getZoom() * 100) / 100,
        hasActiveRoute: getCount('active-route') > 0,
        hasTrail: getCount('ride-trail') > 0,
        hasLandmarksSource: Boolean(map.getSource('scenic-landmarks')),
        hasLandmarksLayer: layerIds.includes('landmarks-layer'),
        hasLandmarksLabels: layerIds.includes('landmarks-labels'),
        hasShieldsLayer: layerIds.includes('highway-shields-labels'),
        routeColor: map.getPaintProperty('active-route-stroke', 'line-color'),
        trailColor: map.getPaintProperty('ride-trail-stroke', 'line-color'),
        trailAboveRoute:
          layerIds.indexOf('ride-trail-stroke') > layerIds.indexOf('active-route-stroke'),
      };
    });
  await expect.poll(readMinimapState).toMatchObject({
    hasActiveRoute: true,
    hasTrail: true,
    hasLandmarksSource: true,
    hasLandmarksLayer: true,
    hasLandmarksLabels: true,
    hasShieldsLayer: true,
    routeColor: '#38bdf8',
    trailColor: '#e879f9',
    trailAboveRoute: true,
  });

  // Now push live BIKE telemetry & verify radian->bearing conversion and white player arrow.
  // @ts-ignore
  await page.evaluate((s) => window.__pushSnap(s), makeSnap(-1200, 200, Math.PI / 2, 'BIKE'));
  await expect(minimap).toHaveAttribute('data-bearing', '270.0');
  await expect(page.locator('.minimap-chevron polygon')).toHaveAttribute('fill', '#f8fafc');
  await expect
    .poll(async () => {
      const b = (await readMinimapState())?.bearing;
      return typeof b === 'number' ? ((b % 360) + 360) % 360 : null;
    })
    .toBeCloseTo(270, 0);

  // Test PI (South -> 180°) and 3*PI/2 (East -> 90°).
  // @ts-ignore
  await page.evaluate((s) => window.__pushSnap(s), makeSnap(-1100, 200, Math.PI, 'BIKE'));
  await expect(minimap).toHaveAttribute('data-bearing', '180.0');

  // @ts-ignore
  await page.evaluate((s) => window.__pushSnap(s), makeSnap(-1000, 200, (3 * Math.PI) / 2, 'BIKE'));
  await expect(minimap).toHaveAttribute('data-bearing', '90.0');

  // Exercise minimap + / - zoom controls and verify zoom persists across live telemetry updates.
  const zoomInBtn = page.getByTestId('btn-minimap-zoom-in');
  const zoomOutBtn = page.getByTestId('btn-minimap-zoom-out');
  await expect(minimap).toHaveAttribute('data-zoom', '14.50');
  await zoomInBtn.click();
  await expect(minimap).toHaveAttribute('data-zoom', '15.25');
  await expect.poll(async () => (await readMinimapState())?.zoom).toBeCloseTo(15.25, 1);

  // Subsequent live telemetry update must NOT reset userZoom back to 14.5.
  // @ts-ignore
  await page.evaluate((s) => window.__pushSnap(s), makeSnap(-980, 210, (3 * Math.PI) / 2, 'BIKE'));
  await expect(minimap).toHaveAttribute('data-zoom', '15.25');

  // Max zoom disables zoom-in button; zoom-out disables at min zoom.
  await zoomInBtn.click();
  await expect(minimap).toHaveAttribute('data-zoom', '16.00');
  await expect(zoomInBtn).toBeDisabled();
  await zoomOutBtn.click();
  await expect(minimap).toHaveAttribute('data-zoom', '15.25');
  await expect(zoomInBtn).toBeEnabled();
  await zoomOutBtn.click();
  await zoomOutBtn.click();
  await expect(minimap).toHaveAttribute('data-zoom', '13.75');
  for (let i = 0; i < 8; i += 1) {
    if (await zoomOutBtn.isDisabled()) break;
    await zoomOutBtn.click();
  }
  await expect(minimap).toHaveAttribute('data-zoom', '8.00');
  await expect(zoomOutBtn).toBeDisabled();

  // Switch to #routes: verify GPS Blue active route, white rider arrow, magenta trail on top, no WP noise, and Center follow/unfollow on pan.
  await page.getByTestId('nav-routes').click();
  await expect(page.getByTestId('routes-maplibre')).toBeVisible();
  const readRoutesState = () =>
    page.evaluate(() => {
      const rv = /** @type {any} */ (document.querySelector('gtb-routes-view'));
      const map = rv?.mapInstance;
      if (!map) return null;
      const layerIds = (map.getStyle()?.layers ?? []).map((/** @type {any} */ l) => l.id);
      const c = map.getCenter();
      const draftFeatures = map.getSource('route-line')?.serialize?.()?.data?.features ?? [];
      return {
        center: `${c.lng.toFixed(5)},${c.lat.toFixed(5)}`,
        activeColor: map.getPaintProperty('active-route-stroke', 'line-color'),
        trailColor: map.getPaintProperty('ride-trail-stroke', 'line-color'),
        trailAboveRoute:
          layerIds.indexOf('ride-trail-stroke') > layerIds.indexOf('active-route-stroke'),
        draftColors: draftFeatures.map((/** @type {any} */ f) => f.properties?.color),
      };
    });
  await expect.poll(readRoutesState).toMatchObject({
    activeColor: '#38bdf8',
    trailColor: '#e879f9',
    trailAboveRoute: true,
  });
  await expect(page.locator('.map-rider-pin polygon')).toHaveAttribute('fill', '#f8fafc');
  await expect(page.getByTestId('route-profile-stats')).not.toContainText('WP');

  // Verify Edit draft route line uses grade-colored runs (not #f8fafc).
  await page.getByTestId('btn-new-route').click();
  const editBox = await page.locator('.routes-maplibre-host').boundingBox();
  expect(editBox).not.toBeNull();
  if (editBox) {
    await page.mouse.click(editBox.x + editBox.width * 0.45, editBox.y + editBox.height * 0.45);
    await page.mouse.click(editBox.x + editBox.width * 0.58, editBox.y + editBox.height * 0.52);
  }
  await expect
    .poll(async () => (await readRoutesState())?.draftColors?.length ?? 0)
    .toBeGreaterThanOrEqual(1);
  const draftColors = (await readRoutesState())?.draftColors ?? [];
  for (const c of draftColors) {
    expect(['#22c55e', '#cbd5e1', '#f59e0b', '#ef4444']).toContain(c);
  }
  await page.getByTestId('btn-exit-edit').click();

  // Click Center -> activates followingRider (aria-pressed="true"), tracks subsequent rider moves!
  const centerBtn = page.getByTestId('btn-center-rider');
  await centerBtn.click();
  await expect(centerBtn).toHaveAttribute('aria-pressed', 'true');
  const centerBefore = (await readRoutesState())?.center;

  // @ts-ignore
  await page.evaluate((s) => window.__pushSnap(s), makeSnap(-400, 500, (3 * Math.PI) / 2, 'BIKE'));
  await expect.poll(async () => (await readRoutesState())?.center).not.toBe(centerBefore);
  await expect(centerBtn).toHaveAttribute('aria-pressed', 'true');

  // Manually pan/drag the MapLibre canvas -> immediately cancels followingRider (aria-pressed="false")!
  const mapBox = await page.locator('.routes-maplibre-host').boundingBox();
  expect(mapBox).not.toBeNull();
  if (mapBox) {
    const sx = mapBox.x + mapBox.width * 0.5;
    const sy = mapBox.y + mapBox.height * 0.5;
    await page.mouse.move(sx, sy);
    await page.mouse.down();
    await page.mouse.move(sx + 60, sy + 40, { steps: 4 });
    await page.mouse.up();
  }
  await expect(centerBtn).toHaveAttribute('aria-pressed', 'false');

  expect(errors).toEqual([]);
});

test('#routes grade-colored Edit draft (Night/Day), direct intermediate dot drag (>12 anchors), full-width zoomable elevation + minimap brush, and zero-CLS grade legend', async ({
  page,
}) => {
  /** @type {string[]} */
  const errors = [];
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') errors.push(msg.text());
  });

  // Build a 14-anchor route with realistic climbs across 13 km so zoom/minimap/dot-drag are exercised cleanly.
  const anchors = Array.from({ length: 14 }, (_, i) => ({
    x: -2600 + i * 400,
    y: Math.sin(i * 0.55) * 420,
    z: 10 + Math.max(0, Math.sin(i * 0.6)) * 180 + i * 10,
  }));
  const geometry = Array.from({ length: 66 }, (_, i) => {
    const t = i / 65;
    const x = -2600 + t * 5200;
    const y = Math.sin(t * 13 * 0.55) * 420;
    const z = 10 + Math.max(0, Math.sin(t * 13 * 0.6)) * 180 + t * 130;
    return { x, y, z };
  });

  await page.route('**/api/routes/snap', async (route) => {
    const req = JSON.parse(route.request().postData() ?? '{}');
    const pts = Array.isArray(req.anchors) ? req.anchors : [];
    const respGeom = pts.map(
      (/** @type {{ x: number; y: number }} */ p, /** @type {number} */ idx) => ({
        x: p.x,
        y: p.y,
        z: 15 + Math.max(0, Math.sin(idx * 0.7)) * 140 + idx * 8,
      }),
    );
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        anchors: respGeom,
        waypoints: respGeom,
        geometry: respGeom,
        total_distance_m: 6400,
        elev_gain_m: 380,
        profile_samples: [20, 80, 180, 120, 220, 90],
        snapped_to_graph: true,
      }),
    });
  });

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.addInitScript(
    (seed) => {
      window.localStorage.setItem('gtbikevi.routeDraft.v1', JSON.stringify(seed.draft));
      // Track CLS continuously.
      // @ts-ignore
      window.__clsScore = 0;
      const obs = new PerformanceObserver((list) => {
        for (const entry of list.getEntries()) {
          // @ts-ignore
          if (!entry.hadRecentInput) window.__clsScore += entry.value;
        }
      });
      obs.observe({ type: 'layout-shift', buffered: true });

      /** @type {Array<(msg: string) => void>} */
      const listeners = [];
      // @ts-ignore
      window.__pushSnap = (/** @type {Record<string, unknown>} */ snap) => {
        for (const fn of listeners) fn(JSON.stringify(snap));
      };
      // @ts-ignore
      window.WebSocket = class MockWS extends EventTarget {
        constructor(
          /** @type {string | URL} */ url,
          /** @type {string | string[] | undefined} */ p,
        ) {
          super();
          this.url = String(url);
          this.protocol = typeof p === 'string' ? p : '';
          this.readyState = 0;
          this.bufferedAmount = 0;
          this.extensions = '';
          this.binaryType = 'blob';
          /** @type {((ev: Event) => void) | null} */
          this.onopen = null;
          /** @type {((ev: MessageEvent) => void) | null} */
          this.onmessage = null;
          /** @type {((ev: CloseEvent) => void) | null} */
          this.onclose = null;
          /** @type {((ev: Event) => void) | null} */
          this.onerror = null;
          const deliver = (/** @type {string} */ data) => {
            const ev = new MessageEvent('message', { data });
            this.onmessage?.(ev);
            this.dispatchEvent(ev);
          };
          listeners.push(deliver);
          setTimeout(() => {
            this.readyState = 1;
            const openEv = new Event('open');
            this.onopen?.(openEv);
            this.dispatchEvent(openEv);
            deliver(JSON.stringify({ type: 'welcome', client_id: 'c-upgrade' }));
          }, 10);
        }
        send() {}
        close() {
          this.readyState = 3;
        }
      };
    },
    {
      draft: {
        editingRouteId: null,
        name: 'Upgrade Test Route',
        loopRoute: false,
        reverseRoute: false,
        controlPoints: anchors.map((a, i) => ({ id: `cp_seed_${i}`, x: a.x, y: a.y })),
      },
    },
  );

  // Also test View mode full-width expansion with a mocked active route.
  await page.route('**/api/routes/active-upgrade-id', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        id: 'active-upgrade-id',
        name: 'Leonida Ridge Loop',
        description: '',
        loop_route: false,
        reverse: false,
        anchors,
        waypoints: geometry,
        geometry,
        total_distance_m: 5800,
        elev_gain_m: 410,
        profile_samples: [20, 120, 240, 110, 190, 80],
        updated_at_unix_s: 1700000000,
      }),
    });
  });

  await page.goto('/#routes');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('routes-maplibre')).toBeVisible();

  // 0. Route Builder UX: Route Name in top header, Cancel/Save present, NO Clear button, flattened Routing.
  await expect(page.locator('.routes-builder-head [data-testid="input-route-name"]')).toBeVisible();
  await expect(page.getByTestId('btn-exit-edit')).toHaveText('Cancel');
  await expect(page.getByTestId('btn-route-save')).toHaveText('Save');
  await expect(page.getByTestId('btn-route-clear')).toHaveCount(0);
  await expect(page.getByTestId('btn-route-undo')).toBeDisabled();
  await expect(page.getByTestId('btn-route-redo')).toBeDisabled();

  await page.getByTestId('btn-toggle-routing').click();
  const routingBodyBorder = await page
    .getByTestId('routing-panel')
    .evaluate((el) => getComputedStyle(el).borderTopWidth);
  expect(routingBodyBorder).toBe('0px');
  await page.getByTestId('btn-toggle-routing').click();

  // 1. Edit draft palette: grade-colored runs on BOTH Night & Day, high-contrast casing (#0b0f16 Night, #0f172a Day), elevation draft curve uses grade colors (never #f8fafc).
  const readDraftStyle = () =>
    page.evaluate(() => {
      const rv = /** @type {any} */ (document.querySelector('gtb-routes-view'));
      const map = rv?.mapInstance;
      if (!map) return null;
      const features = map.getSource('route-line')?.serialize?.()?.data?.features ?? [];
      return {
        casing: map.getPaintProperty('route-casing', 'line-color'),
        strokeExpr: map.getPaintProperty('route-stroke', 'line-color'),
        colors: features.map((/** @type {any} */ f) => f.properties?.color),
      };
    });
  await expect
    .poll(async () => (await readDraftStyle())?.colors?.length ?? 0)
    .toBeGreaterThanOrEqual(2);
  const nightDraft = await readDraftStyle();
  expect(nightDraft?.casing).toBe('#0b0f16');
  for (const c of nightDraft?.colors ?? []) {
    expect(['#22c55e', '#cbd5e1', '#f59e0b', '#ef4444']).toContain(c);
  }
  const elevStroke = await page.getByTestId('elev-draft-curve').first().getAttribute('stroke');
  expect(['#22c55e', '#cbd5e1', '#f59e0b', '#ef4444']).toContain(elevStroke);
  expect(elevStroke).not.toBe('#f8fafc');

  // Switch to Day map -> dark casing #0f172a stays crisp behind grade colors
  await page.getByTestId('btn-map-layers').click();
  await page.getByTestId('seg-map-theme').getByRole('button', { name: 'Day' }).click();
  await expect.poll(async () => (await readDraftStyle())?.casing).toBe('#0f172a');
  // Switch back to Night map
  await page.getByTestId('seg-map-theme').getByRole('button', { name: 'Night' }).click();
  await page.keyboard.press('Escape');
  await expect.poll(async () => (await readDraftStyle())?.casing).toBe('#0b0f16');

  // 2. Direct drag on an intermediate anchor dot (>12 anchors) without clicking to promote first
  const anchorCountBefore = await page.evaluate(() => {
    const raw = window.localStorage.getItem('gtbikevi.routeDraft.v1');
    return raw ? JSON.parse(raw).controlPoints.length : 0;
  });
  const cp5Before = await page.evaluate(() => {
    const raw = window.localStorage.getItem('gtbikevi.routeDraft.v1');
    return raw ? JSON.parse(raw).controlPoints[5] : null;
  });
  const dotScreenPt = await page.evaluate(async () => {
    const { gameToLngLat } = /** @type {typeof import('../src/map-common.js')} */ (
      await import(new URL('/src/map-common.js', window.location.origin).href)
    );
    const rv = /** @type {any} */ (document.querySelector('gtb-routes-view'));
    const map = rv?.mapInstance;
    const raw = window.localStorage.getItem('gtbikevi.routeDraft.v1');
    const cps = raw ? JSON.parse(raw).controlPoints : [];
    const cp = cps[5] ?? null;
    if (!map || !cp || cps.length < 2) return null;
    // Center map cleanly on cp5 at z=12.5 so the clustered intermediate dot is well inside the viewport.
    map.jumpTo({ center: gameToLngLat(cp.x, cp.y), zoom: 12.5 });
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    const pt = map.project(gameToLngLat(cp.x, cp.y));
    const rect = map.getCanvas().getBoundingClientRect();
    return { x: rect.left + pt.x, y: rect.top + pt.y };
  });
  expect(dotScreenPt).not.toBeNull();
  if (dotScreenPt) {
    await page.mouse.move(dotScreenPt.x, dotScreenPt.y);
    await page.mouse.down();
    await page.mouse.move(dotScreenPt.x + 35, dotScreenPt.y - 60, { steps: 6 });
    await page.mouse.up();
  }
  await expect
    .poll(async () =>
      page.evaluate(() => {
        const raw = window.localStorage.getItem('gtbikevi.routeDraft.v1');
        const cp = raw ? JSON.parse(raw).controlPoints[5] : null;
        return cp ? `${cp.x},${cp.y}` : '';
      }),
    )
    .not.toBe(`${cp5Before?.x},${cp5Before?.y}`);
  const anchorCountAfter = await page.evaluate(() => {
    const raw = window.localStorage.getItem('gtbikevi.routeDraft.v1');
    return raw ? JSON.parse(raw).controlPoints.length : 0;
  });
  expect(
    anchorCountAfter,
    'direct dot drag must move existing anchor without adding a new one',
  ).toBe(anchorCountBefore);

  // 2b. Real immutable Undo/Redo: Undo reverts intermediate dot #5 (NOT trimming last anchor #13!), Redo restores it.
  await expect(page.getByTestId('btn-route-undo')).toBeEnabled();
  await page.getByTestId('btn-route-undo').click();
  await expect
    .poll(async () =>
      page.evaluate(() => {
        const raw = window.localStorage.getItem('gtbikevi.routeDraft.v1');
        const parsed = raw ? JSON.parse(raw) : null;
        return parsed
          ? `${parsed.controlPoints.length}:${parsed.controlPoints[5].x},${parsed.controlPoints[5].y}`
          : '';
      }),
    )
    .toBe(`${anchorCountBefore}:${cp5Before?.x},${cp5Before?.y}`);
  await expect(page.getByTestId('btn-route-redo')).toBeEnabled();
  await page.getByTestId('btn-route-redo').click();
  await expect
    .poll(async () =>
      page.evaluate(() => {
        const raw = window.localStorage.getItem('gtbikevi.routeDraft.v1');
        const cp = raw ? JSON.parse(raw).controlPoints[5] : null;
        return cp ? `${cp.x},${cp.y}` : '';
      }),
    )
    .not.toBe(`${cp5Before?.x},${cp5Before?.y}`);

  // Routing change + Ctrl+Z reverts routing cleanly.
  await page.getByTestId('btn-toggle-routing').click();
  await page.getByTestId('seg-routing-surface').getByRole('button', { name: 'Dirt' }).click();
  await expect(page.getByTestId('routing-summary-badge')).toHaveText('Dirt');
  await page.keyboard.press('Control+z');
  await expect(page.getByTestId('routing-summary-badge')).toHaveText('Default');
  await page.getByTestId('btn-toggle-routing').click();

  // 3. Exit Edit mode via Cancel & verify View mode full-width Elevation Profile (>800px at 1440px)
  await page.getByTestId('btn-exit-edit').click();
  await page.evaluate(
    (payload) => {
      // @ts-ignore
      window.__pushSnap({
        ts_ms: Date.now(),
        active_route: {
          id: 'active-upgrade-id',
          name: 'Leonida Ridge Loop',
          loop_route: false,
          reverse: false,
          current_wp: 1,
          total_wps: payload.geometry.length,
          distance_done_m: 1400,
          distance_remaining_m: 4400,
          total_distance_m: 5800,
          finished: false,
          profile_samples: [20, 120, 240, 110, 190, 80],
        },
        game_state: 'BIKE',
        pos_x: -1200,
        pos_y: 0,
        pos_z: 40,
        heading_rad: 0,
      });
    },
    { geometry },
  );
  await expect(page.getByTestId('route-profile-chart')).toBeVisible();
  await expect
    .poll(() =>
      page.evaluate(() => {
        const rv = /** @type {any} */ (document.querySelector('gtb-routes-view'));
        return rv?.mapInstance?.getPaintProperty('active-route-stroke', 'line-color');
      }),
    )
    .toBe('#38bdf8');

  const profileBoxOpen = await page.locator('.routes-float-profile').boundingBox();
  expect(profileBoxOpen).not.toBeNull();
  expect(profileBoxOpen?.width ?? 0).toBeGreaterThan(800);

  // Collapse Saved Routes -> Elevation Profile expands even wider!
  await page.getByTestId('btn-toggle-saved').click();
  await expect
    .poll(async () => (await page.locator('.routes-float-profile').boundingBox())?.width ?? 0)
    .toBeGreaterThan((profileBoxOpen?.width ?? 0) + 200);
  await page.getByTestId('btn-toggle-saved').click();

  // 4. Drag-to-zoom on main Elevation Profile -> minimap, highlight slice, Reset Zoom
  const readZoomHighlightCount = () =>
    page.evaluate(() => {
      const rv = /** @type {any} */ (document.querySelector('gtb-routes-view'));
      return (
        rv?.mapInstance?.getSource('route-zoom-highlight')?.serialize?.()?.data?.features?.length ??
        0
      );
    });
  const chartSvg = page.locator('.routes-elevation-svg');
  const cBox = await chartSvg.boundingBox();
  expect(cBox).not.toBeNull();
  if (cBox) {
    await page.mouse.move(cBox.x + cBox.width * 0.25, cBox.y + cBox.height * 0.5);
    await page.mouse.down();
    await page.mouse.move(cBox.x + cBox.width * 0.6, cBox.y + cBox.height * 0.5, { steps: 6 });
    await expect(page.getByTestId('elev-zoom-sel-band')).toBeVisible();
    await expect(page.getByTestId('elev-zoom-sel-readout')).toBeVisible();
    await page.mouse.up();
  }
  await expect(page.getByTestId('elevation-minimap')).toBeVisible();
  await expect(page.getByTestId('btn-elevation-reset-zoom')).toBeVisible();
  await expect.poll(readZoomHighlightCount).toBeGreaterThan(0);

  // Pan via overview minimap brush -> moves brush rect X position
  const brush = page.getByTestId('elevation-minimap-brush');
  const brushXBefore = Number(await brush.getAttribute('x'));
  const bBox = await brush.boundingBox();
  expect(bBox).not.toBeNull();
  if (bBox) {
    const bx = bBox.x + bBox.width * 0.5;
    const by = bBox.y + bBox.height * 0.5;
    await page.mouse.move(bx, by);
    await page.mouse.down();
    await page.mouse.move(bx + 120, by, { steps: 5 });
    await page.mouse.up();
  }
  await expect
    .poll(async () => Number(await brush.getAttribute('x')))
    .toBeGreaterThan(brushXBefore + 20);

  // Reset Zoom hides minimap, Reset Zoom button, and highlight slice
  await page.getByTestId('btn-elevation-reset-zoom').click();
  await expect(page.getByTestId('elevation-minimap')).toHaveCount(0);
  await expect(page.getByTestId('btn-elevation-reset-zoom')).toHaveCount(0);
  await expect.poll(readZoomHighlightCount).toBe(0);

  // 5. Grade Color Bands popover opens with all 4 bands, 0 CLS, and closes on Escape
  // @ts-ignore
  const clsBefore = await page.evaluate(() => window.__clsScore ?? 0);
  const legendBtn = page.getByTestId('btn-grade-legend');
  await legendBtn.click();
  await expect(legendBtn).toHaveAttribute('aria-expanded', 'true');
  const popover = page.getByTestId('grade-legend-popover');
  await expect(popover).toBeVisible();
  await expect(popover.locator('[data-grade-band]')).toHaveCount(4);
  await expect(popover).toContainText('≤ -1%');
  await expect(popover).toContainText('-1% to 3%');
  await expect(popover).toContainText('3% to 8%');
  await expect(popover).toContainText('≥ 8%');
  // @ts-ignore
  const clsAfter = await page.evaluate(() => window.__clsScore ?? 0);
  expect(clsAfter - clsBefore).toBeLessThan(0.005);

  await page.keyboard.press('Escape');
  await expect(popover).toHaveCount(0);
  await expect(legendBtn).toHaveAttribute('aria-expanded', 'false');

  expect(errors).toEqual([]);
});

test('#routes Ride shows Join Closest vs Route to Start when far from start and sends start_mode: nearest', async ({
  page,
}) => {
  /** @type {string[]} */
  const errors = [];
  /** @type {Array<Record<string, unknown>>} */
  const activateBodies = [];
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') errors.push(msg.text());
  });

  const routeGeom = [
    { x: -2000, y: 0, z: 10 },
    { x: -1000, y: 0, z: 20 },
    { x: 0, y: 0, z: 30 },
    { x: 1000, y: 0, z: 25 },
  ];

  await page.route('**/api/routes', async (route) => {
    if (route.request().method() === 'GET') {
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify({
          routes: [
            {
              id: 'rt-join-test',
              name: 'Coastal Join Loop',
              description: '',
              loop_route: false,
              reverse: false,
              waypoint_count: 4,
              anchor_count: 2,
              total_distance_m: 3000,
              elev_gain_m: 45,
              profile_samples: [10, 80, 160, 120],
              updated_at_unix_s: 1700000000,
            },
          ],
        }),
      });
      return;
    }
    await route.continue();
  });

  await page.route('**/api/routes/rt-join-test', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        id: 'rt-join-test',
        name: 'Coastal Join Loop',
        description: '',
        loop_route: false,
        reverse: false,
        anchors: [
          { x: -2000, y: 0, z: 10 },
          { x: 1000, y: 0, z: 25 },
        ],
        waypoints: routeGeom,
        geometry: routeGeom,
        total_distance_m: 3000,
        elev_gain_m: 45,
        profile_samples: [10, 80, 160, 120],
        updated_at_unix_s: 1700000000,
      }),
    });
  });

  await page.route('**/api/routes/activate', async (route) => {
    const body = JSON.parse(route.request().postData() ?? '{}');
    activateBodies.push(body);
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        id: 'rt-join-test',
        name: 'Coastal Join Loop',
        loop_route: false,
        reverse: false,
        current_wp: 2,
        total_wps: 4,
        distance_done_m: 0,
        distance_remaining_m: 1000,
        total_distance_m: 3000,
        finished: false,
        profile_samples: [10, 80, 160, 120],
      }),
    });
  });

  await page.addInitScript(() => {
    // @ts-ignore
    window.WebSocket = class MockWS extends EventTarget {
      constructor(/** @type {string | URL} */ url, /** @type {string | string[] | undefined} */ p) {
        super();
        this.url = String(url);
        this.protocol = typeof p === 'string' ? p : '';
        this.readyState = 0;
        this.bufferedAmount = 0;
        this.extensions = '';
        this.binaryType = 'blob';
        /** @type {((ev: Event) => void) | null} */
        this.onopen = null;
        /** @type {((ev: MessageEvent) => void) | null} */
        this.onmessage = null;
        /** @type {((ev: CloseEvent) => void) | null} */
        this.onclose = null;
        /** @type {((ev: Event) => void) | null} */
        this.onerror = null;
        setTimeout(() => {
          this.readyState = 1;
          this.onopen?.(new Event('open'));
          this.dispatchEvent(new Event('open'));
          const deliver = (/** @type {Record<string, unknown>} */ msg) => {
            const ev = new MessageEvent('message', { data: JSON.stringify(msg) });
            this.onmessage?.(ev);
            this.dispatchEvent(ev);
          };
          deliver({ type: 'welcome', client_id: 'c-join' });
          // Rider is 2000m from route start (-2000, 0), but only 150m from midpoint (0, 0)!
          deliver({
            ts_ms: Date.now(),
            game_state: 'BIKE',
            pos_x: 0,
            pos_y: 150,
            pos_z: 30,
            heading_rad: 0,
          });
        }, 10);
      }
      send() {}
      close() {
        this.readyState = 3;
      }
    };
  });

  await page.goto('/#routes');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('saved-routes-list')).toContainText('Coastal Join Loop');

  // Click Ride while far from start -> shows Join Closest & Route to Start inline choice.
  await page.getByTestId('btn-route-start-rt-join-test').click();
  await expect(page.getByTestId('route-start-choice-rt-join-test')).toBeVisible();
  await expect(page.getByTestId('btn-start-nearest')).toContainText('Join Closest');
  await expect(page.getByTestId('btn-start-from-start')).toContainText('Route to Start');

  // Click Join Closest -> sends start_mode: "nearest".
  await page.getByTestId('btn-start-nearest').click();
  await expect.poll(() => activateBodies.length).toBe(1);
  expect(activateBodies[0]).toMatchObject({
    id: 'rt-join-test',
    start_mode: 'nearest',
  });
  await expect(page.getByTestId('route-start-choice-rt-join-test')).toHaveCount(0);

  expect(errors).toEqual([]);
});

test('PWA manifest/icons/sw headers and manual brake slider lives in Settings -> Advanced', async ({
  page,
  request,
}) => {
  /** @type {string[]} */
  const errors = [];
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(msg.text());
    }
  });

  // 1. Web App Manifest returns valid JSON with standalone display and valid PNG icons.
  const manifestRes = await request.get('/manifest.webmanifest');
  expect(manifestRes.status()).toBe(200);
  const manifest = await manifestRes.json();
  expect(manifest.display).toBe('standalone');
  expect(Array.isArray(manifest.icons)).toBe(true);
  expect(manifest.icons.length).toBeGreaterThanOrEqual(3);
  for (const icon of manifest.icons) {
    const iconRes = await request.get(icon.src);
    expect(iconRes.status(), icon.src).toBe(200);
    expect(iconRes.headers()['content-type'] ?? '').toContain('image/png');
  }
  const appleIconRes = await request.get('/assets/icons/apple-touch-icon.png');
  expect(appleIconRes.status()).toBe(200);
  expect(appleIconRes.headers()['content-type'] ?? '').toContain('image/png');

  // 2. Network-only pass-through Service Worker is served with Cache-Control: no-cache.
  const swRes = await request.get('/sw.js');
  expect(swRes.status()).toBe(200);
  expect(swRes.headers()['content-type'] ?? '').toMatch(/javascript/);
  expect(swRes.headers()['cache-control'] ?? '').toContain('no-cache');
  const swBody = await swRes.text();
  expect(swBody).not.toContain('caches.open');

  // 3. Verify FTMS Mock drawer has NO #mock-brake, while #settings -> Advanced DOES have #mock-brake and patches mock_brake.
  /** @type {Array<{ type?: string; patch?: Record<string, unknown> }>} */
  const sentPatches = [];
  page.on('websocket', (ws) => {
    ws.on('framesent', (frame) => {
      try {
        const parsed = JSON.parse(String(frame.payload));
        if (parsed?.type === 'patch') {
          sentPatches.push(parsed);
        }
      } catch {
        // Ignore non-JSON frames.
      }
    });
  });

  await page.goto('/#settings');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await page.getByTestId('seg-mode-ftms').getByRole('button', { name: 'Mock' }).click();
  await expect(page.getByTestId('drawer-mock-ftms')).toBeVisible();
  await expect(page.getByTestId('drawer-mock-ftms').locator('#mock-brake')).toHaveCount(0);
  await expect(page.getByTestId('drawer-mock-ftms')).not.toContainText('Brake');

  const advanced = page.getByTestId('settings-advanced');
  await expect(advanced).not.toHaveAttribute('open', '');
  await advanced.locator('summary').click();
  await expect(advanced).toHaveAttribute('open', '');

  const brakeInput = advanced.locator('#mock-brake');
  await expect(brakeInput).toBeVisible();
  await brakeInput.fill('0.5');
  await brakeInput.dispatchEvent('input');
  await expect(advanced).toContainText('50%');
  await expect.poll(() => sentPatches.some((p) => p.patch?.mock_brake === 0.5)).toBe(true);

  // Reset brake back to 0 and confirm #mock-brake stays visible in Hardware mode too.
  await brakeInput.fill('0');
  await brakeInput.dispatchEvent('input');
  await expect(advanced).toContainText('0%');
  await page.getByTestId('seg-mode-ftms').getByRole('button', { name: 'Hardware' }).click();
  await expect(page.getByTestId('drawer-mock-ftms')).toBeHidden();
  await expect(brakeInput).toBeVisible();

  expect(errors).toEqual([]);
});

test('IN-GAME speed divergence gate debounces enter/exit, keeps hysteresis, and hides immediately off-bike', async ({
  page,
}) => {
  /** @type {string[]} */
  const errors = [];
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(msg.text());
    }
  });

  /** @type {import('@playwright/test').WebSocketRoute | null} */
  let activeWs = null;
  await page.routeWebSocket('**/ws', (ws) => {
    activeWs = ws;
    ws.send(JSON.stringify({ type: 'welcome', client_id: 1 }));
  });

  /**
   * @param {boolean} onBike
   * @param {number} targetKmh
   * @param {number} actualKmh
   */
  const pushSpeed = (onBike, targetKmh, actualKmh) => {
    activeWs?.send(
      JSON.stringify({
        game_state: onBike ? 'BIKE' : 'WAIT',
        on_bike: onBike,
        in_air: false,
        override_enabled: true,
        autopilot: false,
        show_hud: true,
        hud_mode: 'full',
        bike_model: 'road',
        bike_index: 0,
        pipe_connected: false,
        trainer_connected: true,
        sterzo_connected: true,
        hr_connected: true,
        ftms_status: {
          source: 'mock',
          connected: true,
          device_name: 'Mock Trainer',
          native_scanning: false,
          owner_client_id: null,
          native_target: 'auto',
          pinned_device_name: null,
        },
        hrm_status: {
          source: 'mock',
          connected: true,
          device_name: 'Mock HRM',
          native_scanning: false,
          owner_client_id: null,
          native_target: 'auto',
          pinned_device_name: null,
        },
        sterzo_status: {
          source: 'mock',
          connected: true,
          device_name: 'Mock Sterzo',
          native_scanning: false,
          owner_client_id: null,
          native_target: 'auto',
          pinned_device_name: null,
        },
        sim_target: { grade_pct: 1.1, wind_mps: 0, crr: 0.004, cw: 0.35 },
        web_clients: 1,
        ble_scan: {
          scanning: false,
          filter: null,
          devices: [],
          error: null,
          native_ble_available: false,
        },
        recording: false,
        power_w: 150,
        cadence_rpm: 85,
        heart_rate_bpm: 0,
        target_speed_kmh: targetKmh,
        actual_speed_kmh: actualKmh,
        raw_grade_pct: 1.1,
        trainer_grade_pct: 0.6,
        steer_angle_deg: 0,
        steer_norm: 0,
        distance_m: 1200,
        elapsed_s: 120,
        trackpoints: 10,
        last_saved_gpx: null,
        elev_m: 16,
        config_exists: true,
        control: {
          mock_enabled: true,
          mock_ftms: true,
          mock_hrm: true,
          mock_sterzo: true,
          mock_watts: 150,
          mock_cadence: 85,
          mock_hr: 0,
          mock_steer_deg: 0,
          mock_brake: 0,
          mock_grade_override: false,
          mock_grade_pct: 0,
          rider_weight_kg: 75,
          ftp_w: 250,
          trainer_difficulty_pct: 50,
          slope_scale: 0.5,
          steer_mode: 'native',
          invert_steer: false,
          steer_deadband_deg: 1.5,
          steer_scale: 1,
          autopilot_mode: 'native_ai',
          units: 'metric',
        },
      }),
    );
  };

  await page.goto('/#ride');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');

  // Flicker below 1000 ms is rejected.
  pushSpeed(true, 32, 30);
  await expect(page.getByTestId('val-speed')).toContainText('32.0');
  await expect(page.getByTestId('val-speed-actual')).toHaveCount(0);
  await page.waitForTimeout(450);
  await expect(page.getByTestId('val-speed-actual')).toHaveCount(0);
  pushSpeed(true, 32, 31.2); // 0.8 < 1.3 resets pending enter dwell
  await page.waitForTimeout(750);
  await expect(page.getByTestId('val-speed-actual')).toHaveCount(0);

  // Sustained >= 1.3 km/h divergence enters via real 1000 ms dwell timer (no second packet sent).
  pushSpeed(true, 32, 30);
  await expect(page.getByTestId('val-speed-actual')).toHaveCount(0);
  await expect(page.getByTestId('val-speed-actual')).toContainText('30.0 IN-GAME', {
    timeout: 3000,
  });

  // Inside hysteresis deadband (0.8 km/h) stays visible past 2000 ms.
  pushSpeed(true, 32, 31.2);
  await page.waitForTimeout(2200);
  await expect(page.getByTestId('val-speed-actual')).toContainText('31.2 IN-GAME');

  // Convergence (<= 0.5 km/h) stays visible briefly, then hides via real 2000 ms exit dwell timer.
  pushSpeed(true, 32, 31.6);
  await page.waitForTimeout(500);
  await expect(page.getByTestId('val-speed-actual')).toBeVisible();
  await expect(page.getByTestId('val-speed-actual')).toHaveCount(0, { timeout: 3000 });

  // Re-enter and verify immediate hide when stepping off the bike.
  pushSpeed(true, 32, 30);
  await expect(page.getByTestId('val-speed-actual')).toContainText('30.0 IN-GAME', {
    timeout: 3000,
  });
  pushSpeed(false, 32, 0);
  await expect(page.getByTestId('val-speed-actual')).toHaveCount(0);

  expect(errors).toEqual([]);
});

test('#routes desktop Route Points list expands to stage height and map clicks scroll to focused row without drag yank', async ({
  page,
}) => {
  /** @type {string[]} */
  const errors = [];
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(msg.text());
    }
  });

  const pointCount = 40;
  const anchors = Array.from({ length: pointCount }, (_, i) => ({
    x: -3600 + i * 180,
    y: Math.sin(i * 0.35) * 650,
    z: 12 + Math.max(0, Math.sin(i * 0.25)) * 120 + i * 2,
  }));

  await page.route('**/api/routes/snap', async (route) => {
    const req = JSON.parse(route.request().postData() ?? '{}');
    const pts = Array.isArray(req.anchors) ? req.anchors : [];
    const respGeom = pts.map(
      (/** @type {{ x: number; y: number }} */ p, /** @type {number} */ idx) => ({
        x: p.x,
        y: p.y,
        z: 12 + Math.max(0, Math.sin(idx * 0.25)) * 120 + idx * 2,
      }),
    );
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        anchors: respGeom,
        waypoints: respGeom,
        geometry: respGeom,
        total_distance_m: 8200,
        elev_gain_m: 340,
        profile_samples: [15, 60, 120, 80, 140, 70],
        snapped_to_graph: true,
      }),
    });
  });

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.addInitScript(
    (seed) => {
      window.localStorage.setItem('gtbikevi.routeDraft.v1', JSON.stringify(seed.draft));
      // @ts-ignore
      window.WebSocket = class MockWS extends EventTarget {
        constructor(
          /** @type {string | URL} */ url,
          /** @type {string | string[] | undefined} */ p,
        ) {
          super();
          this.url = String(url);
          this.protocol = typeof p === 'string' ? p : '';
          this.readyState = 0;
          /** @type {((ev: Event) => void) | null} */
          this.onopen = null;
          /** @type {((ev: MessageEvent) => void) | null} */
          this.onmessage = null;
          /** @type {((ev: CloseEvent) => void) | null} */
          this.onclose = null;
          /** @type {((ev: Event) => void) | null} */
          this.onerror = null;
          setTimeout(() => {
            this.readyState = 1;
            this.onopen?.(new Event('open'));
            this.dispatchEvent(new Event('open'));
            const ev = new MessageEvent('message', {
              data: JSON.stringify({ type: 'welcome', client_id: 'c-points-ux' }),
            });
            this.onmessage?.(ev);
            this.dispatchEvent(ev);
          }, 10);
        }
        send() {}
        close() {
          this.readyState = 3;
        }
      };
    },
    {
      draft: {
        editingRouteId: null,
        name: 'Leonida Grand Tour',
        loopRoute: false,
        reverseRoute: false,
        controlPoints: anchors.map((a, i) => ({
          id: `cp_ux_${i}`,
          x: a.x,
          y: a.y,
        })),
      },
    },
  );

  await page.goto('/#routes');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('routes-maplibre')).toBeVisible();
  await expect(page.getByTestId('btn-toggle-all-points')).toContainText('Show all 40 points');

  // Helper to get screen position for an anchor index after centering map on it and waiting for rendered tiles/layers.
  const projectAnchor = (/** @type {number} */ idx, /** @type {boolean} */ waitForDot = false) =>
    page.evaluate(
      async ({ targetIdx, expectDot }) => {
        const { gameToLngLat } = /** @type {typeof import('../src/map-common.js')} */ (
          await import(new URL('/src/map-common.js', window.location.origin).href)
        );
        const rv = /** @type {any} */ (document.querySelector('gtb-routes-view'));
        const map = rv?.mapInstance;
        const raw = window.localStorage.getItem('gtbikevi.routeDraft.v1');
        const cps = raw ? JSON.parse(raw).controlPoints : [];
        const cp = cps[targetIdx];
        if (!map || !cp) return null;
        map.jumpTo({ center: gameToLngLat(cp.x, cp.y), zoom: 12.5 });
        for (let attempt = 0; attempt < 30; attempt += 1) {
          await new Promise((resolve) => requestAnimationFrame(resolve));
          const pt = map.project(gameToLngLat(cp.x, cp.y));
          if (!expectDot) {
            if (attempt >= 2) {
              const rect = map.getCanvas().getBoundingClientRect();
              return { x: rect.left + pt.x, y: rect.top + pt.y };
            }
            continue;
          }
          if (map.getLayer('route-anchors-dots-layer')) {
            const hits = map.queryRenderedFeatures(pt, { layers: ['route-anchors-dots-layer'] });
            if (hits.some((/** @type {any} */ f) => f.properties?.index === targetIdx)) {
              const rect = map.getCanvas().getBoundingClientRect();
              return { x: rect.left + pt.x, y: rect.top + pt.y };
            }
          }
        }
        return null;
      },
      { targetIdx: idx, expectDot: waitForDot },
    );

  // 1. Clicking a clustered dot while list is collapsed MUST focus it without auto-expanding.
  await expect.poll(async () => (await projectAnchor(20, true)) !== null).toBe(true);
  const dot20Screen = await projectAnchor(20, true);
  expect(dot20Screen).not.toBeNull();
  if (dot20Screen) {
    await page.mouse.click(dot20Screen.x, dot20Screen.y);
  }
  await expect(page.locator('.route-point-row[data-point-index="20"]')).toHaveClass(/is-focused/);
  await expect(page.getByTestId('btn-toggle-all-points')).toContainText('Show all 40 points');
  await expect(page.locator('.route-point-row[data-point-index]')).toHaveCount(3);

  // 2. Expand all 40 points -> tall desktop Route Points list fills vertical space with zero overlap.
  await page.getByTestId('btn-toggle-all-points').click();
  await expect(page.locator('.route-point-row[data-point-index]')).toHaveCount(40);
  await expect(page.getByTestId('btn-toggle-all-points')).toContainText('Show fewer');

  const layout = await page.evaluate(() => {
    const stage = document.querySelector('.routes-stage')?.getBoundingClientRect();
    const builder = document.querySelector('.routes-float-builder')?.getBoundingClientRect();
    const list = document.querySelector('[data-testid="route-points-list"]');
    const listRect = list?.getBoundingClientRect();
    const profile = document.querySelector('.routes-float-profile')?.getBoundingClientRect();
    return {
      stageBottom: stage?.bottom ?? 0,
      builderBottom: builder?.bottom ?? 0,
      builderRight: builder?.right ?? 0,
      profileLeft: profile?.left ?? 0,
      listHeight: listRect?.height ?? 0,
      listScrollable: list ? list.scrollHeight > list.clientHeight : false,
      docScrollHeight: document.documentElement.scrollHeight,
      docScrollWidth: document.documentElement.scrollWidth,
    };
  });
  expect(
    layout.listHeight,
    'expanded desktop route points list grows well past 184px',
  ).toBeGreaterThan(420);
  expect(layout.listScrollable).toBe(true);
  expect(layout.builderBottom).toBeLessThanOrEqual(layout.stageBottom - 10);
  expect(layout.stageBottom - layout.builderBottom).toBeLessThanOrEqual(20);
  expect(layout.builderRight, 'builder must stay clear of elevation profile').toBeLessThan(
    layout.profileLeft,
  );
  expect(layout.docScrollHeight).toBeLessThanOrEqual(900);
  expect(layout.docScrollWidth).toBeLessThanOrEqual(1440);

  // 3. Reset list scroll to top, click clustered dot #28 -> scrolls row #28 into view & highlights it.
  await page.evaluate(() => {
    const list = document.querySelector('[data-testid="route-points-list"]');
    if (list) list.scrollTop = 0;
  });
  const dot28Screen = await projectAnchor(28, true);
  expect(dot28Screen).not.toBeNull();
  if (dot28Screen) {
    await page.mouse.click(dot28Screen.x, dot28Screen.y);
  }
  const row28 = page.locator('.route-point-row[data-point-index="28"]');
  await expect(row28).toHaveClass(/is-focused/);
  await expect(row28).toHaveClass(/is-highlighted/);
  await expect
    .poll(async () =>
      page.evaluate(() => {
        const list = document.querySelector('[data-testid="route-points-list"]');
        const row = document.querySelector('.route-point-row[data-point-index="28"]');
        if (!list || !row) return null;
        const lr = list.getBoundingClientRect();
        const rr = row.getBoundingClientRect();
        const innerTop = lr.top + list.clientTop;
        const innerBottom = innerTop + list.clientHeight;
        return {
          scrollTop: list.scrollTop,
          inView: rr.top >= innerTop - 1 && rr.bottom <= innerBottom + 1,
          winScrollY: window.scrollY,
        };
      }),
    )
    .toMatchObject({ inView: true, winScrollY: 0 });
  const scrollAfterDot28 = await page.evaluate(
    () => document.querySelector('[data-testid="route-points-list"]')?.scrollTop ?? 0,
  );
  expect(scrollAfterDot28).toBeGreaterThan(100);

  await page.screenshot({
    path: `${SCREENSHOT_DIR}/gtbikevi-routes-points-expanded-desktop.png`,
  });

  // 4. Click direct .map-anchor-pin (Start pin, index 0) -> scrolls back up to row 0 & highlights it.
  await projectAnchor(0);
  const startPin = page.locator('.map-anchor-pin.is-start');
  await expect(startPin).toBeVisible();
  await startPin.click();
  const row0 = page.locator('.route-point-row[data-point-index="0"]');
  await expect(row0).toHaveClass(/is-focused/);
  await expect(row0).toHaveClass(/is-highlighted/);
  await expect
    .poll(async () =>
      page.evaluate(() => {
        const list = document.querySelector('[data-testid="route-points-list"]');
        const row = document.querySelector('.route-point-row[data-point-index="0"]');
        if (!list || !row) return null;
        const lr = list.getBoundingClientRect();
        const rr = row.getBoundingClientRect();
        const innerTop = lr.top + list.clientTop;
        const innerBottom = innerTop + list.clientHeight;
        return {
          scrollTop: list.scrollTop,
          inView: rr.top >= innerTop - 1 && rr.bottom <= innerBottom + 1,
          winScrollY: window.scrollY,
        };
      }),
    )
    .toMatchObject({ inView: true, scrollTop: 0, winScrollY: 0 });

  // 5. Dragging .map-anchor-pin MUST NOT yank the list back to row 0, append a point, or apply is-highlighted.
  await page.evaluate(() => {
    const list = document.querySelector('[data-testid="route-points-list"]');
    if (list) list.scrollTop = list.scrollHeight;
  });
  const scrollAtBottom = await page.evaluate(
    () => document.querySelector('[data-testid="route-points-list"]')?.scrollTop ?? 0,
  );
  expect(scrollAtBottom).toBeGreaterThan(200);
  const startBox = await startPin.boundingBox();
  expect(startBox).not.toBeNull();
  if (startBox) {
    const sx = startBox.x + startBox.width * 0.5;
    const sy = startBox.y + startBox.height * 0.5;
    await page.mouse.move(sx, sy);
    await page.mouse.down();
    await page.mouse.move(sx + 40, sy + 20, { steps: 6 });
    await page.mouse.up();
  }
  await page.waitForTimeout(250);
  const afterDrag = await page.evaluate(() => ({
    count: document.querySelectorAll('.route-point-row[data-point-index]').length,
    scrollTop: document.querySelector('[data-testid="route-points-list"]')?.scrollTop ?? 0,
    highlighted: document
      .querySelector('.route-point-row[data-point-index="0"]')
      ?.classList.contains('is-highlighted'),
  }));
  expect(afterDrag.count).toBe(40);
  expect(afterDrag.scrollTop).toBeCloseTo(scrollAtBottom, 0);
  expect(afterDrag.highlighted).toBe(false);

  // 6. Reverse mode preserves canonical data-point-index scrolling.
  await page.getByTestId('seg-route-reverse').getByRole('button', { name: 'Reverse' }).click();
  await page.evaluate(() => {
    const list = document.querySelector('[data-testid="route-points-list"]');
    if (list) list.scrollTop = list.scrollHeight;
  });
  const revDot28 = await projectAnchor(28, true);
  expect(revDot28).not.toBeNull();
  if (revDot28) {
    await page.mouse.click(revDot28.x, revDot28.y);
  }
  const revRow28 = page.locator('.route-point-row[data-point-index="28"]');
  await expect(revRow28).toHaveAttribute('data-testid', 'route-point-11');
  await expect(revRow28).toHaveClass(/is-focused/);
  await expect(revRow28).toHaveClass(/is-highlighted/);
  await expect
    .poll(async () =>
      page.evaluate(() => {
        const list = document.querySelector('[data-testid="route-points-list"]');
        const row = document.querySelector('.route-point-row[data-point-index="28"]');
        if (!list || !row) return false;
        const lr = list.getBoundingClientRect();
        const rr = row.getBoundingClientRect();
        const innerTop = lr.top + list.clientTop;
        const innerBottom = innerTop + list.clientHeight;
        return rr.top >= innerTop - 1 && rr.bottom <= innerBottom + 1;
      }),
    )
    .toBe(true);

  // 7. Tablet-desktop breakpoint (940x800): no overlap with elevation profile.
  await page.setViewportSize({ width: 940, height: 800 });
  await expect
    .poll(async () =>
      page.evaluate(() => {
        const stage = document.querySelector('.routes-stage')?.getBoundingClientRect();
        const builder = document.querySelector('.routes-float-builder')?.getBoundingClientRect();
        const profile = document.querySelector('.routes-float-profile')?.getBoundingClientRect();
        return Boolean(
          stage &&
            builder &&
            profile &&
            builder.right < profile.left &&
            builder.bottom <= stage.bottom - 10,
        );
      }),
    )
    .toBe(true);

  // 8. Mobile (<=900px) bottom-sheet keeps its existing 150px max-height cap untouched.
  await page.setViewportSize({ width: 390, height: 844 });
  await expect
    .poll(async () =>
      page.evaluate(() => {
        const list = document.querySelector('[data-testid="route-points-list"]');
        return list ? Number.parseFloat(getComputedStyle(list).maxHeight) : -1;
      }),
    )
    .toBe(150);

  expect(errors).toEqual([]);
});

test('#routes Wave 3B-1: green bike/downhill/hazard layers, Layers popover, warnings, local build, and overflow checks', async ({
  page,
}) => {
  /** @type {string[]} */
  const errors = [];
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(msg.text());
    }
  });

  let roadsFetches = 0;
  /** @type {Array<Record<string, unknown>>} */
  const syncBodies = [];
  /** @type {Array<Record<string, unknown>>} */
  const snapBodies = [];
  let rebuildPhase = 'idle';

  const mockRoads = {
    has_meta: true,
    classes: ['paved', 'highway', 'dirt', 'tunnel', 'rail'],
    lines: {
      paved: [[3000, -4000, 3400, -3600]],
      highway: [[2500, -3500, 3500, -3500]],
      dirt: [[3100, -4100, 3500, -3700]],
      tunnel: [],
      rail: [],
    },
    bike: {
      bike_lane: [
        [
          [3200, -3900],
          [3600, -3900],
          [3600, -3500],
        ],
      ],
      paved_path: [
        [
          [3200, -4100],
          [3700, -4100],
        ],
      ],
      unpaved_trail: [
        [
          [3200, -4300],
          [3700, -4300],
        ],
      ],
      downhill_routes: [
        {
          id: 'dh-1',
          label: 'Mt. Kalaga DH 1',
          drop_m: -151,
          length_m: 1200,
          avg_grade_pct: -12.6,
          points: [
            [3300, -3300, 220],
            [3700, -3450, 140],
            [4050, -3650, 69],
          ],
        },
      ],
    },
    hazards: {
      derelict_spans: [{ x: 3450, y: -3800, z: 12, length_m: 1000 }],
      drawbridges: [{ x: 3550, y: -4000, z: 8, length_m: 60 }],
      stunt_jumps: [[3350, -4000, 10]],
    },
  };

  await page.route('**/api/map/config', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        graph_loaded: true,
        graph_loading: false,
        graph_nodes: 61890,
        graph_source: rebuildPhase === 'rebuilt' ? 'local_rpf' : 'gtavimap',
        has_basemap: false,
        has_road_meta: true,
        has_bike_meta: true,
        can_build_local_graph: true,
        map_sync_status: rebuildPhase === 'syncing' ? 'syncing' : 'idle',
        map_sync_error: null,
      }),
    });
  });

  await page.route('**/api/map/roads', async (route) => {
    roadsFetches += 1;
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify(mockRoads),
    });
  });

  await page.route('**/api/map/sync', async (route) => {
    const body = JSON.parse(route.request().postData() ?? '{}');
    syncBodies.push(body);
    rebuildPhase = 'rebuilt';
    await route.fulfill({
      status: 202,
      contentType: 'application/json',
      body: JSON.stringify({ ok: true, status: 'syncing' }),
    });
  });

  const legacyWarnings = [
    {
      kind: 'derelict_bridge_gap',
      start_m: 400,
      end_m: 1400,
      x: 3450,
      y: -3800,
      label: 'Derelict bridge span (1000 m)',
    },
    {
      kind: 'stunt_jump',
      start_m: 1700,
      end_m: 1720,
      x: 3350,
      y: -4000,
      label: 'Stunt jump',
    },
  ];

  const legacyRouteDef = {
    id: 'rt-legacy-gap',
    name: 'Legacy Bridge Run',
    description: '',
    loop_route: false,
    reverse: false,
    anchors: [
      { x: 3200, y: -3800, z: 10 },
      { x: 3800, y: -3800, z: 12 },
    ],
    waypoints: [
      { x: 3200, y: -3800, z: 10, radius_m: 12 },
      { x: 3450, y: -3800, z: 12, radius_m: 12 },
      { x: 3800, y: -3800, z: 12, radius_m: 12 },
    ],
    geometry: [
      { x: 3200, y: -3800, z: 10 },
      { x: 3350, y: -3800, z: 11 },
      { x: 3450, y: -3800, z: 12 },
      { x: 3650, y: -3800, z: 12 },
      { x: 3800, y: -3800, z: 12 },
    ],
    total_distance_m: 2000,
    elev_gain_m: 12,
    profile_samples: [20, 40, 80, 60, 50],
    warnings: legacyWarnings,
    created_at_unix_s: 1700000000,
    updated_at_unix_s: 1700000000,
  };

  await page.route('**/api/routes', async (route) => {
    if (route.request().method() !== 'GET') {
      await route.continue();
      return;
    }
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        routes: [
          {
            id: 'rt-legacy-gap',
            name: 'Legacy Bridge Run',
            description: '',
            loop_route: false,
            reverse: false,
            waypoint_count: 3,
            anchor_count: 2,
            total_distance_m: 2000,
            elev_gain_m: 12,
            profile_samples: [20, 40, 80, 60, 50],
            warning_count: 2,
            has_derelict_warning: true,
            updated_at_unix_s: 1700000000,
          },
        ],
        active_id: null,
        graph_loaded: true,
      }),
    });
  });

  await page.route('**/api/routes/rt-legacy-gap', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify(legacyRouteDef),
    });
  });

  await page.route('**/api/routes/snap', async (route) => {
    const body = JSON.parse(route.request().postData() ?? '{}');
    snapBodies.push(body);
    const avoid = body?.routing?.avoid_stunt_jumps !== false;
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        anchors: body.anchors ?? [],
        waypoints: legacyRouteDef.waypoints,
        geometry: legacyRouteDef.geometry,
        total_distance_m: 2000,
        elev_gain_m: 12,
        profile_samples: legacyRouteDef.profile_samples,
        warnings: avoid ? [] : legacyWarnings,
        snapped_to_graph: true,
        routing: body.routing,
      }),
    });
  });

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/#routes?x=3450&y=-3800&z=12.5');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('routes-maplibre')).toBeVisible();

  // (a) Toolbar shrunk strictly to 4 buttons & old floating legends stack removed.
  await expect(page.getByTestId('routes-map-tools').locator('button')).toHaveCount(4);
  await expect(page.getByTestId('routes-legends-stack')).toHaveCount(0);

  // (b) Bike defaults ON when has_bike_meta is true while Roads remains OFF.
  const readBikeState = () =>
    page.evaluate(() => {
      const rv = /** @type {any} */ (document.querySelector('gtb-routes-view'));
      const map = rv?.mapInstance;
      if (!map) return null;
      const ids = map.getStyle()?.layers?.map((/** @type {any} */ l) => l.id) ?? [];
      return {
        bikeLaneVis: map.getLayoutProperty('bike-lane-casing-left', 'visibility'),
        roadVis: map.getLayoutProperty('road-graph-paved', 'visibility'),
        laneColor: map.getPaintProperty('bike-lane-casing-left', 'line-color'),
        dhColor: map.getPaintProperty('bike-downhill-line', 'line-color'),
        trailDash: map.getPaintProperty('bike-unpaved-trail', 'line-dasharray'),
        arrowImage: map.getLayoutProperty('bike-downhill-arrows', 'icon-image'),
        arrowPlacement: map.getLayoutProperty('bike-downhill-arrows', 'symbol-placement'),
        arrowSpacing: map.getLayoutProperty('bike-downhill-arrows', 'symbol-spacing'),
        arrowAlign: map.getLayoutProperty('bike-downhill-arrows', 'icon-rotation-alignment'),
        arrowUpright: map.getLayoutProperty('bike-downhill-arrows', 'icon-keep-upright'),
        hasArrowImg: map.hasImage('downhill-arrow'),
        hasDerelictImg: map.hasImage('hazard-derelict-span'),
        hasDrawbridgeImg: map.hasImage('hazard-drawbridge'),
        hasJumpImg: map.hasImage('hazard-stunt-jump'),
        dhIdx: ids.indexOf('bike-downhill-line'),
        activeIdx: ids.indexOf('active-route-stroke'),
        routeIdx: ids.indexOf('route-stroke'),
        warnIdx: ids.indexOf('route-warning-hazards-layer'),
      };
    });

  await expect.poll(readBikeState).toMatchObject({
    bikeLaneVis: 'visible',
    roadVis: 'none',
    laneColor: '#22c55e',
    dhColor: '#4ade80',
    trailDash: [2, 2],
    arrowImage: 'downhill-arrow',
    arrowPlacement: 'line',
    arrowSpacing: 56,
    arrowAlign: 'map',
    arrowUpright: false,
    hasArrowImg: true,
    hasDerelictImg: true,
    hasDrawbridgeImg: true,
    hasJumpImg: true,
  });
  const nightState = await readBikeState();
  expect(nightState).not.toBeNull();
  if (nightState) {
    expect(nightState.dhIdx).toBeGreaterThan(-1);
    expect(nightState.dhIdx).toBeLessThan(nightState.activeIdx);
    expect(nightState.dhIdx).toBeLessThan(nightState.routeIdx);
    expect(nightState.warnIdx).toBeGreaterThan(nightState.routeIdx);
  }
  expect(roadsFetches).toBe(1);

  // Layers popover opens, shows Bike legend + graph source + Build Local Graph button, closes on outside click & Escape.
  await page.getByTestId('btn-map-layers').click();
  const pop = page.getByTestId('map-layers-popover');
  await expect(pop).toBeVisible();
  await expect(page.getByTestId('toggle-bike-layer')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('bike-legend')).toBeVisible();
  await expect(page.getByTestId('map-graph-source')).toContainText('GTAVIMap fallback');
  await expect(page.getByTestId('btn-build-local-graph')).toContainText('Build Local Graph');

  // Switch Day theme inside popover -> green palette updates cleanly.
  await page.getByTestId('seg-map-theme').getByRole('button', { name: 'Day' }).click();
  await expect.poll(readBikeState).toMatchObject({
    laneColor: '#15803d',
    dhColor: '#047857',
  });
  await page.getByTestId('seg-map-theme').getByRole('button', { name: 'Night' }).click();

  // Trigger local graph rebuild -> posts { force: true, mode: "local" } and refreshes /api/map/roads bypassing client cache.
  await page.getByTestId('btn-build-local-graph').click();
  await expect.poll(() => syncBodies.length).toBe(1);
  expect(syncBodies[0]).toMatchObject({ force: true, mode: 'local' });
  await expect.poll(() => roadsFetches).toBe(2);
  await expect(page.getByTestId('map-graph-source')).toContainText('Local RPF');
  await expect(page.getByTestId('btn-build-local-graph')).toContainText('Rebuild Local Graph');

  // Toggle Bike OFF -> bike=0 in hash; toggle back ON -> bike=1 in hash, no duplicate fetch.
  await page.getByTestId('toggle-bike-layer').click();
  await expect.poll(() => page.evaluate(() => window.location.hash)).toContain('bike=0');
  await expect.poll(readBikeState).toMatchObject({ bikeLaneVis: 'none' });
  await page.getByTestId('toggle-bike-layer').click();
  await expect.poll(() => page.evaluate(() => window.location.hash)).toContain('bike=1');
  await expect.poll(readBikeState).toMatchObject({ bikeLaneVis: 'visible' });
  expect(roadsFetches).toBe(2);

  // Close on outside click, reopen and close on Escape.
  await page.mouse.click(240, 500);
  await expect(pop).toBeHidden();
  await page.getByTestId('btn-map-layers').click();
  await expect(pop).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(pop).toBeHidden();

  // (c) Clicking a derelict hazard badge displays the lightweight tooltip.
  const hazardScreen = await page.evaluate(async () => {
    const { gameToLngLat } = /** @type {typeof import('../src/map-common.js')} */ (
      await import(new URL('/src/map-common.js', window.location.origin).href)
    );
    const rv = /** @type {any} */ (document.querySelector('gtb-routes-view'));
    const map = rv?.mapInstance;
    if (!map) return null;
    const pt = map.project(gameToLngLat(3450, -3800));
    const rect = map.getCanvas().getBoundingClientRect();
    return { x: rect.left + pt.x, y: rect.top + pt.y };
  });
  expect(hazardScreen).not.toBeNull();
  if (hazardScreen) {
    await page.mouse.click(hazardScreen.x, hazardScreen.y);
    await expect(page.getByTestId('hazard-tooltip')).toContainText('Derelict Span · 1.0 km');
    await page.keyboard.press('Escape');
  }

  // (d) Legacy saved route badge, warning pills, elevation markers, Avoid stunt jumps toggle, & Re-snap around gaps.
  await expect(page.getByTestId('route-derelict-badge-rt-legacy-gap')).toBeVisible();
  await page.getByTestId('btn-route-load-rt-legacy-gap').click();
  await expect(page.getByTestId('derelict-warning-banner')).toBeVisible();
  await expect(page.getByTestId('route-warning-pill')).toHaveCount(2);
  await expect(page.getByTestId('elev-warning-marker')).toHaveCount(2);

  await page.getByTestId('btn-toggle-routing').click();
  const avoidSwitch = page.getByTestId('toggle-avoid-stunt-jumps');
  await expect(avoidSwitch).toBeVisible();
  await expect(avoidSwitch).toHaveAttribute('aria-checked', 'true');
  await avoidSwitch.click();
  await expect(avoidSwitch).toHaveAttribute('aria-checked', 'false');
  await expect
    .poll(() =>
      snapBodies.some((b) => /** @type {any} */ (b)?.routing?.avoid_stunt_jumps === false),
    )
    .toBe(true);

  const snapsBeforeResnap = snapBodies.length;
  await page.getByTestId('btn-resnap-around-gaps').click();
  await expect.poll(() => snapBodies.length).toBeGreaterThan(snapsBeforeResnap);
  expect(/** @type {any} */ (snapBodies[snapBodies.length - 1])?.routing?.avoid_stunt_jumps).toBe(
    true,
  );
  await expect(avoidSwitch).toHaveAttribute('aria-checked', 'true');
  await expect(page.getByTestId('derelict-warning-banner')).toBeHidden();
  await expect(page.getByTestId('route-warning-pill')).toHaveCount(0);

  // (e) Zero horizontal overflow across 1440×900, 1280×800, 390×844, 360×800 with popover open.
  await page.getByTestId('btn-map-layers').click();
  for (const vp of [
    { width: 1440, height: 900 },
    { width: 1280, height: 800 },
    { width: 390, height: 844 },
    { width: 360, height: 800 },
  ]) {
    await page.setViewportSize(vp);
    await expect
      .poll(() =>
        page.evaluate(() => ({
          scrollW: document.documentElement.scrollWidth,
          innerW: window.innerWidth,
        })),
      )
      .toMatchObject({ scrollW: vp.width, innerW: vp.width });
  }

  expect(errors).toEqual([]);
});

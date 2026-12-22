import { expect, test } from '@playwright/test';

const SCREENSHOT_DIR =
  'C:\\Users\\Chen Ye\\.gemini\\antigravity\\brain\\4fc406a3-d068-4005-9bf8-2282ff92af89\\scratch';

test('granular mock controls drive telemetry, grade override, Sterzo, and hotkeys dialog', async ({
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

  await page.goto('/');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(page.getByTestId('source-ftms')).toHaveText('MOCK');
  await expect(page.getByTestId('source-hrm')).toHaveText('MOCK');
  await expect(page.getByTestId('source-sterzo')).toHaveText('MOCK');

  // Sprint preset drives power to 450 W and builds speed.
  await page.getByRole('button', { name: 'Sprint 450W' }).click();
  await expect(page.getByTestId('val-power')).toContainText('450');
  await expect
    .poll(async () => {
      const text = await page.getByTestId('val-speed').innerText();
      return Number.parseFloat(text);
    })
    .toBeGreaterThan(5);

  // Enable grade override and set to +8%.
  await page.locator('#mock-grade-override').check();
  await page.locator('#mock-grade').fill('8');
  await page.locator('#mock-grade').dispatchEvent('input');
  await expect(page.getByTestId('val-grade')).toContainText('+8.0');
  await expect(page.getByTestId('val-trainer-grade')).toContainText('+4.0%');

  // Steering slider + center button.
  await page.locator('#mock-steer').fill('18');
  await page.locator('#mock-steer').dispatchEvent('input');
  await expect(page.getByTestId('val-steer')).toContainText('+18.0');

  // Configurable Sterzo deadband & scaling factor affect live LX output.
  await page.locator('#mock-steer').fill('6');
  await page.locator('#mock-steer').dispatchEvent('input');
  await page.locator('#steer-deadband').fill('8');
  await page.locator('#steer-deadband').dispatchEvent('input');
  await expect(page.getByTestId('val-steer')).toContainText('LX +0.00');
  await page.locator('#steer-deadband').fill('1.5');
  await page.locator('#steer-deadband').dispatchEvent('input');
  await page.locator('#mock-steer').fill('18');
  await page.locator('#mock-steer').dispatchEvent('input');
  await page.locator('#steer-scale').fill('2');
  await page.locator('#steer-scale').dispatchEvent('input');
  await expect(page.getByTestId('val-steer')).toContainText('LX +1.00');
  await page.locator('#steer-scale').fill('1');
  await page.locator('#steer-scale').dispatchEvent('input');

  await page.getByRole('button', { name: 'Center 0°' }).click();
  await expect(page.getByTestId('val-steer')).toContainText('+0.0');

  // Granular mock toggling: disable FTMS only -> power drops to 0, drawer hides, HRM & Sterzo stay mocked.
  await page.getByTestId('toggle-mock-ftms').uncheck();
  await expect(page.getByTestId('drawer-mock-ftms')).toBeHidden();
  await expect(page.getByTestId('val-power')).toContainText('0');
  await expect(page.getByTestId('toggle-mock-hrm')).toBeChecked();
  await expect(page.getByTestId('toggle-mock-sterzo')).toBeChecked();
  await expect(page.getByTestId('source-hrm')).toHaveText('MOCK');
  await expect(page.getByTestId('source-sterzo')).toHaveText('MOCK');

  // Disable HRM only -> HR becomes '--' while Sterzo remains mocked.
  await page.getByTestId('toggle-mock-hrm').uncheck();
  await expect(page.getByTestId('drawer-mock-hrm')).toBeHidden();
  await expect(page.getByTestId('val-hr')).toContainText('--');
  await expect(page.getByTestId('source-sterzo')).toHaveText('MOCK');

  // Disable Sterzo via Live All, then restore via Mock All.
  await page.getByTestId('btn-live-all').click();
  await expect(page.getByTestId('drawer-mock-sterzo')).toBeHidden();
  await expect(page.getByTestId('toggle-mock-sterzo')).not.toBeChecked();

  await page.getByTestId('btn-mock-all').click();
  await expect(page.getByTestId('drawer-mock-ftms')).toBeVisible();
  await expect(page.getByTestId('drawer-mock-hrm')).toBeVisible();
  await expect(page.getByTestId('drawer-mock-sterzo')).toBeVisible();

  // In-game controls panel renders with expected buttons and bike model selector.
  await expect(page.getByTestId('btn-spawn-bike')).toContainText('Spawn Bike (F11)');
  await expect(page.locator('#bike-model')).toHaveValue('0');
  await expect(page.getByTestId('btn-cycle-bike')).toBeVisible();
  await expect(page.getByTestId('btn-toggle-override')).toContainText('Override (F12): ON');
  await expect(page.getByTestId('btn-toggle-autopilot')).toContainText('Autopilot (]): OFF');
  await expect(page.getByTestId('btn-toggle-hud')).toContainText('HUD (\\): ON');

  // Steering method & invert controls update live.
  await expect(page.locator('#steer-mode')).toHaveValue('native');
  await page.locator('#steer-mode').selectOption('both');
  await expect(page.locator('#steer-mode')).toHaveValue('both');
  await page.locator('#invert-steer').check();
  await expect(page.locator('#invert-steer')).toBeChecked();
  await page.locator('#invert-steer').uncheck();
  await page.locator('#steer-mode').selectOption('native');

  // Units toggle switches speed, distance, and weight labels between metric and imperial.
  await expect(page.getByTestId('btn-toggle-units')).toContainText('Units: Metric');
  await page.getByTestId('btn-toggle-units').click();
  await expect(page.getByTestId('btn-toggle-units')).toContainText('Units: Imperial');
  await expect(page.getByTestId('val-speed')).toContainText('mph');
  await expect(page.getByTestId('val-distance')).toContainText('mi');
  await expect(page.locator('label[for="rider-weight"]')).toHaveText('Rider (lb)');
  await expect(page.locator('label[for="bike-weight"]')).toHaveText('Bike (lb)');
  await page.getByTestId('btn-toggle-units').click();
  await expect(page.getByTestId('btn-toggle-units')).toContainText('Units: Metric');
  await expect(page.getByTestId('val-speed')).toContainText('km/h');
  await expect(page.getByTestId('val-distance')).toContainText('km');
  await expect(page.locator('label[for="rider-weight"]')).toHaveText('Rider (kg)');
  await expect(page.locator('label[for="bike-weight"]')).toHaveText('Bike (kg)');

  // Autopilot mode selector switches between native AI and road follower.
  await expect(page.locator('#autopilot-mode')).toHaveValue('native_ai');
  await page.locator('#autopilot-mode').selectOption('road_follower');
  await expect(page.locator('#autopilot-mode')).toHaveValue('road_follower');
  await page.locator('#autopilot-mode').selectOption('native_ai');
  await expect(page.locator('#autopilot-mode')).toHaveValue('native_ai');

  // Reset ride returns speed to 0.0 km/h.
  await page.getByRole('button', { name: 'Coast 0W' }).click();
  await page.getByRole('button', { name: 'Reset Ride' }).click();
  await expect(page.getByTestId('val-speed')).toContainText('0.0');

  // Native <dialog> hotkeys modal opens, shows non-numpad bracket keys, and closes cleanly.
  await page.getByRole('button', { name: 'Hotkeys' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText('Cycle model');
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
            // Respond to handshake start [0x03, 0x10] with challenge 0x1234.
            if (arr[0] === 0x03 && arr[1] === 0x10) {
              queueMicrotask(() => emitters.sterzo_cp_read?.([0x03, 0x10, 0x34, 0x12]));
            }
            // Confirm challenge reply [0x03, 0x11, lo, hi].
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

  await page.goto('/');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await page.getByTestId('btn-mock-all').click();

  // Pair FTMS -> auto-unmocks FTMS, streams power/cadence, writes grade 0x11.
  await page.getByTestId('btn-pair-ftms').click();
  await expect(page.getByTestId('btn-disconnect-ftms')).toBeVisible();
  await expect(page.getByTestId('source-ftms')).toHaveText('WEBBT');
  await expect(page.getByTestId('toggle-mock-ftms')).not.toBeChecked();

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
  await expect(page.getByTestId('val-power')).toContainText('320');
  await expect(page.getByTestId('val-cadence')).toContainText('94');

  // Enable grade override -> +6% raw * 0.5 slope scale = +3.0% trainer grade (300 in 0x11 frame).
  // Bridge computes cw = round(0.5 * CdA(0.40) * rho(1.225) * 100) = 25, crr = 0.004 -> 40.
  await page.locator('#mock-grade-override').check();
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
    .toEqual([0x11, 0, 0, 0x2c, 0x01, 40, 25]);

  // Pair HRM -> drives live heart rate independently.
  await page.getByTestId('btn-pair-hrm').click();
  await expect(page.getByTestId('source-hrm')).toHaveText('WEBBT');
  await page.evaluate(() => {
    // @ts-ignore
    window.__fakeBle.emitters.hrm_data([0x00, 162]);
  });
  await expect(page.getByTestId('val-hr')).toContainText('162');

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
      // sterzoChallengeReply(0x1234) == 0xB2C3 (LE: [0xC3, 0xB2])
      [0x03, 0x11, 0xc3, 0xb2],
      [0x02, 0x02],
    ]);

  await page.evaluate(() => {
    const buf = new ArrayBuffer(4);
    new DataView(buf).setFloat32(0, -12.5, true);
    // @ts-ignore
    window.__fakeBle.emitters.sterzo_angle(Array.from(new Uint8Array(buf)));
  });
  await expect(page.getByTestId('val-steer')).toContainText('-12.5');

  // Disconnect FTMS -> returns to IDLE and stops being WEBBT.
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

  await page.goto('/');
  await expect(page.getByTestId('webbt-notice')).toContainText('HTTPS');
  await expect(page.getByTestId('btn-pair-ftms')).toBeDisabled();
  await expect(page.getByTestId('btn-pair-hrm')).toBeDisabled();
  await expect(page.getByTestId('btn-pair-sterzo')).toBeDisabled();
});

test('responsive viewports have no horizontal overflow and capture screenshots', async ({
  page,
}) => {
  await page.goto('/');
  await expect(page.getByTestId('ws-status')).toHaveText('CONNECTED');
  await page.getByTestId('btn-mock-all').click();
  await page.getByRole('button', { name: 'Sprint 450W' }).click();
  await page.locator('#mock-grade-override').check();
  await page.locator('#mock-grade').fill('7.5');
  await page.locator('#mock-grade').dispatchEvent('input');
  await page.locator('#mock-steer').fill('14');
  await page.locator('#mock-steer').dispatchEvent('input');
  await expect(page.getByTestId('val-power')).toContainText('450');

  const viewports = [
    { name: 'desktop', width: 1280, height: 800 },
    { name: 'tablet', width: 820, height: 900 },
    { name: 'mobile', width: 390, height: 844 },
  ];

  for (const vp of viewports) {
    await page.setViewportSize({ width: vp.width, height: vp.height });
    await page.waitForTimeout(150);
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflow, `${vp.name} horizontal overflow`).toBeLessThanOrEqual(0);
    await page.screenshot({
      path: `${SCREENSHOT_DIR}\\gtbikevi-${vp.name}.png`,
      fullPage: true,
    });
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

  await pageA.goto('/');
  await pageB.goto('/');

  await expect(pageA.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(pageB.getByTestId('ws-status')).toHaveText('CONNECTED');
  await expect(pageA.getByTestId('client-count')).toHaveText('2 CLIENTS');
  await expect(pageB.getByTestId('client-count')).toHaveText('2 CLIENTS');

  // Client A scans Bridge BLE -> both clients see the discovered peripherals.
  await pageA.getByTestId('btn-scan-ble').click();
  await expect(pageA.getByTestId('ble-device-sim-kickr')).toBeVisible();
  await expect(pageB.getByTestId('ble-device-sim-kickr')).toBeVisible();
  await expect(pageA.getByTestId('ble-device-sim-neo')).toBeVisible();
  await expect(pageA.getByTestId('ble-device-sim-polar')).toBeVisible();
  await expect(pageA.getByTestId('ble-device-sim-sterzo')).toBeVisible();

  // Capture desktop & mobile screenshots with scan tray open.
  await pageA.setViewportSize({ width: 1280, height: 800 });
  await pageA.waitForTimeout(150);
  await pageA.screenshot({
    path: `${SCREENSHOT_DIR}\\gtbikevi-ble-scan-desktop.png`,
    fullPage: true,
  });
  await pageA.setViewportSize({ width: 390, height: 844 });
  await pageA.waitForTimeout(150);
  const mobileOverflow = await pageA.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(mobileOverflow, 'mobile scan tray horizontal overflow').toBeLessThanOrEqual(0);
  await pageA.screenshot({
    path: `${SCREENSHOT_DIR}\\gtbikevi-ble-scan-mobile.png`,
    fullPage: true,
  });
  await pageA.setViewportSize({ width: 1280, height: 800 });

  // Client A connects Wahoo KICKR CORE (FTMS) and Polar H10 (HRM) via native bridge BLE.
  await pageA.getByTestId('btn-connect-native-ftms-sim-kickr').click();
  await pageA.getByTestId('btn-connect-native-hrm-sim-polar').click();

  for (const p of [pageA, pageB]) {
    await expect(p.getByTestId('source-ftms')).toHaveText('NATIVE');
    await expect(p.getByTestId('meta-ftms')).toContainText('Wahoo KICKR CORE');
    await expect(p.getByTestId('val-power')).toContainText('275');
    await expect(p.getByTestId('val-cadence')).toContainText('90');
    await expect(p.getByTestId('btn-disconnect-native-ftms')).toBeVisible();

    await expect(p.getByTestId('source-hrm')).toHaveText('NATIVE');
    await expect(p.getByTestId('meta-hrm')).toContainText('Polar H10');
    await expect(p.getByTestId('val-hr')).toContainText('154');
  }

  // Client B clears the scan tray -> clears on Client A too.
  await pageB.getByTestId('btn-clear-scan').click();
  await expect(pageA.getByTestId('ble-scan-tray')).toBeHidden();

  // Client B disconnects native FTMS -> both clients return to IDLE with Auto-Scan and 0 W.
  await pageB.getByTestId('btn-disconnect-native-ftms').click();
  for (const p of [pageA, pageB]) {
    await expect(p.getByTestId('source-ftms')).toHaveText('IDLE');
    await expect(p.getByTestId('btn-native-auto-ftms')).toBeVisible();
    await expect(p.getByTestId('val-power')).toContainText('0');
  }

  // Client B enables Mock Sterzo and sets +18° -> Client A mirrors immediately.
  await pageB.getByTestId('toggle-mock-sterzo').check();
  await pageB.locator('#mock-steer').fill('18');
  await pageB.locator('#mock-steer').dispatchEvent('input');
  await expect(pageA.getByTestId('drawer-mock-sterzo')).toBeVisible();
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

  await pageA.goto('/');
  await pageB.goto('/');
  await expect(pageA.getByTestId('client-count')).toHaveText('2 CLIENTS');
  await expect(pageB.getByTestId('client-count')).toHaveText('2 CLIENTS');

  // Client A pairs FTMS via WebBT.
  await pageA.getByTestId('btn-pair-ftms').click();
  await expect(pageA.getByTestId('source-ftms')).toHaveText('WEBBT');
  await expect(pageA.getByTestId('meta-ftms')).toContainText('this browser');
  await expect(pageA.getByTestId('btn-disconnect-ftms')).toBeVisible();

  // Client B sees ownership belongs to another client and shows Release button.
  await expect(pageB.getByTestId('source-ftms')).toHaveText('WEBBT');
  await expect(pageB.getByTestId('meta-ftms')).toContainText('another client');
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

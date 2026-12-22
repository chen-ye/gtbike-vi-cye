import { defineConfig } from '@playwright/test';

const bridgeBin = process.env.GTB_BRIDGE_BIN ?? '..\\target\\release\\gtbikevi-bridge.exe';

export default defineConfig({
  testDir: './tests',
  testMatch: '**/*.spec.js',
  timeout: 30_000,
  fullyParallel: false,
  use: {
    baseURL: 'http://127.0.0.1:47622',
    browserName: 'chromium',
    headless: true,
  },
  webServer: {
    command: `${bridgeBin} --mock --sim-native-ble --no-pipe-steer --web-addr 127.0.0.1:47622 --web-dir . --bind 127.0.0.1:47621 --plugin-addr 127.0.0.1:47620 --out-dir test-results/gpx`,
    url: 'http://127.0.0.1:47622/api/state',
    reuseExistingServer: false,
    timeout: 15_000,
  },
});

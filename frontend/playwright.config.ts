import { defineConfig, devices } from '@playwright/test'

export default defineConfig({
  testDir: 'e2e',
  fullyParallel: true,
  use: { trace: 'retain-on-failure' },
  projects: [
    { name: 'laptop-chrome', use: devices['Desktop Chrome'] },
    { name: 'android-chrome', use: devices['Pixel 7'] },
  ],
})

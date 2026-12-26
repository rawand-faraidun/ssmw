import { defineConfig, devices } from '@playwright/test'

export default defineConfig({
	testDir: 'specs',
	timeout: 60_000,
	fullyParallel: false,
	// One SSMW for all of them: an import in one test would copy another's servers.
	workers: 1,
	retries: process.env.CI ? 1 : 0,
	reporter: [['list'], ['html', { open: 'never' }]],
	use: {
		baseURL: process.env.BASE_URL ?? 'http://localhost:8080',
		// A thing that isn't there fails the test soon, and says which.
		actionTimeout: 20_000,
		trace: 'retain-on-failure',
		screenshot: 'only-on-failure'
	},
	// WebKit is what the desktop app shows the screens in on macOS and Linux. Settings are kept with the user on the
	// server, so give each browser an SSMW of its own (`--project`).
	projects: [
		{ name: 'chromium', use: { ...devices['Desktop Chrome'] } },
		{ name: 'webkit', use: { ...devices['Desktop Safari'] } }
	]
})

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
		trace: 'retain-on-failure',
		screenshot: 'only-on-failure'
	},
	projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'] } }]
})

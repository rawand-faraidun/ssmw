import { defineConfig, devices } from '@playwright/test'

// The README's pictures (docs/development.md says how to make them again).
export default defineConfig({
	testDir: 'pictures',
	timeout: 300_000,
	workers: 1,
	reporter: 'list',
	use: { baseURL: process.env.BASE_URL ?? 'http://localhost:8080', actionTimeout: 20_000 },
	projects: [
		{
			name: 'chromium',
			use: { ...devices['Desktop Chrome'], viewport: { width: 1280, height: 780 }, deviceScaleFactor: 1.5 }
		}
	]
})

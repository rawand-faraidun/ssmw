import { createServer, request, type Server } from 'node:http'
import { connect } from 'node:net'
import { expect, type Page, test } from '@playwright/test'

// Each needs an SSMW that was started in another way: `tests/e2e/modes.sh` starts them and says where they are.
const setup = process.env.SSMW_E2E_SETUP_URL ?? ''
const proxied = process.env.SSMW_E2E_PROXIED ?? ''
const readOnly = process.env.SSMW_E2E_READ_ONLY_URL ?? ''

const ready = (page: Page) => expect(page.locator('.statusbar')).toContainText('Ready', { timeout: 15_000 })

test('the link in the log makes the first administrator, and wrong passwords lock', async ({ page }) => {
	test.skip(!setup, 'run tests/e2e/modes.sh')
	await page.goto(setup)
	await expect(page.getByRole('heading', { name: 'Welcome to SSMW' })).toBeVisible()
	await page.getByLabel('Administrator user name').fill('ana')
	await page.getByLabel('Password (at least 10 characters)').fill('ana-first-pass')
	await page.getByLabel('Repeat password').fill('something else')
	await page.getByRole('button', { name: 'Create administrator' }).click()
	await expect(page.getByRole('alert')).toContainText("don't match")
	await page.getByLabel('Repeat password').fill('ana-first-pass')
	await page.getByRole('button', { name: 'Create administrator' }).click()
	await ready(page)
	expect(new URL(page.url()).search).toBe('')

	// No server yet: the page has the whole width, and no search for nothing.
	const home = await page.locator('.home').boundingBox()
	const blank = await page.locator('.home .blank').boundingBox()
	expect(blank && home && Math.abs(blank.x + blank.width / 2 - (home.x + home.width / 2))).toBeLessThan(2)
	await expect(page.getByRole('searchbox', { name: 'Search servers' })).toBeHidden()

	// The link works once.
	await page.getByRole('menuitem', { name: 'File', exact: true }).click()
	await page.getByRole('menuitem', { name: 'Sign out' }).click()
	await expect(page.getByRole('heading', { name: 'Sign in to SSMW' })).toBeVisible()
	await page.goto(setup)
	await expect(page.getByRole('heading', { name: 'Sign in to SSMW' })).toBeVisible()

	await page.getByLabel('User name').fill('ana')
	for (let i = 0; i < 6; i++) {
		await page.getByLabel('Password').fill('wrong password')
		await page.getByRole('button', { name: 'Sign in' }).click()
		await expect(page.getByLabel('Password')).toHaveValue('')
	}
	await expect(page.getByRole('alert')).toContainText('try again in')
	// The right one doesn't help before the time is over.
	await page.getByLabel('Password').fill('ana-first-pass')
	await page.getByRole('button', { name: 'Sign in' }).click()
	await expect(page.getByLabel('Password')).toHaveValue('')
	await expect(page.getByRole('alert')).toContainText('try again in')
})

test.describe('behind a sign-in proxy', () => {
	// The proxy: names whoever `user` is, on every request and on the socket.
	let user = 'ana@example.com'
	let proxy: Server
	test.beforeAll(async () => {
		if (!proxied) return
		const [host, port] = proxied.split(':')
		proxy = createServer((req, res) => {
			const headers = { ...req.headers, 'remote-user': user }
			const onward = request({ host, port, path: req.url, method: req.method, headers }, answer => {
				res.writeHead(answer.statusCode ?? 502, answer.headers)
				answer.pipe(res)
			})
			onward.on('error', () => res.destroy())
			req.pipe(onward)
		})
		proxy.on('upgrade', (req, socket, head) => {
			const onward = connect(Number(port), host, () => {
				const headers = Object.entries({ ...req.headers, 'remote-user': user })
				onward.write(`GET ${req.url} HTTP/1.1\r\n${headers.map(([k, v]) => `${k}: ${v}\r\n`).join('')}\r\n`)
				onward.write(head)
				socket.pipe(onward).pipe(socket)
			})
			onward.on('error', () => socket.destroy())
			socket.on('error', () => onward.destroy())
		})
		await new Promise<void>(done => proxy.listen(8090, '127.0.0.1', done))
	})
	test.afterAll(() => {
		proxy?.closeAllConnections()
		proxy?.close()
	})

	test('it names the user; nobody signs in or has a password', async ({ page }) => {
		test.skip(!proxied, 'run tests/e2e/modes.sh')
		user = 'ana@example.com'
		await page.goto('http://localhost:8090/')
		await ready(page)
		await page.getByRole('menuitem', { name: 'File', exact: true }).click()
		await expect(page.getByRole('menuitem', { name: 'Sign out' })).toHaveCount(0)
		await page.getByRole('menuitem', { name: 'Settings' }).click()
		const pages = page.getByRole('navigation', { name: 'Settings pages' })
		await pages.getByRole('button', { name: 'Account' }).click()
		await expect(page.locator('.settings-page')).toContainText('change your password there')
		await pages.getByRole('button', { name: 'Users' }).click()
		await expect(page.getByRole('row', { name: /ana@example\.com/ })).toContainText('Administrator')

		// Someone SSMW doesn't know stays outside until an administrator adds them.
		user = 'ben@example.com'
		await page.goto('http://localhost:8090/')
		await expect(page.getByRole('alert')).toContainText("can't sign you in")
		user = 'ana@example.com'
		await page.goto('http://localhost:8090/')
		await ready(page)
		await page.getByRole('menuitem', { name: 'File', exact: true }).click()
		await page.getByRole('menuitem', { name: 'Settings' }).click()
		await pages.getByRole('button', { name: 'Users' }).click()
		await page.getByRole('button', { name: 'New user' }).click()
		await expect(page.locator('form.account-form').getByLabel('Password')).toHaveCount(0)
		await page.locator('form.account-form').getByLabel('User name').fill('ben@example.com')
		await page.getByRole('button', { name: 'Create user' }).click()
		await expect(page.getByRole('row', { name: /ben@example\.com/ })).toContainText('Operator')
		user = 'ben@example.com'
		await page.goto('http://localhost:8090/')
		await ready(page)
	})

	test('one name is believed, two are not', async ({ request }) => {
		test.skip(!proxied, 'run tests/e2e/modes.sh')
		// The tests' own address is trusted, as the proxy's.
		const status = async (name: string) =>
			(await request.get(`http://${proxied}/api/auth/status`, { headers: { 'remote-user': name } })).text()
		expect(await status('ana@example.com')).toContain('ana@example.com')
		expect(await status('ana@example.com, ben@example.com')).not.toContain('ana@example.com')
	})
})

test('read-only: everyone is a reader', async ({ page }) => {
	test.skip(!readOnly, 'run tests/e2e/modes.sh')
	await page.goto(readOnly)
	await ready(page)
	await expect(page.locator('.status-read-only')).toHaveText('Read-only')
})

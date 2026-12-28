import { createHash } from 'node:crypto'
import { createServer, request, type Server } from 'node:http'
import { connect } from 'node:net'
import { expect, type Page, test } from '@playwright/test'

// Each needs an SSMW that was started in another way: `tests/e2e/modes.sh` starts them and says where they are.
const setup = process.env.SSMW_E2E_SETUP_URL ?? ''
const proxied = process.env.SSMW_E2E_PROXIED ?? ''
const oidc = process.env.SSMW_E2E_OIDC_URL ?? ''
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

test.describe('with a sign-in service', () => {
	// The service, at http://id.test:9098: its page lets one choose who to be.
	const people: Record<string, string[]> = { ana: ['staff', 'ops'], ben: ['staff'], eve: [] }
	const codes = new Map<string, { nonce: string; challenge: string; back: string }>()
	const issuer = 'http://id.test:9098'
	const service = createServer((req, res) => {
		const url = new URL(req.url ?? '/', issuer)
		const json = (status: number, body: object) =>
			res.writeHead(status, { 'Content-Type': 'application/json' }).end(JSON.stringify(body))
		if (url.pathname === '/.well-known/openid-configuration') {
			json(200, {
				issuer,
				authorization_endpoint: `${issuer}/authorize`,
				token_endpoint: `${issuer}/token`,
				token_endpoint_auth_methods_supported: ['client_secret_post']
			})
		} else if (url.pathname === '/authorize') {
			const asked = url.searchParams
			const back = asked.get('redirect_uri') ?? ''
			const links = Object.keys(people).map(name => {
				const code = `${name}.${asked.get('state')}`
				codes.set(code, { nonce: asked.get('nonce') ?? '', challenge: asked.get('code_challenge') ?? '', back })
				return `<a href="${back}?code=${code}&state=${asked.get('state')}">${name}</a>`
			})
			links.push(`<a href="${back}?error=access_denied&state=${asked.get('state')}">no</a>`)
			res.writeHead(200, { 'Content-Type': 'text/html' }).end(`<h1>Who are you?</h1>${links.join(' ')}`)
		} else {
			let body = ''
			req.on('data', part => {
				body += part
			})
			req.on('end', () => {
				const form = new URLSearchParams(body)
				const code = form.get('code') ?? ''
				const begun = codes.get(code)
				codes.delete(code)
				const proof = createHash('sha256')
					.update(form.get('code_verifier') ?? '')
					.digest('base64url')
				if (
					!begun ||
					begun.challenge !== proof ||
					begun.back !== form.get('redirect_uri') ||
					form.get('client_secret') !== 'of-the-tests'
				) {
					json(400, { error: 'invalid_grant' })
					return
				}
				const name = code.split('.')[0]
				const now = Math.floor(Date.now() / 1000)
				const claims = {
					iss: issuer,
					aud: 'ssmw',
					sub: `id-${name}`,
					nonce: begun.nonce,
					iat: now,
					exp: now + 300,
					preferred_username: `${name}@example.com`,
					name: name.toUpperCase(),
					groups: people[name]
				}
				const part = (value: object) => Buffer.from(JSON.stringify(value)).toString('base64url')
				json(200, { id_token: `${part({ alg: 'none' })}.${part(claims)}.`, token_type: 'Bearer' })
			})
		}
	})
	test.beforeAll(async ({ request }) => {
		if (!oidc) return
		await new Promise<void>(done => service.listen(9098, done))
		// SSMW was there first, and asks again a few seconds after it found nobody.
		await expect(async () => {
			const start = await request.get(`${oidc}/api/auth/oidc/start`, { maxRedirects: 0 })
			expect(start.headers().location).toContain(issuer)
		}).toPass({ timeout: 45_000 })
	})
	test.afterAll(() => {
		service.closeAllConnections()
		service.close()
	})

	const go = async (page: Page, who: string) => {
		await page.goto(oidc)
		await page.getByRole('button', { name: 'Sign in with Example' }).click()
		await page.getByRole('link', { name: who, exact: true }).click()
	}

	test('people sign in there, and their groups say what they may do', async ({ page }) => {
		test.skip(!oidc, 'run tests/e2e/modes.sh')
		await go(page, 'ana')
		await ready(page)
		expect(new URL(page.url()).search).toBe('')
		await page.getByRole('menuitem', { name: 'File', exact: true }).click()
		await page.getByRole('menuitem', { name: 'Settings' }).click()
		const pages = page.getByRole('navigation', { name: 'Settings pages' })
		await pages.getByRole('button', { name: 'Account' }).click()
		const account = page.locator('.settings-page')
		await expect(account).toContainText('ana@example.com')
		await expect(account).toContainText('Operator')
		await expect(account).toContainText('change your password there')
		await expect(account.getByLabel('Current password')).toHaveCount(0)
		await expect(account.getByRole('heading', { name: 'API tokens' })).toBeVisible()

		// Signed out, the sign-in page stays: nobody is sent back in at once.
		await page.getByRole('menuitem', { name: 'File', exact: true }).click()
		await page.getByRole('menuitem', { name: 'Sign out' }).click()
		await expect(page.getByRole('button', { name: 'Sign in with Example' })).toBeVisible()
		await expect(page.getByLabel('User name')).toHaveCount(0)
	})

	test('somebody who may not come in reads why', async ({ page }) => {
		test.skip(!oidc, 'run tests/e2e/modes.sh')
		await go(page, 'eve')
		await expect(page.getByRole('alert')).toContainText('may not use this SSMW')
		await go(page, 'no')
		await expect(page.getByRole('alert')).toContainText('You were not signed in')
		// Whoever takes over the address of somebody else's sign-in gets nowhere.
		await page.goto(`${oidc}/api/auth/oidc/callback?code=ben.x&state=x`)
		await expect(page.getByRole('alert')).toContainText('began in another window')
	})

	test('an administrator comes in with a password', async ({ page }) => {
		test.skip(!oidc, 'run tests/e2e/modes.sh')
		await go(page, 'ben')
		await ready(page)
		await page.context().clearCookies()
		await page.goto(oidc)
		await page.getByRole('button', { name: 'Administrators: sign in with a password' }).click()
		await page.getByLabel('User name').fill('root')
		await page.getByLabel('Password').fill('ssmw-dev-password')
		await page.getByRole('button', { name: 'Sign in', exact: true }).click()
		await ready(page)
		await page.getByRole('menuitem', { name: 'File', exact: true }).click()
		await page.getByRole('menuitem', { name: 'Settings' }).click()
		await page.getByRole('navigation', { name: 'Settings pages' }).getByRole('button', { name: 'Users' }).click()
		const ben = page.getByRole('row', { name: /ben@example\.com/ })
		await expect(ben).toContainText('Reader')
		await expect(ben.getByRole('button', { name: /^Reset password/ })).toHaveCount(0)
	})
})

test('read-only: everyone is a reader', async ({ page }) => {
	test.skip(!readOnly, 'run tests/e2e/modes.sh')
	await page.goto(readOnly)
	await ready(page)
	await expect(page.locator('.status-read-only')).toHaveText('Read-only')
})

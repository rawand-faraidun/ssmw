import { createServer, type Server } from 'node:http'
import { expect, test } from '@playwright/test'
import { newServer, signIn } from './helpers'

/** Where the tested SSMW looks for Microsoft Entra (SSMW_ENTRA_AUTHORITY): these tests answer there. */
const port = Number(process.env.SSMW_E2E_ENTRA_PORT ?? 0)

/** A token service: says which forms it got, and lets people in once `signedIn` is set. */
class Entra {
	readonly asked: URLSearchParams[] = []
	signedIn = false
	private server?: Server

	async start() {
		this.server = createServer((request, response) => {
			let body = ''
			request.on('data', part => {
				body += part
			})
			request.on('end', () => {
				const form = new URLSearchParams(body)
				form.set('path', request.url ?? '')
				this.asked.push(form)
				const [status, answer] = this.answer(form)
				response.writeHead(status, { 'Content-Type': 'application/json' }).end(JSON.stringify(answer))
			})
		})
		await new Promise<void>(done => this.server?.listen(port, done))
	}

	stop() {
		this.server?.close()
	}

	private answer(form: URLSearchParams): [number, object] {
		if (form.get('path')?.endsWith('/devicecode')) {
			return [
				200,
				{
					device_code: 'device',
					user_code: 'ABCD-EFGH',
					verification_uri: 'https://example.com/devicelogin',
					expires_in: 900,
					interval: 1
				}
			]
		}
		if (form.get('grant_type') === 'client_credentials') {
			return [401, { error: 'invalid_client', error_description: 'AADSTS7000215: Invalid client secret provided.' }]
		}
		return this.signedIn
			? [200, { access_token: 'not one SQL Server takes', refresh_token: 'again', expires_in: 3600 }]
			: [400, { error: 'authorization_pending' }]
	}
}

test.describe('Microsoft Entra', () => {
	test.skip(!port, 'the tested SSMW knows no token service of ours')
	const entra = new Entra()
	test.beforeAll(() => entra.start())
	test.afterAll(() => entra.stop())

	test('a person signs in with a code, a program with its secret', async ({ page }) => {
		await signIn(page)
		const form = await newServer(page, `Entra ${Date.now()}`)
		await form.getByLabel('Sign in with').selectOption('entra-user')
		await expect(form.getByLabel('Password', { exact: true })).toBeHidden()
		await form.getByLabel('Account').fill('alice@contoso.com')
		await form.getByLabel('Directory (tenant)').fill('contoso.com')
		await form.getByRole('button', { name: 'Test connection' }).click()
		const dialog = page.getByRole('dialog', { name: 'Sign in to Microsoft Entra' })
		await expect(dialog.getByLabel('Code')).toHaveText('ABCD-EFGH', { timeout: 15_000 })
		await expect(dialog).toContainText('alice@contoso.com')
		await expect(dialog.getByRole('link')).toHaveAttribute('href', 'https://example.com/devicelogin')
		expect(entra.asked[0].get('path')).toBe('/contoso.com/oauth2/v2.0/devicecode')

		expect(entra.asked.map(a => a.toString()).join(), 'the password typed before').not.toContain('refresh_token=')

		// The page of Entra lets them in: the test goes on by itself, as far as this SQL Server.
		entra.signedIn = true
		await expect(dialog).toBeHidden({ timeout: 15_000 })
		await expect(page.locator('.steps')).toContainText('Could not sign in', { timeout: 30_000 })

		await form.getByLabel('Sign in with').selectOption('entra-app')
		await form.getByLabel('Client ID').fill('11111111-2222-3333-4444-555555555555')
		await form.getByLabel('Client secret').fill('wrong')
		await form.getByRole('button', { name: 'Test connection' }).click()
		await expect(page.locator('.steps')).toContainText('Invalid client secret provided', { timeout: 15_000 })
		const last = entra.asked[entra.asked.length - 1]
		expect(last.get('client_secret')).toBe('wrong')
	})
})

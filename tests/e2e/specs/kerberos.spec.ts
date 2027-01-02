import { expect, test } from '@playwright/test'
import {
	deleteServer,
	domainServer,
	expectServer,
	goToServers,
	inApp,
	newServer,
	queryWindow,
	signIn,
	write
} from './helpers'

// The web product with a Windows account of its own: `IMAGE=ssmw:kerberos tests/kerberos/run.sh`.
test('SSMW signs in with its own Windows account', async ({ page }) => {
	test.skip(!domainServer || inApp, 'needs a domain: run tests/kerberos/run.sh')
	const name = `E2E domain ${Date.now()}`
	await signIn(page)
	const form = await newServer(page, name)
	const method = form.getByLabel('Sign in with')
	await expect(method.locator('option', { hasText: "SSMW's own Windows account" })).toHaveCount(1)
	await method.selectOption('own-user')
	await expect(form.getByLabel('Password', { exact: true })).toBeDisabled()
	await form.getByLabel('Server address').fill(domainServer)
	await form.getByRole('button', { name: 'Add and connect' }).click()
	await expectServer(page, name)
	const window = queryWindow(page)
	await expect(window.getByRole('status')).toContainText('Ready', { timeout: 20_000 })
	await write(
		page,
		window,
		'SELECT SUSER_SNAME() AS who, auth_scheme FROM sys.dm_exec_connections WHERE session_id = @@SPID'
	)
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.locator('.vgrid')).toContainText('SSMW\\ana', { timeout: 20_000 })
	await expect(window.locator('.vgrid')).toContainText('KERBEROS')
	await goToServers(page)
	await deleteServer(page, name)
})

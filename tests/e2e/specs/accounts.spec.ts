import { expect, type Page, test } from '@playwright/test'
import { connectServer, expectServer, goToServers, menu, serverCard, signIn, signInAs } from './helpers'

async function settings(page: Page, name: string) {
	await menu(page, 'File', 'Settings')
	await page.getByRole('navigation', { name: 'Settings pages' }).getByRole('button', { name, exact: true }).click()
}

test('an administrator makes, changes and deletes a user, who changes their own password', async ({
	page,
	browser,
	baseURL
}) => {
	const name = `e2e-user-${Date.now()}`
	await signIn(page)
	await settings(page, 'Users')
	const users = page.getByRole('table', { name: 'Users' })
	await expect(users.getByRole('row', { name: /admin.*\(you\)/ })).toContainText('Administrator')

	await page.getByRole('button', { name: 'New user' }).click()
	const form = page.locator('form.account-form')
	await form.getByLabel('User name').fill(name)
	await form.getByLabel('Display name').fill('Erin')
	await form.getByLabel('Role').selectOption('reader')
	await form.getByLabel('Password', { exact: true }).fill('short')
	await form.getByRole('button', { name: 'Create user' }).click()
	await expect(form.getByRole('alert')).toContainText('at least 10 characters')
	await form.getByLabel('Password', { exact: true }).fill('erin-first-pass')
	await form.getByLabel('Type it again').fill('erin-first-pass')
	await form.getByRole('button', { name: 'Create user' }).click()
	const row = users.getByRole('row', { name: new RegExp(name) })
	await expect(row).toContainText('Reader')

	// Erin, in a browser of their own: no accounts of others, no audit trail.
	const theirs = await browser.newContext({ baseURL })
	const erin = await theirs.newPage()
	await signInAs(erin, name, 'erin-first-pass')
	await settings(erin, 'Account')
	await expect(erin.getByRole('button', { name: 'Users', exact: true })).toHaveCount(0)
	await expect(erin.getByRole('button', { name: 'Audit', exact: true })).toHaveCount(0)
	await erin.getByLabel('Current password').fill('not this one')
	await erin.getByLabel('New password').fill('erin-second-pass')
	await erin.getByLabel('Type it again').fill('erin-second-pass')
	await erin.getByRole('button', { name: 'Change password' }).click()
	await expect(erin.locator('form.account-form').first().getByRole('alert')).not.toBeEmpty()
	await erin.getByLabel('Current password').fill('erin-first-pass')
	await erin.getByRole('button', { name: 'Change password' }).click()
	await expect(erin.getByText('Password changed.')).toBeVisible()

	// A new role signs them out, and the new password lets them in again.
	await row.getByRole('button', { name: `Change ${name}` }).click()
	await form.getByLabel('Role').selectOption('operator')
	await form.getByRole('button', { name: 'Save' }).click()
	await expect(row).toContainText('Operator')
	await erin.reload()
	await expect(erin.getByRole('heading', { name: 'Sign in to SSMW' })).toBeVisible()
	await signInAs(erin, name, 'erin-second-pass')

	// A disabled account can't sign in.
	await row.getByRole('button', { name: `Change ${name}` }).click()
	await form.getByLabel(/^Disabled/).check()
	await form.getByRole('button', { name: 'Save' }).click()
	await expect(row).toContainText('Disabled')
	await erin.reload()
	await erin.getByLabel('User name').fill(name)
	await erin.getByLabel('Password').fill('erin-second-pass')
	await erin.getByRole('button', { name: 'Sign in' }).click()
	await expect(erin.getByRole('alert')).toBeVisible()
	await theirs.close()

	await row.getByRole('button', { name: `Delete ${name}` }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Delete user' }).click()
	await expect(row).toHaveCount(0)

	// All of it is in the audit trail.
	await page.getByRole('button', { name: 'Audit', exact: true }).click()
	await page.getByLabel('Find in the audit trail').fill(name)
	await page.getByRole('button', { name: 'Find', exact: true }).click()
	const trail = page.getByRole('table', { name: 'Audit' })
	await expect(trail.getByRole('row').nth(1)).toContainText(name)
	expect(await trail.getByRole('row').count()).toBeGreaterThan(4)
})

test('a server shared with others, and a program with a token', async ({ page, browser, baseURL }) => {
	test.setTimeout(120_000)
	const now = Date.now()
	const [user, server] = [`e2e-shared-${now}`, `Shared ${now}`]
	await signIn(page)
	await settings(page, 'Users')
	await page.getByRole('button', { name: 'New user' }).click()
	const form = page.locator('form.account-form')
	await form.getByLabel('User name').fill(user)
	await form.getByLabel('Password', { exact: true }).fill('omar-first-pass')
	await form.getByLabel('Type it again').fill('omar-first-pass')
	await form.getByRole('button', { name: 'Create user' }).click()
	await expect(page.getByRole('row', { name: new RegExp(user) })).toContainText('Operator')
	await goToServers(page)
	await connectServer(page, server)
	await goToServers(page)
	const card = serverCard(page, server)
	await card.click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Share with' }).hover()
	await page.getByRole('menuitemcheckbox', { name: 'Operators and administrators' }).click()
	const question = page.getByRole('alertdialog')
	await expect(question).toContainText("can't see the passwords")
	await question.getByRole('button', { name: 'Share server' }).click()
	await expect(card.getByText('Others can use it')).toHaveCount(1)

	// Omar uses it, and can do nothing else with it.
	const theirs = await browser.newContext({ baseURL })
	const omar = await theirs.newPage()
	await signInAs(omar, user, 'omar-first-pass')
	await expect(omar.getByRole('heading', { name: 'Shared with you' })).toBeVisible()
	const shared = serverCard(omar, server)
	await shared.click({ button: 'right' })
	await expect(omar.getByRole('menuitem', { name: 'Connect', exact: true })).toBeVisible()
	await expect(omar.getByRole('menuitem', { name: /^(Edit…|Delete…|Share with|Move to)/ })).toHaveCount(0)
	await omar.keyboard.press('Escape')
	await expect(omar.getByText('Shared by admin')).toBeVisible()
	await expect(omar.getByRole('button', { name: 'Edit server' })).toBeHidden()
	await shared.getByRole('button', { name: /^Connect to/ }).click()
	await expectServer(omar, server)

	// A program with Omar's token: only what they may, and only reading.
	await settings(omar, 'Account')
	await omar.getByLabel('Token name').fill('nightly report')
	await omar.getByRole('button', { name: 'Create token' }).click()
	const token = await omar.locator('.token-text').textContent()
	await expect(omar.getByRole('row', { name: /nightly report/ })).toContainText('Never')
	const program = await browser.newContext({ baseURL, extraHTTPHeaders: { Authorization: `Bearer ${token}` } })
	const list = await (await program.request.get('/api/v1/servers')).json()
	expect(list).toMatchObject([{ name: server, shared_by: 'admin' }])
	const ask = (sql: string) =>
		program.request.post(`/api/v1/servers/${list[0].id}/query`, { data: { sql }, headers: { Accept: 'text/csv' } })
	expect(await (await ask('SELECT 1 AS a, 2 AS b;')).text()).toBe('a,b\r\n1,2\r\n')
	expect((await ask('CREATE TABLE dbo.e2e_never (a int);')).status()).toBe(400)

	// No longer shared: gone for Omar, at once for the program.
	await card.click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Share with' }).hover()
	await page.getByRole('menuitemcheckbox', { name: 'Nobody else' }).click()
	await expect(card.getByText('Others can use it')).toHaveCount(0)
	expect((await ask('SELECT 1;')).status()).toBe(404)
	await omar.getByRole('button', { name: 'Delete nightly report' }).click()
	await omar.getByRole('alertdialog').getByRole('button', { name: 'Delete token' }).click()
	await expect(omar.getByRole('row', { name: /nightly report/ })).toHaveCount(0)
	expect((await ask('SELECT 1;')).status()).toBe(401)
	await theirs.close()
	await program.close()
	await settings(page, 'Users')
	await page.getByRole('button', { name: `Delete ${user}` }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Delete user' }).click()
	await expect(page.getByRole('row', { name: new RegExp(user) })).toHaveCount(0)
})

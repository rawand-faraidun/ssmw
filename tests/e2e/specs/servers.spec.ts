import { expect, test } from '@playwright/test'
import {
	contextMenu,
	deleteServer,
	domainServer,
	expectServer,
	goToServers,
	inApp,
	newQuery,
	newServer,
	queryWindow,
	serverCard,
	serverTest,
	signIn,
	write
} from './helpers'

test('a server is tried, saved, opened once, and deleted', async ({ page }) => {
	const name = `E2E ${Date.now()}`
	await signIn(page)
	const form = await newServer(page, name)
	await form.getByRole('button', { name: 'Test connection' }).click()
	await expect(page.getByRole('heading', { name: 'Connection works' })).toBeVisible({ timeout: 20_000 })
	await form.getByRole('button', { name: 'Add server' }).click()
	await expect(form).toBeHidden()

	const card = serverCard(page, name)
	await expect(card).toBeVisible()
	// The saved server answers; Duplicate opens a filled-in New server.
	await expect(card).toContainText('Online', { timeout: 20_000 })
	await contextMenu(page, card.getByRole('button', { name, exact: true }), 'Duplicate…')
	await expect(form.getByLabel('Name in your list')).toHaveValue(`${name} (copy)`)
	await form.getByRole('button', { name: 'Cancel' }).click()
	await page
		.getByRole('button', { name: `Connect to ${name}` })
		.first()
		.click()

	// Like MySQL Workbench: the server opens as its own workspace, with a query window; opening its card again goes
	// back to it instead of connecting a second time.
	await expectServer(page, name)
	await expect(page.getByRole('tab', { name: /^SQLQuery\d+/ })).toHaveAttribute('aria-selected', 'true')
	await goToServers(page)
	await page.getByRole('button', { name: `Go to ${name}` }).click()
	await expectServer(page, name)
	await expect(page.getByRole('tablist', { name: 'Servers' })).toHaveCount(0)
	await page.getByRole('button', { name: /^Close SQLQuery\d+/ }).click()
	await expect(page.getByText('No windows open on this server.')).toBeVisible()
	await goToServers(page)
	await deleteServer(page, name)
	await expect(card).toBeHidden()
})

test('the Windows account is offered where SSMW runs on its own computer', async ({ page }) => {
	const name = `E2E account ${Date.now()}`
	await signIn(page)
	const form = await newServer(page, name)
	const method = form.getByLabel('Sign in with')
	await expect(method.locator('option', { hasText: 'Windows account' })).toHaveCount(inApp ? 1 : 0)
	if (!inApp) {
		// Someone's list can still have one: it says why it can't be used.
		await form.getByLabel('Server address').fill('(localdb)\\MSSQLLocalDB')
		await form.getByRole('button', { name: 'Test connection' }).click()
		await expect(page.locator('.home-panel')).toContainText('LocalDB and named pipes', { timeout: 20_000 })
		return
	}
	await method.selectOption('own-user')
	await expect(form.getByLabel('Login', { exact: true })).toBeDisabled()
	await expect(form.getByLabel('Password', { exact: true })).toBeDisabled()
	await expect(form.getByLabel('Remember the password')).toBeHidden()
	if (!domainServer) return
	await form.getByLabel('Server address').fill(domainServer)
	await form.getByRole('button', { name: 'Add and connect' }).click()
	await expectServer(page, name)
	const window = queryWindow(page)
	await expect(window.getByRole('status')).toContainText('Ready', { timeout: 20_000 })
	await write(page, window, 'SELECT SUSER_SNAME() AS who')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.locator('.vgrid')).toContainText('SSMW\\ana', { timeout: 20_000 })
	await goToServers(page)
	await deleteServer(page, name)
})

test('the new server form stands beside the list and Escape closes it', async ({ page }) => {
	await signIn(page)
	await page.getByRole('button', { name: 'New server', exact: true }).click()
	const form = page.getByRole('form', { name: 'New server' })
	await form.getByRole('button', { name: 'More options' }).click()
	await form.getByLabel('Instance').fill('SQLEXPRESS')
	await expect(form.getByLabel('Port')).toBeDisabled()
	// Something was typed: it asks first.
	await form.getByLabel('Instance').press('Escape')
	await page.getByRole('alertdialog').getByRole('button', { name: 'Leave' }).click()
	await expect(form).toHaveCount(0)
	await expect(page.getByRole('heading', { name: 'Connect to Server' })).toBeVisible()
})

test('export connections and import them back', async ({ page }) => {
	const name = `Transfer ${Date.now()}`
	await signIn(page)
	await page.getByRole('button', { name: 'New server', exact: true }).click()
	const form = page.getByRole('form', { name: 'New server' })
	await form.getByLabel('Server address').fill('sql-export-test,1433')
	await form.getByLabel('Name in your list').fill(name)
	await form.getByLabel('Login', { exact: true }).fill('app')
	await form.getByRole('button', { name: 'Add server' }).click()
	await expect(serverCard(page, name)).toHaveCount(1)

	await page.getByRole('button', { name: 'Export…' }).click()
	const download = page.waitForEvent('download')
	await page.getByRole('dialog', { name: 'Export connections' }).getByRole('button', { name: 'Export' }).click()
	const file = await download
	expect(file.suggestedFilename()).toBe('ssmw-connections.json')
	const path = await file.path()

	await page.locator('input[type=file]').setInputFiles(path)
	await page
		.getByRole('dialog', { name: /^Import/ })
		.getByRole('button', { name: 'Import' })
		.click()
	await expect(page.locator('.toasts')).toContainText('Connections imported')
	await expect(serverCard(page, name)).toHaveCount(2)
})

test('servers in folders and in an order of their own', async ({ page }) => {
	const stamp = Date.now()
	// Side by side on the page, whatever other servers there are.
	const names = ['A', 'B', 'C'].map(letter => `Order ${stamp} ${letter}`)
	await signIn(page)
	for (const name of names) {
		const form = await newServer(page, name)
		await form.getByRole('button', { name: 'Add server' }).click()
		await expect(serverCard(page, name)).toBeVisible()
	}
	const order = async () => {
		const all = await page.locator('.server-card .server-name').allTextContents()
		return all.filter(name => name.includes(`${stamp}`)).map(name => name.slice(-1))
	}
	const card = (name: string) => serverCard(page, name).getByRole('button', { name, exact: true })

	// A folder, made, renamed and filled.
	const folder = `F ${stamp}`
	await page.getByRole('button', { name: 'New folder' }).click()
	const dialog = page.getByRole('dialog', { name: 'New folder' })
	await dialog.getByRole('button', { name: 'Create folder' }).click()
	await expect(dialog.getByRole('alert')).toContainText('name')
	await dialog.getByLabel('Folder name').fill('Wrong')
	await dialog.getByRole('button', { name: 'Create folder' }).click()
	const heading = (name: string) => page.getByRole('heading', { name })
	await heading('Wrong').getByRole('button', { name: 'Actions on this folder' }).click()
	await page.getByRole('menuitem', { name: 'Edit…' }).click()
	await page.getByRole('dialog', { name: 'Edit folder' }).getByLabel('Folder name').fill(folder)
	await page.getByRole('dialog', { name: 'Edit folder' }).getByRole('button', { name: 'Save' }).click()
	await expect(heading(folder)).toBeVisible()
	await contextMenu(page, card(names[1]), 'Move to', folder)
	await expect.poll(order).toEqual(['B', 'A', 'C'])

	// Only these, so that the mouse needn't scroll.
	await page.getByLabel('Search servers').fill(`${stamp}`)
	// Beside each other: by the menu, then with the mouse, which also takes the card out of its folder.
	await contextMenu(page, card(names[2]), 'Order', 'Move up')
	await expect.poll(order).toEqual(['B', 'C', 'A'])
	await serverCard(page, names[1]).dragTo(serverCard(page, names[0]), { targetPosition: { x: 5, y: 20 } })
	await expect.poll(order).toEqual(['C', 'B', 'A'])
	await page.getByLabel('Search servers').fill('')

	await heading(folder).getByRole('button', { name: 'Actions on this folder' }).click()
	await page.getByRole('menuitem', { name: 'Delete…' }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Delete folder' }).click()
	await expect(heading(folder)).toHaveCount(0)
	await contextMenu(page, card(names[0]), 'Order', 'By last use')
	await expect.poll(order).toEqual(['A', 'B', 'C'])
	for (const name of names) await deleteServer(page, name)
})

serverTest('a second login, a favorite, and the search', async ({ page, name, tree }) => {
	const login = `e2e_second_${Date.now()}`
	const window = await newQuery(page, tree)
	const run = async (script: string) => {
		await write(page, window, script)
		await window.getByRole('button', { name: /Execute/ }).click()
		await expect(window.getByRole('status')).toContainText('Query executed successfully', { timeout: 20_000 })
	}
	await run(`CREATE LOGIN ${login} WITH PASSWORD = 'E2e-Passw0rd!2', CHECK_POLICY = OFF;`)
	await goToServers(page)
	const card = serverCard(page, name)
	await card.getByRole('button', { name, exact: true }).click()
	const panel = page.getByRole('complementary', { name: 'Open the server' })
	await panel.getByRole('button', { name: 'Another login' }).click()
	const form = page.getByRole('form', { name: 'Another login' })
	await form.getByRole('textbox', { name: 'Login' }).fill(login)
	await form.getByRole('textbox', { name: 'Password' }).fill('E2e-Passw0rd!2')
	await form.getByRole('button', { name: 'Add and connect' }).click()
	await expect(page.locator('.statusbar')).toContainText(login, { timeout: 20_000 })
	// Two open servers now, one for each login: close the second again.
	await page.getByRole('complementary', { name: 'Object Explorer' }).getByRole('button', { name: 'Disconnect' }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Disconnect', exact: true }).click()
	await goToServers(page)

	// What the server looked like when it was open last: its product, its databases, its backups.
	await expect(card).toContainText(/Edition|Developer|Enterprise|Standard|Express/)
	await expect(card.locator('.server-db').first()).toBeVisible()
	await expect(card.locator('.server-backup')).toContainText(/back/)
	await contextMenu(page, card.getByRole('button', { name, exact: true }), 'Favorite')
	await expect(card.locator('.i-star')).toBeVisible()
	const search = page.getByLabel('Search servers')
	await search.fill('no such server')
	await expect(card).toHaveCount(0)
	await search.fill(login.toUpperCase())
	await expect(card).toBeVisible()
	await search.fill('')
	await contextMenu(page, card.getByRole('button', { name, exact: true }), 'Connect as', 'sa')
	await expectServer(page, name)
	await run(`DROP LOGIN ${login};`)
})

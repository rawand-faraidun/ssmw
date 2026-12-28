import { expect, type Locator, type Page, test } from '@playwright/test'

// Environment: an SSMW started with SSMW_ADMIN_USER/SSMW_ADMIN_PASSWORD and a reachable SQL Server with the
// fixtures from tests/fixtures/sql.
export const sql = {
	server: process.env.SSMW_E2E_SQL_SERVER ?? 'mssql,1433',
	password: process.env.MSSQL_SA_PASSWORD ?? 'Ssmw-Dev-Passw0rd!'
}

const admin = {
	user: process.env.SSMW_E2E_USER ?? 'admin',
	password: process.env.SSMW_E2E_PASSWORD ?? 'ssmw-dev-password'
}

/** A SQL Server that knows the person whose ticket the app has (`tests/kerberos/run.sh`). */
export const domainServer = process.env.SSMW_TEST_KERBEROS_SERVER ?? ''

/** The desktop app runs these tests too (`cargo xtask desktop e2e`): there, nobody signs in. */
export const inApp = process.env.SSMW_E2E_APP === '1'
/** SSMW reaches the SQL Server's backup folder. The browser tests' SSMW always does (compose, `e2e.yml`). */
export const withShare = !inApp || process.env.SSMW_E2E_SHARE === '1'

export async function signIn(page: Page) {
	if (inApp) {
		await page.goto('/')
		await expect(page.locator('.statusbar')).toContainText('Ready', { timeout: 15_000 })
		return
	}
	await signInAs(page, admin.user, admin.password)
}

export async function signInAs(page: Page, user: string, password: string) {
	await page.goto('/')
	await page.getByLabel('User name').fill(user)
	await page.getByLabel('Password').fill(password)
	await page.getByRole('button', { name: 'Sign in' }).click()
	await expect(page.locator('.statusbar')).toContainText('Ready', { timeout: 15_000 })
}

/** The form at the right of the servers page, filled in for the test's SQL Server. */
export async function newServer(page: Page, name: string): Promise<Locator> {
	await page.getByRole('button', { name: 'New server', exact: true }).click()
	const form = page.getByRole('form', { name: 'New server' })
	await form.getByLabel('Server address').fill(sql.server)
	await form.getByLabel('Name in your list').fill(name)
	// In the app on Windows a new server starts with the Windows account.
	await form.getByLabel('Sign in with').selectOption('sql')
	await form.getByLabel('Login', { exact: true }).fill('sa')
	await form.getByLabel('Password', { exact: true }).fill(sql.password)
	await form.getByLabel('Trust server certificate').check()
	return form
}

export function serverCard(page: Page, name: string): Locator {
	return page.locator('.server-card', { hasText: name })
}

/** The saved servers: the first button of the rail. */
export async function goToServers(page: Page) {
	await page.getByRole('navigation', { name: 'SSMW' }).getByRole('button', { name: 'Servers' }).click()
	await expect(page.getByRole('heading', { name: 'Connect to Server' })).toBeVisible()
}

/** The server's workspace is in front: Object Explorer shows it. */
export async function expectServer(page: Page, name: string) {
	await expect(
		page.getByRole('tree', { name: 'Object Explorer' }).getByRole('button', { name: new RegExp(`^${name}`) })
	).toBeVisible({ timeout: 20_000 })
}

/** Saves a server and connects to it: its workspace (Object Explorer, a query window) comes to the front. */
export async function connectServer(page: Page, name: string) {
	const form = await newServer(page, name)
	await form.getByRole('button', { name: 'Add and connect' }).click()
	await expectServer(page, name)
}

/** A test with a server of its own open. At its end nothing may have gone wrong in the page. */
export function serverTest(
	title: string,
	body: (on: { page: Page; name: string; tree: Locator }) => Promise<void>,
	timeout = 120_000
) {
	test(title, async ({ page, browserName }) => {
		test.setTimeout(timeout)
		const errors: string[] = []
		page.on('pageerror', e => errors.push(e.message))
		page.on('console', m => {
			// Playwright adds a style element of its own for every WebKit screenshot, and the CSP refuses it.
			if (browserName === 'webkit' && m.text().startsWith('Refused to apply a stylesheet')) return
			// Browsers warn that COOP is ignored on plain-HTTP origins; it applies once served over HTTPS.
			if (m.text().includes('Cross-Origin-Opener-Policy')) return
			// Tests cut connections on purpose.
			if (m.text().includes('ERR_CONNECTION_RESET')) return
			if (m.type() === 'error') errors.push(m.text())
		})
		const name = `E2E ${Date.now()}`
		await signIn(page)
		await connectServer(page, name)
		await body({ page, name, tree: page.getByRole('tree', { name: 'Object Explorer' }) })
		expect(errors).toEqual([])
	})
}

/** Opens `Databases` and the fixtures' database below it. */
export async function openDatabase(tree: Locator) {
	await tree
		.getByRole('button', { name: /^Databases$/ })
		.first()
		.click()
	await tree.getByRole('button', { name: /SsmwFixtures/ }).click()
	await expect(tree.getByRole('button', { name: /Programmability$/ }).first()).toBeVisible({ timeout: 20_000 })
}

export async function openTables(tree: Locator) {
	await openDatabase(tree)
	await tree
		.getByRole('button', { name: /Tables$/ })
		.first()
		.click()
}

/** The query window in front. */
export function queryWindow(page: Page): Locator {
	return page.locator('.tab-panel:not([hidden]) .query-window')
}

/** A new query window in the fixtures' database. */
export async function newQuery(page: Page, tree: Locator): Promise<Locator> {
	await openDatabase(tree)
	await page.getByRole('button', { name: 'New Query' }).click()
	const window = queryWindow(page)
	await expect(window.getByRole('status')).toContainText('Ready', { timeout: 20_000 })
	await expect(window.getByLabel('Database')).toHaveValue('SsmwFixtures')
	return window
}

/** Replaces what the editor holds. Deletes first: typing over a selection makes Chrome try an inline-styled span. */
export async function write(page: Page, window: Locator, script: string) {
	await window.locator('.cm-content').first().click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type(script)
}

/** Closes the tab in front. */
export async function closeTab(page: Page) {
	await page.locator('.tab.is-active .tab-close').click()
}

/** Picks an item of a menu in the menu bar; `path` leads through submenus. */
export async function menu(page: Page, top: string, ...path: (string | RegExp)[]) {
	const app = page as unknown as { menu?: (top: string, path: (string | RegExp)[]) => Promise<boolean> }
	if (await app.menu?.(top, path)) return
	await page.locator('.menubar').getByRole('menuitem', { name: top, exact: true }).click()
	const lists = page.getByRole('menu')
	for (const name of path)
		await lists.getByRole('menuitem', { name }).or(lists.getByRole('menuitemcheckbox', { name })).last().click()
}

/** File, Open file…, and these as the answer. */
export async function openFiles(page: Page, ...files: { name: string; mimeType: string; buffer: Buffer }[]) {
	const app = page as unknown as { choose?: (files: { name: string; buffer: Buffer }[]) => Promise<void> }
	if (app.choose) {
		await app.choose(files)
		await menu(page, 'File', 'Open file…')
		return
	}
	const chooser = page.waitForEvent('filechooser')
	await menu(page, 'File', 'Open file…')
	await (await chooser).setFiles(files)
}

/** Right-click, then the item; `path` leads through submenus. */
export async function contextMenu(page: Page, on: Locator, ...path: string[]) {
	await on.click({ button: 'right' })
	const lists = page.getByRole('menu')
	for (const name of path)
		await lists
			.getByRole('menuitem', { name, exact: true })
			.or(lists.getByRole('menuitemcheckbox', { name, exact: true }))
			.click()
}

export async function deleteServer(page: Page, name: string) {
	const cards = serverCard(page, name)
	const before = await cards.count()
	await contextMenu(page, cards.first().getByRole('button', { name }).first(), 'Delete…')
	await page.getByRole('alertdialog').getByRole('button', { name: 'Delete server' }).click()
	// The cards after it move: whoever deletes the next one has to find that where it stays.
	if (before > 0) await expect(cards).toHaveCount(before - 1)
}

export async function disconnect(page: Page) {
	await page.getByRole('complementary', { name: 'Object Explorer' }).getByRole('button', { name: 'Disconnect' }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Disconnect', exact: true }).click()
	await expect(page.getByRole('heading', { name: 'Connect to Server' })).toBeVisible()
}

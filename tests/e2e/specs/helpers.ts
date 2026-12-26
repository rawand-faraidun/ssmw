import { expect, type Locator, type Page } from '@playwright/test'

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

export async function signIn(page: Page) {
	await page.goto('/')
	await page.getByLabel('User name').fill(admin.user)
	await page.getByLabel('Password').fill(admin.password)
	await page.getByRole('button', { name: 'Sign in' }).click()
	await expect(page.locator('.statusbar')).toContainText('Ready', { timeout: 15_000 })
}

/** The form at the right of the servers page, filled in for the test's SQL Server. */
export async function newServer(page: Page, name: string): Promise<Locator> {
	await page.getByRole('button', { name: 'New server', exact: true }).click()
	const form = page.getByRole('form', { name: 'New server' })
	await form.getByLabel('Server address').fill(sql.server)
	await form.getByLabel('Name in your list').fill(name)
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

/** Picks an item of a menu in the menu bar; `path` leads through submenus. */
export async function menu(page: Page, top: string, ...path: string[]) {
	await page.locator('.menubar').getByRole('menuitem', { name: top, exact: true }).click()
	const lists = page.getByRole('menu')
	for (const name of path)
		await lists.getByRole('menuitem', { name }).or(lists.getByRole('menuitemcheckbox', { name })).last().click()
}

/** Right-click, then the item; `path` leads through submenus. */
export async function contextMenu(page: Page, on: Locator, ...path: string[]) {
	await on.click({ button: 'right' })
	for (const name of path) await page.getByRole('menu').getByRole('menuitem', { name, exact: true }).click()
}

export async function deleteServer(page: Page, name: string) {
	await contextMenu(page, serverCard(page, name).first().getByRole('button', { name }).first(), 'Delete…')
	await page.getByRole('alertdialog').getByRole('button', { name: 'Delete server' }).click()
}

export async function disconnect(page: Page) {
	await page.getByRole('complementary', { name: 'Object Explorer' }).getByRole('button', { name: 'Disconnect' }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Disconnect', exact: true }).click()
	await expect(page.getByRole('heading', { name: 'Connect to Server' })).toBeVisible()
}

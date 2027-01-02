import { expect, type Locator, type Page } from '@playwright/test'
import { closeTab, contextMenu, openDatabase, queryWindow, serverTest } from './helpers'

/** A page that hands its change to a query window: waits for its end, closes it, then the page. */
async function ranAsScript(page: Page) {
	await expect(queryWindow(page).getByRole('status')).toContainText('Query executed successfully', { timeout: 60_000 })
	await closeTab(page)
}

async function answer(page: Page, name: string) {
	await page.getByRole('alertdialog').getByRole('button', { name, exact: true }).click()
}

serverTest(
	'a database through its whole life: made, taken offline, renamed, shrunk, detached, attached and deleted',
	async ({ page, tree }) => {
		const databases = tree.getByRole('button', { name: /^Databases$/ }).first()
		const named = (name: string): Locator => tree.getByRole('button', { name: new RegExp(`^${name}\\b`) }).first()
		const first = `E2ELife${Date.now()}`
		const second = `${first}_2`

		await contextMenu(page, databases, 'New Database…')
		const form = page.getByRole('form', { name: 'New Database' })
		await form.getByLabel('Database name').fill(first)
		await form.getByLabel('Recovery model').selectOption({ label: 'Simple' })
		await form.getByRole('button', { name: 'Create database' }).click()
		await ranAsScript(page)
		await closeTab(page)
		await databases.click()
		await expect(named(first)).toBeVisible({ timeout: 20_000 })

		await contextMenu(page, named(first), 'Properties')
		const properties = page.getByRole('form', { name: `Database Properties · ${first}` })
		await expect(properties.getByLabel('Recovery model')).toHaveValue(/simple/i, { timeout: 20_000 })
		await closeTab(page)

		await contextMenu(page, named(first), 'Tasks', 'Shrink…')
		const shrink = page.getByRole('form', { name: `Shrink · ${first}` })
		await shrink.getByRole('button', { name: 'Shrink', exact: true }).click()
		await ranAsScript(page)
		await closeTab(page)

		const state = page.getByRole('form', { name: `Take Offline / Bring Online · ${first}` })
		await contextMenu(page, named(first), 'Tasks', 'Take Offline / Bring Online…')
		await state.getByLabel(/^Close existing connections/).check()
		await state.getByRole('button', { name: 'Take offline' }).click()
		await answer(page, 'Take offline')
		await ranAsScript(page)
		await state.getByRole('button', { name: 'Refresh' }).click()
		await state.getByRole('button', { name: 'Bring online' }).click()
		await ranAsScript(page)
		await state.getByRole('button', { name: 'Refresh' }).click()
		await expect(state.getByRole('button', { name: 'Take offline' })).toBeVisible({ timeout: 20_000 })
		await closeTab(page)

		await contextMenu(page, named(first), 'Rename…')
		const rename = page.getByRole('form', { name: `Rename Database · ${first}` })
		await rename.getByLabel('New name').fill(second)
		await rename.getByLabel(/^Close existing connections/).check()
		await rename.getByRole('button', { name: 'Rename', exact: true }).click()
		await answer(page, 'Rename')
		await ranAsScript(page)
		await closeTab(page)
		await expect(named(second)).toBeVisible({ timeout: 20_000 })

		await contextMenu(page, named(second), 'Tasks', 'Detach…')
		const detach = page.getByRole('form', { name: `Detach Database · ${second}` })
		await detach.getByLabel(/^Close existing connections/).check()
		await detach.getByRole('button', { name: 'Detach', exact: true }).click()
		await answer(page, 'Detach')
		await ranAsScript(page)
		await expect(named(second)).toHaveCount(0, { timeout: 20_000 })

		await contextMenu(page, databases, 'Attach…')
		const attach = page.getByRole('form', { name: 'Attach Database' })
		const picker = page.getByRole('dialog', { name: 'Locate file on the server' })
		for (const [button, file] of [
			['Pick the .mdf file…', `${first}.mdf`],
			['Add a file…', `${first}_log.ldf`]
		] as const) {
			await attach.getByRole('button', { name: button }).click()
			await picker.getByRole('row', { name: new RegExp(`^${file.replace('.', '\\.')}`) }).dblclick()
			await expect(attach.getByText(file)).toBeVisible()
		}
		await expect(attach.getByLabel('Attach as')).toHaveValue(first)
		await attach.getByRole('button', { name: 'Attach', exact: true }).click()
		await ranAsScript(page)
		await expect(named(first)).toBeVisible({ timeout: 20_000 })

		await contextMenu(page, named(first), 'Delete…')
		const remove = page.getByRole('form', { name: `Delete Database · ${first}` })
		await expect(remove.getByText('It has never been backed up.')).toBeVisible({ timeout: 20_000 })
		await remove.getByLabel(/^Close existing connections/).check()
		await remove.getByLabel(`Type ${first} to delete it`).fill(first)
		await remove.getByRole('button', { name: 'Delete', exact: true }).click()
		await answer(page, 'Delete')
		await ranAsScript(page)
		await expect(named(first)).toHaveCount(0, { timeout: 20_000 })
	},
	240_000
)

serverTest('masks, row-level security and encryption of a database', async ({ page, tree }) => {
	await openDatabase(tree)
	const security = tree.getByRole('button', { name: /^Security$/ }).first()
	await contextMenu(page, security, 'Data Masking…')
	const masks = page.getByRole('form', { name: /^Data Masking/ })
	const column = masks.getByLabel('Mask a column')
	const option = column.locator('option', { hasText: /^sales\.Product\.Name / })
	await expect(option).toHaveCount(1, { timeout: 20_000 })
	await column.selectOption((await option.getAttribute('value')) ?? '')
	await masks.getByRole('button', { name: 'Add mask' }).click()
	await masks.getByRole('button', { name: 'Open as script' }).click()
	await expect(queryWindow(page).locator('.cm-content')).toContainText('ADD MASKED WITH (FUNCTION = ')
	await closeTab(page)
	await page.getByRole('tab', { name: /^Data Masking/ }).click()
	await closeTab(page)

	await contextMenu(page, security, 'Row-Level Security…')
	const policies = page.getByRole('form', { name: /^Row-Level Security/ })
	await expect(policies.getByRole('button', { name: 'Refresh' })).toBeVisible({ timeout: 20_000 })
	await expect(policies.getByRole('alert')).toHaveCount(0)
	await closeTab(page)

	await contextMenu(page, tree.getByRole('button', { name: /^SsmwFixtures/ }).first(), 'Database Encryption')
	const encryption = page.locator('.tab-panel:not([hidden])')
	await expect(encryption.getByRole('heading', { name: /^Database Encryption/ })).toBeVisible({ timeout: 20_000 })
	await expect(encryption.getByRole('alert')).toHaveCount(0)
	await closeTab(page)
})

serverTest('the server: its properties, and a linked server', async ({ page, name, tree }) => {
	await contextMenu(page, tree.getByRole('button', { name: new RegExp(`^${name}`) }), 'Properties')
	const server = page.getByRole('form', { name: /^Server Properties/ })
	await expect(server.getByText(/Developer Edition/)).toBeVisible({ timeout: 20_000 })
	await closeTab(page)

	await tree.getByRole('button', { name: /^Server Objects$/ }).click()
	const folder = tree.getByRole('button', { name: /^Linked Servers/ })
	await contextMenu(page, folder, 'New Linked Server…')
	const linked = page.getByRole('form', { name: 'New Linked Server' })
	const to = `e2e_link_${Date.now()}`
	await linked.getByLabel('Linked server', { exact: true }).fill(to)
	await linked.getByRole('button', { name: 'Open as script' }).click()
	await expect(queryWindow(page).locator('.cm-content')).toContainText(`sp_addlinkedserver @server = N'${to}'`)
	await closeTab(page)
	await page.getByRole('tab', { name: 'New Linked Server' }).click()
	await linked.getByRole('button', { name: 'Add linked server' }).click()
	await folder.click()
	const node = tree.getByRole('button', { name: new RegExp(`^${to}`) })
	await expect(node).toBeVisible({ timeout: 20_000 })
	await page
		.getByRole('form', { name: `Linked Server Properties · ${to}` })
		.getByRole('button', { name: 'Delete…' })
		.click()
	await answer(page, 'Delete')
	await expect(node).toHaveCount(0, { timeout: 20_000 })
})

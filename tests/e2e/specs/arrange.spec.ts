import { expect, type Locator, type Page } from '@playwright/test'
import { closeTab, contextMenu, inApp, menu, newQuery, queryWindow, serverTest, write } from './helpers'

// The mark of a script that isn't saved is part of a tab's name.
const tab = (page: Page, name: string) => page.getByRole('tab', { name: new RegExp(`^${name}( not saved)?$`) })
const seen = (page: Page) => page.locator('.tab-panel:not([hidden])')
const box = async (what: Locator) => {
	const box = await what.boundingBox()
	if (!box) throw new Error('not laid out')
	return box
}

async function run(window: Locator) {
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('button', { name: /Execute/ })).toBeEnabled({ timeout: 20_000 })
}

/** Drags a tab to a place of the page. */
async function drag(page: Page, from: Locator, to: { x: number; y: number }) {
	const at = await box(from)
	await page.mouse.move(at.x + 20, at.y + at.height / 2)
	await page.mouse.down()
	await page.mouse.move(at.x + 40, at.y + at.height / 2 + 12)
	await page.mouse.move(to.x - 5, to.y)
	await page.mouse.move(to.x, to.y)
	await page.mouse.up()
}

serverTest('two windows side by side, by menu, by dragging, and back', async ({ page, tree }) => {
	const first = await newQuery(page, tree)
	const firstName = (await page.locator('.tab.is-active .tab-name').textContent()) ?? ''
	await write(page, first, 'SELECT 1 AS one;')
	await page.getByRole('button', { name: 'New Query' }).first().click()
	const secondName = (await page.locator('.tab.is-active .tab-name').textContent()) ?? ''
	expect(secondName).not.toBe(firstName)
	await expect(queryWindow(page).getByLabel('Database')).toHaveValue('SsmwFixtures', { timeout: 20_000 })
	await write(page, queryWindow(page), 'SELECT 2 AS two;')

	// The menu of the tab: beside the others.
	await contextMenu(page, tab(page, secondName), 'Move to the side')
	await expect(seen(page)).toHaveCount(2)
	const left = page.locator('.tab-panel:not(.aside):not([hidden])')
	const right = page.locator('.tab-panel.aside:not([hidden])')
	expect((await box(right)).x).toBeGreaterThan((await box(left)).x + 100)
	await expect(page.locator('.tabs.aside').getByRole('tab')).toHaveCount(1)
	// The window that is used gets the keys, and tells its state.
	await page.keyboard.press('F5')
	await expect(right.locator('.vgrid')).toContainText('two')
	await expect(left.locator('.vgrid')).toHaveCount(0)
	await expect(page.locator('.tab-panel:not([hidden]) .query-status:not([hidden])')).toHaveCount(1)
	await left.locator('.cm-content').click()
	await page.keyboard.press('F5')
	await expect(left.locator('.vgrid')).toContainText('one')

	// The line between them, with the keys.
	const wide = (await box(left)).width
	const line = page.getByRole('separator', { name: 'Resize the two groups of windows' })
	await line.focus()
	for (let i = 0; i < 5; i++) await page.keyboard.press('ArrowLeft')
	await expect(line).toHaveAttribute('aria-valuenow', '40')
	expect((await box(left)).width).toBeLessThan(wide - 30)

	// One above the other.
	await contextMenu(page, tab(page, secondName), 'Move below')
	expect((await box(right)).y).toBeGreaterThan((await box(left)).y + 60)

	// Dragged back to the tabs of the first group, before the first: one group again, its script still there.
	const target = await box(tab(page, firstName))
	await drag(page, tab(page, secondName), { x: target.x + 4, y: target.y + target.height / 2 })
	await expect(seen(page)).toHaveCount(1)
	await expect(page.getByRole('tablist', { name: 'Second group' })).toHaveCount(0)
	const names = page.locator('.tabs .tab-name')
	await expect(names.nth((await names.count()) - 1)).toHaveText(firstName)
	await expect(queryWindow(page).locator('.cm-content')).toContainText('SELECT 2 AS two;')

	// Dropped at the end side of the page: beside the others. Escape stops a drag.
	const page1 = await box(page.locator('main.documents'))
	const end = { x: page1.x + page1.width - 60, y: page1.y + page1.height / 3 }
	await drag(page, tab(page, secondName), end)
	await expect(right).toHaveCount(1)
	// The last window of a group closes the group.
	await right.locator('.cm-content').click()
	await page.locator('.tabs.aside .tab-close').click()
	await expect(seen(page)).toHaveCount(1)
	await expect(tab(page, firstName)).toHaveAttribute('aria-selected', 'true')
})

serverTest('tabs are renamed, pinned, duplicated and closed together', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	const name = (await page.locator('.tab.is-active .tab-name').textContent()) ?? ''
	await write(page, window, 'SELECT 7 AS seven;')
	await contextMenu(page, tab(page, name), 'Rename the tab')
	await page.getByLabel('Name of the tab').fill('Orders of today')
	await page.keyboard.press('Enter')
	const orders = tab(page, 'Orders of today')
	await expect(orders).toBeFocused()

	await contextMenu(page, orders, 'Duplicate')
	await expect(queryWindow(page).locator('.cm-content')).toHaveText('SELECT 7 AS seven;')
	await expect(queryWindow(page).getByLabel('Database')).toHaveValue('SsmwFixtures', { timeout: 20_000 })

	await contextMenu(page, orders, 'Pin the tab')
	await expect(page.locator('.tabs .tab-name').first()).toHaveText('Orders of today')
	// A pinned one stays.
	await contextMenu(page, orders, 'Close all')
	await expect(page.locator('.tabs .tab-name')).toHaveCount(1)
	await expect(orders).toBeVisible()
	await page.locator('.tab-pin').click()
	await closeTab(page)
	await expect(page.getByRole('heading', { name: 'No windows open on this server.' })).toBeVisible()
})

serverTest('results beside the script, kept with the settings', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(page, window, 'SELECT 1 AS one;')
	await run(window)
	const [editor, results] = [window.locator('.editor'), window.locator('.query-output')]
	const [above, below, whole] = [await box(editor), await box(results), await box(window)]
	expect(Math.abs(below.y - above.y - above.height)).toBeLessThan(2)
	expect(Math.abs(below.width - whole.width)).toBeLessThan(2)
	expect(Math.abs(below.y + below.height - whole.y - whole.height)).toBeLessThan(2)
	await menu(page, 'View', 'Results beside the script')
	try {
		expect((await box(results)).x).toBeGreaterThan((await box(editor)).x + 50)
		const before = (await box(editor)).width
		const line = window.getByRole('separator', { name: 'Resize the results' })
		await line.focus()
		await page.keyboard.press('ArrowRight')
		await page.keyboard.press('ArrowRight')
		expect((await box(editor)).width).toBeGreaterThan(before + 5)
		await page.keyboard.press('ArrowLeft')
		await page.keyboard.press('ArrowLeft')
		// Another window has it too.
		await page.getByRole('button', { name: 'New Query' }).first().click()
		const second = queryWindow(page)
		expect((await box(second.locator('.query-output'))).x).toBeGreaterThan(
			(await box(second.locator('.editor'))).x + 50
		)
	} finally {
		await menu(page, 'View', 'Results beside the script')
	}
	const apart = async () =>
		(await box(queryWindow(page).locator('.query-output'))).x - (await box(queryWindow(page).locator('.editor'))).x
	await expect.poll(apart).toBeLessThan(50)
})

serverTest('own queries, own keys and own buttons', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	const name = (await page.locator('.tab.is-active .tab-name').textContent()) ?? ''
	const toolbar = window.getByRole('toolbar', { name: 'Query' })
	await toolbar.click({ button: 'right', position: { x: 3, y: 3 } })
	await page.getByRole('menuitemcheckbox', { name: 'Comment lines', exact: true }).click()
	await expect(toolbar.getByRole('button', { name: 'Comment lines' })).toBeVisible()
	await toolbar.click({ button: 'right', position: { x: 3, y: 3 } })
	await page.getByRole('menuitem', { name: 'Own queries and keys…' }).click()

	const settings = page.getByRole('region', { name: 'Settings' })
	await settings.getByRole('button', { name: 'Add a query' }).click()
	const own = settings.getByRole('group', { name: 'Query 1' })
	await own.getByLabel('Name').fill('Count')
	await own.getByLabel('Statement').fill('SELECT COUNT(*) AS n, 21 * 2 AS answer FROM {selection};')
	await own.getByLabel('In the toolbar').check()
	const keys = own.getByRole('button', { name: /^Change the keys for/ })
	// A letter alone writes, and can't be had.
	await keys.click()
	await page.keyboard.press('g')
	await expect(own.getByRole('alert')).toContainText('Take a function key')
	await page.keyboard.press('Control+Alt+g')
	await expect(own.locator('kbd')).toBeVisible()

	// Keys that do something else now: a question first.
	await settings.getByLabel('Find a command').fill('query estimated')
	const plan = settings.locator('.commands tr:not([hidden])')
	await expect(plan).toHaveCount(1)
	await plan.getByRole('button', { name: /^Change the keys for/ }).click()
	await page.keyboard.press('F8')
	await expect(page.getByRole('alertdialog')).toContainText('Object Explorer')
	await page.getByRole('alertdialog').getByRole('button', { name: 'Use it' }).click()
	await expect(plan.locator('kbd')).toHaveText('F8')

	await tab(page, name).click()
	await write(page, window, 'sales.Customer')
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Control+Alt+g')
	await expect(window.locator('.vgrid')).toContainText('answer')
	await expect(window.locator('.vgrid-cell.num').last()).toHaveText('42')
	await expect(toolbar.getByRole('button', { name: 'Count' })).toBeEnabled()
	await write(page, window, 'SELECT * FROM sales.Customer;')
	await page.keyboard.press('F8')
	await expect(window.getByRole('tab', { name: 'Execution plan' })).toBeVisible({ timeout: 20_000 })
	// Object Explorer is still there: F8 isn't its key any more.
	await expect(tree).toBeVisible()

	// Back to how it was: the settings are the user's.
	await toolbar.click({ button: 'right', position: { x: 3, y: 3 } })
	await page.getByRole('menuitemcheckbox', { name: 'Comment lines', exact: true }).click()
	await toolbar.click({ button: 'right', position: { x: 3, y: 3 } })
	await page.getByRole('menuitem', { name: 'Own queries and keys…' }).click()
	await settings.getByRole('button', { name: 'All back to the usual' }).click()
	await settings.getByRole('button', { name: 'Delete query 1' }).click()
	await expect(own).toHaveCount(0)
	await page.waitForTimeout(inApp ? 200 : 1_500)
})

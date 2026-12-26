import { expect } from '@playwright/test'
import { closeTab, menu, openTables, serverTest } from './helpers'

serverTest(
	'the tree opens down to the columns, filters a folder, and Properties follow the selection',
	async ({ page, name, tree }) => {
		await tree
			.getByRole('button', { name: /Databases$/ })
			.first()
			.click()
		await tree.getByRole('button', { name: /SsmwFixtures/ }).click()
		await tree
			.getByRole('button', { name: /Tables$/ })
			.first()
			.click()
		await tree.getByRole('button', { name: /sales\.Customer/ }).click()
		await tree.getByRole('button', { name: /Columns$/ }).click()
		await expect(tree.getByText('(PK, int, not null)')).toBeVisible()
		// Filter a folder by name (Filter… in its context menu), then remove the filter.
		await tree
			.getByRole('button', { name: /Tables$/ })
			.first()
			.click({ button: 'right' })
		await page.getByRole('menuitem', { name: 'Filter…' }).click()
		await tree.getByLabel(/^Filter Tables/).fill('cust')
		await expect(tree.getByRole('button', { name: /sales\.Customer/ })).toBeVisible()
		await expect(tree.getByRole('button', { name: /sales\.Product/ })).toHaveCount(0)
		await tree
			.getByRole('button', { name: /Tables.*\(filtered\)/ })
			.first()
			.click({ button: 'right' })
		await page.getByRole('menuitem', { name: 'Remove filter' }).click()
		await expect(tree.getByRole('button', { name: /sales\.Product/ })).toBeVisible()

		// Selecting a table shows its properties. F4 opens the pane, unless a test before this one left it open: that is kept
		// with the user.
		const properties = page.getByRole('complementary', { name: 'Properties' })
		if (!(await properties.isVisible())) await page.keyboard.press('F4')
		await tree.getByRole('button', { name: /sales\.Customer/ }).click()
		await expect(properties).toContainText('Row count')
		await expect(properties).toContainText('People who buy things.')
	}
)

serverTest('Object Explorer Details lists what is selected', async ({ page, tree }) => {
	await openTables(tree)
	await tree.getByRole('button', { name: /sales\.Customer/ }).click()
	// F7: Object Explorer Details of the selected table; drill in, walk back, filter.
	await page.keyboard.press('F7')
	const details = page.getByRole('region', { name: 'Object Explorer Details' })
	await expect(details.getByRole('row', { name: /Columns/ })).toBeVisible()
	await details.getByRole('row', { name: /Columns/ }).dblclick()
	await expect(details).toContainText('(PK, int, not null)')
	await details.getByRole('button', { name: /sales\.Customer/ }).click()
	await expect(details.getByRole('row', { name: /Keys/ })).toBeVisible()
	await details.getByLabel('Filter').fill('key')
	await expect(details.getByRole('row', { name: /Columns/ })).toHaveCount(0)
})

serverTest('the command palette and Find Object', async ({ page, name }) => {
	// The command palette (F1): Escape closes it; typing narrows the list and Enter runs the first match.
	await page.keyboard.press('F1')
	const palette = page.getByRole('dialog', { name: 'Command palette' })
	await expect(palette.getByRole('option', { name: /Activity Monitor/ }).first()).toBeVisible()
	await palette.getByLabel('Type a command').press('Escape')
	await expect(palette).toHaveCount(0)
	await page.locator('.menubar-search button').click()
	await palette.getByLabel('Type a command').fill('find obj')
	await expect(palette.getByRole('option').first()).toContainText('Find Object')

	// Find Object (Ctrl+Alt+F, or from the palette): a name across databases; a match opens its Details.
	await palette.getByLabel('Type a command').press('Enter')
	await expect(palette).toHaveCount(0)
	const find = page.getByRole('region', { name: 'Find Object' })
	await find.getByLabel('Object name').fill('custom')
	await find.getByLabel('Object name').press('Enter')
	const match = find.getByRole('row', { name: /sales\.Customer.*SsmwFixtures/ })
	await expect(match).toBeVisible({ timeout: 20_000 })
	await match.click()
	await expect(page.getByRole('tab', { name: /^Details · sales\.Customer/, selected: true })).toBeVisible()
	await closeTab(page)
	await page.getByRole('tab', { name: 'Find Object' }).click()
	await closeTab(page)
})

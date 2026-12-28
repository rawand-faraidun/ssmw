import { expect, type Page } from '@playwright/test'
import { closeTab, contextMenu, openTables, queryWindow, serverTest, write } from './helpers'

/** Apply runs its script in a query window: waits for its end and closes it. */
async function applied(page: Page) {
	await expect(queryWindow(page).getByRole('status')).toContainText('Query executed successfully', { timeout: 60_000 })
	await closeTab(page)
}

/** Types into a field and leaves it, as people do. */
async function put(page: Page, field: ReturnType<Page['getByLabel']>, text: string) {
	await field.fill(text)
	await page.keyboard.press('Tab')
}

serverTest('a table is designed, made, changed and renamed', async ({ page, tree }) => {
	const name = `E2EDesign${Date.now()}`
	const folder = tree.getByRole('button', { name: /^Tables/ }).first()
	const node = (table: string) => tree.getByRole('button', { name: new RegExp(`^dbo\\.${table}\\b`) }).first()
	await openTables(tree)
	await contextMenu(page, folder, 'New Table…')
	const form = page.locator('.tab-panel:not([hidden])').getByRole('form', { name: 'Table designer' })
	const tab = (text: string) => form.getByRole('tab', { name: new RegExp(`^${text}`) })

	// Columns: typed one after the other in the grid.
	await put(page, form.getByLabel('Table name'), name)
	const added = form.getByLabel('New column', { exact: true })
	await put(page, added, 'Id')
	await expect(form.getByLabel('Type of column 1')).toBeFocused()
	await put(page, form.getByLabel('Type of column 1'), 'int')
	await form.getByRole('checkbox', { name: 'Identity' }).check()
	await form.getByRole('checkbox', { name: 'Primary key' }).check()
	await put(page, added, 'Name')
	await put(page, form.getByLabel('Type of column 2'), 'nvarchar(0)')
	await expect(form.getByRole('listitem').filter({ hasText: 'nvarchar takes a number from 1 to 4000.' })).toBeVisible()
	await expect(form.getByRole('button', { name: 'Apply' })).toBeDisabled()
	await put(page, form.getByLabel('Type of column 2'), 'nvarchar(40)')
	await put(page, form.getByLabel('Default of column 2'), "N'?'")
	await put(page, form.getByLabel('Description of column 2'), 'As on the passport')
	await put(page, added, 'Parent')
	await form.getByLabel('Data type').selectOption('int')

	// An index and a check.
	await tab('Indexes').click()
	await form.getByRole('button', { name: 'Add index' }).click()
	await form.getByLabel('Add a column…').first().selectOption('Name')
	await expect(form.getByRole('row').filter({ hasText: `IX_${name}_Name` })).toBeVisible()
	await tab('Constraints').click()
	await form.getByRole('button', { name: 'Add check' }).click()
	await put(page, form.getByLabel('Condition', { exact: true }), "Name <> N''")
	await form.getByRole('button', { name: 'Apply' }).click()
	await applied(page)
	await expect(page.locator('.tab.is-active')).toContainText(`Design · dbo.${name}`)
	await expect(form.getByRole('button', { name: 'Apply' })).toHaveCount(0)
	await expect(node(name)).toBeVisible({ timeout: 20_000 })

	// A foreign key to itself: the other side is its key.
	await tab('Keys').click()
	await expect(form.getByRole('row').filter({ hasText: `PK_${name}` })).toContainText('Primary key')
	await form.getByRole('button', { name: 'Add foreign key' }).click()
	await form.getByLabel('Referenced table').selectOption({ label: `dbo.${name}` })
	await expect(form.getByLabel('Referenced column')).toHaveValue('Id')
	await form.getByLabel('Column in this table').selectOption('Parent')
	await tab('Columns').click()
	await expect(form.getByLabel('Default of column 2')).toHaveValue("(N'?')")
	await expect(form.getByLabel('Description of column 2')).toHaveValue('As on the passport')
	await put(page, form.getByLabel('Name of column 2'), 'FullName')
	await put(page, form.getByLabel('Type of column 2'), 'varchar(80)')
	await expect(form.getByText('3 changes not saved yet').or(form.getByText('2 changes not saved yet'))).toBeVisible()
	await form.getByRole('button', { name: 'Apply' }).click()
	const question = page.getByRole('alertdialog')
	await expect(question).toContainText('go on using the old name Name')
	await question.getByRole('button', { name: 'Apply' }).click()
	await applied(page)
	await expect(form.getByLabel('Name of column 2')).toHaveValue('FullName')
	await tab('Constraints').click()
	await expect(form.getByRole('row').filter({ hasText: `CK_${name}` })).toContainText('[FullName]')

	// A script that fails leaves the table as it was, and what was typed on the page.
	await form.getByRole('button', { name: 'Add check' }).click()
	await put(page, form.getByLabel('Condition', { exact: true }), 'Nothing = 1')
	await form.getByRole('button', { name: 'Apply' }).click()
	await expect(queryWindow(page).getByRole('status')).toContainText(/error/i, { timeout: 60_000 })
	await closeTab(page)
	await expect(form.getByText('the table is as it was')).toBeVisible({ timeout: 20_000 })
	await form.getByRole('button', { name: 'Revert' }).click()
	await expect(form.getByRole('button', { name: 'Apply' })).toHaveCount(0)

	// Gone again.
	await tab('Triggers').click()
	await expect(form.getByText('This table has no triggers.')).toBeVisible()
	await tab('Permissions').click()
	await expect(form.getByRole('form').or(form.getByRole('region')).first()).toBeVisible({ timeout: 20_000 })
	await closeTab(page)
	await contextMenu(page, node(name), 'Design')
	await expect(form.getByLabel('Table name')).toHaveValue(name)
	await put(page, form.getByLabel('Table name'), `${name}_2`)
	await form.getByRole('button', { name: 'Apply' }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Apply' }).click()
	await applied(page)
	await expect(node(`${name}_2`)).toBeVisible({ timeout: 20_000 })

	await page.getByRole('button', { name: 'New Query' }).click()
	const window = queryWindow(page)
	await expect(window.getByRole('status')).toContainText('Ready', { timeout: 20_000 })
	await write(page, window, `DROP TABLE SsmwFixtures.dbo.${name}_2;`)
	await page.keyboard.press('Escape')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query executed successfully')
})

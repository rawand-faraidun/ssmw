import { expect, test } from '@playwright/test'
import { closeTab, connectServer, menu, newQuery, openTables, queryWindow, serverTest, signIn, write } from './helpers'

serverTest('completion, hover and parameter info know the database', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	// Completion knows the database: tables after "FROM schema.", columns through an alias.
	await window.locator('.cm-content').click()
	await page.keyboard.type('SELECT * FROM sales.')
	const suggestions = window.locator('.cm-tooltip-autocomplete')
	await expect(suggestions).toContainText('Customer', { timeout: 10_000 })
	await page.keyboard.press('Escape')
	// And without the schema, which is added where it is needed.
	await write(page, window, 'SELECT * FROM ')
	await page.keyboard.type('cust')
	await expect(suggestions.locator('[aria-selected="true"]')).toContainText('Customer')
	await page.waitForTimeout(150)
	await page.keyboard.press('Enter')
	await expect(window.locator('.cm-content')).toContainText('SELECT * FROM sales.Customer')
	await write(page, window, 'SELECT c. FROM sales.Customer AS c')
	await page.keyboard.press('Home')
	for (let i = 0; i < 'SELECT c.'.length; i++) await page.keyboard.press('ArrowRight')
	await page.keyboard.press('Control+Space')
	await expect(suggestions).toContainText('CustomerId')
	await page.keyboard.press('Escape')
	await page.keyboard.type('CustomerId')
	// Hovering a column says what it is.
	const word = await window.locator('.cm-content').evaluate(content => {
		const walker = document.createTreeWalker(content, NodeFilter.SHOW_TEXT)
		for (let node = walker.nextNode(); node; node = walker.nextNode()) {
			const at = node.textContent?.indexOf('CustomerId') ?? -1
			if (at < 0) continue
			const range = document.createRange()
			range.setStart(node, at + 2)
			range.setEnd(node, at + 3)
			const r = range.getBoundingClientRect()
			return { x: r.x + r.width / 2, y: r.y + r.height / 2 }
		}
		return null
	})
	expect(word).not.toBeNull()
	await page.mouse.move(word?.x ?? 0, word?.y ?? 0)
	await expect(window.locator('.cm-hover-info')).toContainText('CustomerId int NOT NULL — sales.Customer', {
		timeout: 5_000
	})
	// Signature help follows the argument being typed.
	await write(page, window, 'SELECT DATEADD(day, 1, ')
	await expect(window.locator('.cm-signature')).toContainText('DATEADD(part, number, date)')
	await expect(window.locator('.cm-signature-active')).toHaveText('date')
	await page.keyboard.press('Escape')
	// Procedures: their parameters complete after EXEC and show as parameter info.
	await write(page, window, 'EXEC sales.usp_PlaceOrder 1, ')
	await expect(window.locator('.cm-signature')).toContainText('EXEC sales.usp_PlaceOrder @CustomerId int, @Lines')
	await expect(window.locator('.cm-signature-active')).toHaveText('@Lines OrderLineList')
	await page.keyboard.press('Control+Space')
	await expect(suggestions).toContainText('@OrderId')
	await page.keyboard.press('Escape')
})

serverTest('the editor keys of SSMS, and Format', async ({ page, name, tree }) => {
	const window = await newQuery(page, tree)
	const reopened = window.locator('.cm-content')
	await write(page, window, 'SELECT TOP (5) name FROM sys.objects;')
	await page.keyboard.press('Escape')
	await reopened.click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('ControlOrMeta+k')
	await page.keyboard.press('ControlOrMeta+c')
	await expect(reopened).toContainText('-- SELECT TOP')
	await page.keyboard.press('ControlOrMeta+k')
	await page.keyboard.press('ControlOrMeta+u')
	await expect(reopened).not.toContainText('-- SELECT')
	await page.keyboard.press('ControlOrMeta+Shift+l')
	await expect(reopened).toContainText('select top')
	await page.keyboard.press('ControlOrMeta+f')
	await expect(window.locator('.cm-search')).toBeVisible()

	// Format: keywords upper case, one clause per line.
	await page.keyboard.press('Escape')
	await write(page, window, 'select name from sys.objects where type = 1')
	await window.getByRole('button', { name: 'Format' }).click()
	await expect(reopened).toContainText('SELECT name')
	// Three clauses plus the final empty line (the formatter ends with a newline).
	await expect(reopened.locator('.cm-line')).toHaveCount(4)
})

serverTest('query options go with the window', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(page, window, 'SELECT 1 AS x;')
	await menu(page, 'Query', 'Query options…')
	const options = page.getByRole('dialog', { name: 'Query Options' })
	await options.getByLabel('SET NOCOUNT').check()
	await options.getByRole('button', { name: 'OK' }).click()
	await expect(options).toBeHidden()
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query executed successfully')
	await window.getByRole('tab', { name: 'Messages' }).click()
	await expect(window.getByRole('tabpanel', { name: 'Messages' })).not.toContainText('affected')
})

serverTest('mistakes are marked while typing and by Parse', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	// Squiggles: an unclosed comment at once (quotes and brackets are closed while typing); Parse checks the syntax on the server without running anything.
	await write(page, window, 'SELECT 1 /* not closed')
	await expect(window.locator('.cm-lintRange-error')).toHaveCount(1, { timeout: 5_000 })
	await write(page, window, 'SELECT 1;\nSELEC 2;')
	await expect(window.locator('.cm-lintRange-error')).toHaveCount(0)
	await window.getByRole('button', { name: /Parse/ }).click()
	await expect(window.getByRole('status')).toContainText('Parse found errors')
	await expect(window.locator('.cm-lintRange-error')).toHaveCount(1)
	await window.getByRole('tab', { name: 'Messages' }).click()
	await expect(window.getByRole('tabpanel', { name: 'Messages' })).toContainText('Line 2')
})

serverTest('SQLCMD mode', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	// SQLCMD mode: :setvar and $(var); commands that reach outside the window are refused.
	await menu(page, 'Query', 'SQLCMD mode')
	await write(page, window, ":setvar who world\nPRINT 'hello $(who) in $(SQLCMDDBNAME)';")
	await window.getByRole('button', { name: /Execute/ }).click()
	await window.getByRole('tab', { name: 'Messages' }).click()
	await expect(window.getByRole('tabpanel', { name: 'Messages' })).toContainText('hello world in SsmwFixtures')
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await write(page, window, ':r other.sql')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('tabpanel', { name: 'Messages' })).toContainText("isn't available")
	await window.getByRole('button', { name: 'SQLCMD mode' }).click()
})

serverTest('Select Top 1000 Rows and Edit Top 200 Rows', async ({ page, tree }) => {
	await openTables(tree)
	// Right-click a table: Select Top 1000 Rows opens a window and runs it.
	await tree.getByRole('button', { name: /sales\.Customer/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Select Top 1000 Rows' }).click()
	const top = queryWindow(page)
	await expect(top.locator('.cm-content')).toContainText('SELECT TOP (1000) [CustomerId]')
	await expect(top.getByRole('status')).toContainText('Query executed successfully', { timeout: 20_000 })
	await expect(top.locator('.vgrid')).toHaveAttribute('aria-rowcount', '4')

	// Edit Top 200 Rows (lazy chunk): edit a cell, see the pending change and its script — nothing is saved.
	await tree.getByRole('button', { name: /sales\.Customer/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Edit Top 200 Rows' }).click()
	const editor = page.getByRole('region', { name: 'Edit rows' })
	const grid = editor.getByRole('table', { name: 'Rows' })
	await expect(grid.locator('tbody tr')).toHaveCount(3, { timeout: 20_000 })
	await expect(grid.locator('thead')).toContainText('CustomerId')
	await grid.locator('tbody tr').first().locator('td').nth(1).click()
	await editor.getByLabel('Cell value').fill('Edited in e2e')
	await editor.getByLabel('Cell value').press('Enter')
	await expect(editor.getByText('1 row changed, not saved yet')).toBeVisible()
	await expect(editor.getByLabel('Cell value')).toHaveCount(0)
	await editor.getByRole('button', { name: 'See the script' }).click()
	const editScript = queryWindow(page).locator('.cm-content')
	await expect(editScript).toContainText(
		"UPDATE [sales].[Customer] SET [Name] = N'Edited in e2e' WHERE [CustomerId] = "
	)
	await closeTab(page)
	await page.getByRole('tab', { name: /^Edit · sales\.Customer/ }).click()
	await editor.getByRole('button', { name: 'Refresh' }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Discard changes' }).click()
	await expect(editor.getByText('not saved yet')).toHaveCount(0)
	await closeTab(page)
})

serverTest('Script as', async ({ page, tree }) => {
	await openTables(tree)
	// Script Table as DROP and CREATE: columns, constraints and indexes from the catalog.
	await tree.getByRole('button', { name: /sales\.Customer/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Script as', exact: true }).click()
	await page.getByRole('menuitem', { name: 'Script as DROP and CREATE' }).click()
	const tableScript = queryWindow(page).locator('.cm-content')
	await expect(tableScript).toContainText('DROP TABLE IF EXISTS [sales].[Customer];')
	await expect(tableScript).toContainText('CREATE TABLE [sales].[Customer] (')
	await expect(tableScript).toContainText('CONSTRAINT [PK_Customer] PRIMARY KEY CLUSTERED ([CustomerId] ASC)')

	// Script as ALTER for a stored procedure: the stored definition with ALTER, not run.
	await tree
		.getByRole('button', { name: /Programmability$/ })
		.first()
		.click()
	await tree
		.getByRole('button', { name: /Stored Procedures$/ })
		.first()
		.click()
	await tree.getByRole('button', { name: /dbo\.usp_Messages/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Script as', exact: true }).click()
	await page.getByRole('menuitem', { name: 'Script as ALTER' }).click()
	const altered = queryWindow(page)
	await expect(altered.locator('.cm-content')).toContainText('USE [SsmwFixtures]')
	await expect(altered.locator('.cm-content')).toContainText(/ALTER PROC/i)
	await expect(altered.getByRole('status')).toContainText('Ready')
})

test('a template opens in a query window and Ctrl+Shift+M fills in its parameters', async ({ page }) => {
	await signIn(page)
	await connectServer(page, `Browse ${Date.now()}`)
	await menu(page, 'Tools', 'Template Browser')
	const browser = page.getByRole('region', { name: 'Template Browser' })
	await browser.getByLabel('Filter templates').fill('table create')
	const row = browser.locator('tr', { hasText: 'Create Table' }).first()
	await row.getByRole('button', { name: 'Open' }).click()
	const window = page.locator('.query-window').last()
	await expect(window.locator('.cm-content')).toContainText('<table_name, sysname, Orders>', { timeout: 20_000 })
	await window.locator('.cm-content').click()
	await page.keyboard.press('Control+Shift+KeyM')
	const dialog = page.getByRole('dialog', { name: 'Specify Values for Template Parameters' })
	await expect(dialog.getByLabel('Value of schema_name')).toHaveValue('dbo')
	await dialog.getByLabel('Value of table_name').fill('Invoices')
	await dialog.getByRole('button', { name: 'OK' }).click()
	await expect(dialog).toHaveCount(0)
	await expect(window.locator('.cm-content')).toContainText('CREATE TABLE [dbo].[Invoices] (')
	await expect(window.locator('.cm-content')).toContainText('[PK_Invoices]')
	await expect(window.locator('.cm-content')).not.toContainText('<table_name')
	// Snippets come with the completion list where a statement can start; Tab moves between their fields. Again if the
	// database's objects arrived meanwhile (the list reopens).
	const suggestions = window.locator('.cm-tooltip-autocomplete')
	await expect(async () => {
		await page.keyboard.press('ControlOrMeta+a')
		await page.keyboard.press('Backspace')
		await page.keyboard.type('createta')
		await expect(suggestions.locator('[aria-selected="true"]')).toContainText('createtable', { timeout: 3_000 })
		// The list takes no key in its first moment, so that it can't surprise who is typing.
		await page.waitForTimeout(150)
		await page.keyboard.press('Enter')
		await expect(window.locator('.cm-content')).toContainText('CREATE TABLE schema.table (', { timeout: 1_000 })
	}).toPass({ timeout: 20_000 })
	await page.keyboard.type('sales')
	await expect(window.locator('.cm-content')).toContainText('CREATE TABLE sales.table (')
	// SQLCMD mode shades its directive lines and marks variables.
	await page.keyboard.press('Escape')
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.type(':setvar Who world')
	await page.keyboard.press('Escape')
	await page.keyboard.press('Enter')
	await page.keyboard.type("SELECT N'$(Who)';")
	await page.keyboard.press('Escape')
	await expect(window.locator('.cm-sqlcmd-directive')).toHaveCount(0)
	await menu(page, 'Query', 'SQLCMD mode')
	await expect(window.locator('.cm-sqlcmd-directive')).toHaveCount(1)
	await expect(window.locator('.cm-sqlcmd-variable')).toHaveText('$(Who)')
	// On, it is a chip in the toolbar that turns it off.
	await window.getByRole('button', { name: 'SQLCMD mode' }).click()
	await expect(window.locator('.cm-sqlcmd-variable')).toHaveCount(0)
})

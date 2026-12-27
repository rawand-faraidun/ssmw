import { readFileSync } from 'node:fs'
import { expect, type Page } from '@playwright/test'
import { closeTab, contextMenu, openDatabase, queryWindow, serverTest, write } from './helpers'

const pageForm = (page: Page, name: string) => page.locator('.tab-panel:not([hidden])').getByRole('form', { name })

serverTest('scripts of a database: a window, a file with rows, a file for each object', async ({ page, tree }) => {
	await openDatabase(tree)
	await contextMenu(page, tree.getByRole('button', { name: /SsmwFixtures/ }), 'Generate Scripts…')
	const form = pageForm(page, 'Generate Scripts')
	const kind = (name: RegExp) => form.getByRole('checkbox', { name })

	// Everything is ticked; one table is what is wanted.
	await expect(form.getByRole('button', { name: 'Generate' })).toBeEnabled({ timeout: 20_000 })
	const all = form.getByRole('checkbox', { name: 'All that match' })
	await expect(all).toBeChecked()
	await all.uncheck()
	await expect(form.getByRole('button', { name: 'Generate' })).toBeDisabled()
	await form.getByLabel('Filter by name').fill('sales.Customer')
	await form.getByRole('checkbox', { name: 'Script sales.Customer', exact: true }).check()
	await expect(form).toContainText('1 of ')
	await expect(kind(/^Tables/)).toHaveJSProperty('indeterminate', true)
	await form.getByRole('button', { name: 'Generate' }).click()
	const window = queryWindow(page)
	await expect(window.locator('.cm-content')).toContainText('CREATE TABLE [sales].[Customer]', { timeout: 20_000 })

	// The same with its rows, as a file.
	await page.getByRole('tab', { name: /^Generate Scripts/ }).click()
	await expect(form.getByText('Objects scripted: 1.')).toBeVisible()
	await form.getByRole('radio', { name: 'Structure and rows' }).check()
	await form.getByRole('radio', { name: 'One file' }).check()
	let saved = page.waitForEvent('download')
	await form.getByRole('button', { name: 'Generate' }).click()
	const file = await saved
	expect(file.suggestedFilename()).toBe('SsmwFixtures.sql')
	const text = readFileSync(await file.path(), 'utf8')
	expect(text).toMatch(/^\ufeffUSE \[SsmwFixtures\];\nGO\n/)
	expect(text).toMatch(/CREATE TABLE \[sales\]\.\[Customer\][\s\S]*INSERT \[sales\]\.\[Customer\]/)

	// A file for each object, in a zip.
	await kind(/^Views/).check()
	await form.getByRole('radio', { name: 'A file for each object (.zip)' }).check()
	saved = page.waitForEvent('download')
	await form.getByRole('button', { name: 'Generate' }).click()
	const zip = await saved
	expect(zip.suggestedFilename()).toBe('SsmwFixtures.zip')
	const bytes = readFileSync(await zip.path())
	expect(bytes.subarray(0, 4).toString('latin1')).toBe('PK\x03\x04')
	for (const name of ['sales.Customer.Table.sql', 'sales.Customer.Rows.sql', '.View.sql'])
		expect(bytes.includes(name), name).toBe(true)
})

serverTest('a diagram: tables with their keys, moved, chosen, kept and saved', async ({ page, tree }) => {
	const open = async () => {
		await contextMenu(page, tree.getByRole('button', { name: /SsmwFixtures/ }), 'Database Diagram')
		return page.locator('.tab-panel:not([hidden])').getByRole('region', { name: 'Database Diagram' })
	}
	await openDatabase(tree)
	const diagram = await open()
	const table = (name: string) => diagram.getByRole('button', { name, exact: true })
	await expect(table('sales.Order')).toBeVisible({ timeout: 20_000 })
	await expect(table('sales.Order')).toContainText('CustomerId')
	// An order points at its customer.
	const lines = diagram.locator('.diagram-line')
	await expect(lines.filter({ hasText: 'FK_Order_Customer' })).toHaveCount(1)

	// Moved with the keyboard, and it stays there.
	const place = () => table('sales.Order').getAttribute('transform')
	const before = await place()
	await table('sales.Order').focus()
	await page.keyboard.press('ArrowDown')
	const after = await place()
	expect(after).not.toBe(before)
	await expect(diagram.locator('.diagram-line.is-active').first()).toBeAttached()

	// Only one, then those beside it.
	await diagram.getByRole('checkbox', { name: 'All that match' }).uncheck()
	await expect(diagram.getByText('Tick the tables to show.')).toBeVisible()
	await diagram.getByRole('checkbox', { name: 'sales.Order', exact: true }).check()
	await expect(diagram.locator('.diagram-table')).toHaveCount(1)
	await table('sales.Order').focus()
	await diagram.getByRole('button', { name: 'Add its neighbours' }).click()
	await expect(table('sales.Customer')).toBeVisible()
	const shown = await diagram.locator('.diagram-table').count()
	const kept = await place()

	for (const [button, file, start] of [
		['SVG', 'SsmwFixtures.svg', '<svg'],
		['PNG', 'SsmwFixtures.png', '\x89PNG']
	] as const) {
		const saved = page.waitForEvent('download')
		await diagram.getByRole('button', { name: button }).click()
		const picture = await saved
		expect(picture.suggestedFilename()).toBe(file)
		expect(
			readFileSync(await picture.path())
				.toString('latin1')
				.startsWith(start)
		).toBe(true)
	}

	await closeTab(page)
	await open()
	await expect(diagram.locator('.diagram-table')).toHaveCount(shown)
	expect(await place()).toBe(kept)
	await table('sales.Order').press('Enter')
	await expect(page.locator('.tab.is-active')).toContainText('Design · sales.Order')
})

serverTest('a file into a new table, then into it again, and its rows out of it', async ({ page, tree }) => {
	const table = `E2EImport${Date.now()}`
	await openDatabase(tree)
	const database = tree.getByRole('button', { name: /SsmwFixtures/ })
	await contextMenu(page, database, 'Import Data…')
	let form = pageForm(page, 'Import Data')
	const choose = (name: string, text: string | Buffer) =>
		form.locator('input[type=file]').setInputFiles({ name, mimeType: 'text/plain', buffer: Buffer.from(text) })
	const status = form.locator('.page-status')

	// Semicolons, dates with the day first, decimals with a comma: found, but nobody can tell the dates.
	await choose(
		`${table}.csv`,
		'\ufeffId;Name;Price;Day;Note\r\n1;"Tea; green";1.234,50;1/2/2026;NULL\r\n2;گۆڤار;2,5;11/12/2026;"two\r\nlines"\r\n'
	)
	await expect(form.getByText('Rows: 2, columns: 5')).toBeVisible()
	await expect(form.getByLabel('Table name')).toHaveValue(table)
	await expect(form.getByLabel('Type of Id')).toHaveValue('int')
	await expect(form.getByLabel('Type of Price')).toHaveValue('decimal(18, 2)')
	await expect(form.getByLabel('Type of Day')).toHaveValue('date')
	await expect(form.locator('.warning')).toContainText('The dates in Day')
	await form.getByRole('combobox', { name: /^Dates are written/ }).selectOption('Month, day, year')
	await expect(form.locator('.warning')).toHaveCount(0)
	await form.getByRole('checkbox', { name: 'Id can be NULL' }).uncheck()
	await form.getByLabel('Type of Note').fill('nvarchar(12)')
	await form.getByRole('button', { name: 'Import', exact: true }).click()
	await expect(status).toContainText(`Rows imported into dbo.${table}: 2.`)

	// Into the same table, by the names. One row is wrong: nothing goes in until that is allowed.
	await choose(
		'more.json',
		JSON.stringify([
			{ id: 3, name: 'Coffee', price: 3.75, day: '2026-03-04', note: 'fits' },
			{ id: 4, name: 'Water', price: 0, day: '2026-03-05', note: 'this is too long' },
			{ id: 5, name: 'Milk', day: null }
		])
	)
	await expect(form.getByText('Rows: 3, columns: 5')).toBeVisible()
	await form.getByRole('radio', { name: 'Existing table' }).check()
	await form.getByRole('combobox', { name: /^Table/ }).selectOption(`dbo.${table}`)
	await expect(form.getByLabel('Column of the file for Price')).toHaveValue('2')
	await form.getByRole('button', { name: 'Import', exact: true }).click()
	await expect(status).toContainText('Nothing was imported')
	const refused = form.getByRole('region', { name: 'Refused rows' })
	await expect(refused.getByRole('listitem')).toHaveCount(1)
	await expect(refused).toContainText('truncated')
	let saved = page.waitForEvent('download')
	await refused.getByRole('button', { name: 'Save them as CSV' }).click()
	expect(readFileSync(await (await saved).path(), 'utf8')).toContain('this is too long')
	await form.getByLabel('Rows that may be left out').fill('1')
	await form.getByRole('button', { name: 'Import', exact: true }).click()
	await expect(status).toContainText(`Rows imported into dbo.${table}: 2.`)
	await closeTab(page)

	// Out again.
	await tree
		.getByRole('button', { name: /Tables$/ })
		.first()
		.click()
	const node = tree.getByRole('button', { name: new RegExp(`dbo\\.${table}`) })
	await contextMenu(page, node, 'Export Data…')
	form = pageForm(page, 'Export Data')
	const out = async (format: string) => {
		await form.getByRole('radio', { name: format }).check()
		saved = page.waitForEvent('download')
		await form.getByRole('button', { name: 'Export', exact: true }).click()
		const file = await saved
		await expect(form.locator('.page-status')).toContainText(': 4.')
		expect(file.suggestedFilename()).toContain(table)
		return readFileSync(await file.path())
	}
	expect((await out('CSV')).toString()).toBe(
		'\ufeffId,Name,Price,Day,Note\r\n1,Tea; green,1234.50,2026-01-02,NULL\r\n2,گۆڤار,2.50,2026-11-12,"two\r\nlines"\r\n' +
			'3,Coffee,3.75,2026-03-04,fits\r\n5,Milk,NULL,NULL,NULL\r\n'
	)
	expect(JSON.parse((await out('JSON')).toString())[2]).toEqual({
		Id: 3,
		Name: 'Coffee',
		Price: '3.75',
		Day: '2026-03-04',
		Note: 'fits'
	})
	expect((await out('INSERT script')).toString()).toContain(`INSERT [dbo].[${table}]`)
	const workbook = await out('Excel')
	await closeTab(page)

	// The workbook in place of the rows that are there.
	await contextMenu(page, node, 'Import Data…')
	form = pageForm(page, 'Import Data')
	await choose('rows.xlsx', workbook)
	await expect(form.getByText('Rows: 4, columns: 5')).toBeVisible()
	await expect(form.getByLabel('Column of the file for Note')).toHaveValue('4')
	await form.getByRole('checkbox', { name: 'Delete the rows that are there first' }).check()
	await form.getByRole('button', { name: 'Import', exact: true }).click()
	const question = page.getByRole('alertdialog')
	await expect(question).toContainText('Delete all rows of')
	await question.getByRole('button', { name: 'Import' }).click()
	await expect(status).toContainText(`Rows imported into dbo.${table}: 4.`)
	await page.getByRole('button', { name: 'New Query' }).click()
	const window = queryWindow(page)
	await expect(window.getByRole('status')).toContainText('Ready', { timeout: 20_000 })
	await write(page, window, `DROP TABLE SsmwFixtures.dbo.[${table}]`)
	await page.keyboard.press('Escape')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query executed successfully')
})

serverTest('two databases side by side: structure and rows, made the same by the scripts', async ({ page, tree }) => {
	const stamp = Date.now()
	const [source, target] = [`SsmwCompareA${stamp}`, `SsmwCompareB${stamp}`]
	const window = queryWindow(page)
	const run = async (text?: string) => {
		await expect(window.getByRole('status')).toContainText(/Ready|Query executed/, { timeout: 20_000 })
		if (text) {
			await write(page, window, text)
			await page.keyboard.press('Escape')
		}
		await window.getByRole('button', { name: /Execute/ }).click()
		await expect(window.getByRole('status')).toContainText('Query executed successfully', { timeout: 60_000 })
	}
	const table = (columns: string) =>
		`CREATE TABLE dbo.Item (Id int NOT NULL CONSTRAINT PK_Item PRIMARY KEY, ${columns});`
	await page.getByRole('button', { name: 'New Query' }).click()
	await run(`CREATE DATABASE [${source}];
GO
CREATE DATABASE [${target}];
GO
USE [${source}];
GO
${table('Name nvarchar(50) NOT NULL, Price decimal(9, 2) NULL')}
INSERT dbo.Item VALUES (1, N'Tea', 2.5), (2, N'Coffee', 3), (3, N'Milk', NULL);
GO
CREATE VIEW dbo.Names AS SELECT Name FROM dbo.Item WHERE Price > 1;
GO
CREATE VIEW dbo.Spaces AS SELECT 1 AS One;
GO
USE [${target}];
GO
${table('Name nvarchar(20) NOT NULL')}
CREATE TABLE dbo.Old (Id int);
INSERT dbo.Item VALUES (1, N'Tea'), (2, N'coffee'), (9, N'Gone');
GO
CREATE VIEW dbo.Names AS SELECT Name FROM dbo.Item;
GO
CREATE   VIEW dbo.Spaces AS -- the same
SELECT 1 AS One;
GO
USE master;`)
	await closeTab(page)
	await tree
		.getByRole('button', { name: /^Databases/ })
		.first()
		.click()
	await contextMenu(page, tree.getByRole('button', { name: new RegExp(source) }), 'Compare…')
	const form = pageForm(page, 'Compare')
	const status = form.locator('.page-status')
	const compare = form.getByRole('button', { name: 'Compare', exact: true })
	const other = form.getByRole('group', { name: 'Target', exact: true })
	await expect(compare).toBeDisabled()
	await other.getByLabel('Database').selectOption(target)
	await compare.click()

	// The view that differs in spaces only isn't in the list; what only the target has isn't ticked.
	const list = form.getByRole('group', { name: 'Differences' })
	await expect(list).toContainText('3 of 4 objects differ', { timeout: 20_000 })
	await expect(list.getByRole('row', { name: /dbo\.Old/ })).toContainText('Only in the target')
	await expect(list.getByRole('checkbox', { name: 'dbo.Old into the script' })).not.toBeChecked()
	await expect(list.getByRole('checkbox', { name: 'dbo.Item into the script' })).toBeChecked()
	await list.getByRole('button', { name: 'dbo.Names' }).click()
	const beside = form.getByRole('region', { name: 'Definitions of dbo.Names' })
	await expect(beside.locator('ins').last()).toContainText('WHERE Price > 1')
	await expect(beside.locator('del').last()).not.toContainText('WHERE')
	await form.getByRole('checkbox', { name: 'Spaces and comments in code' }).uncheck()
	await expect(list).toContainText('4 of 4 objects differ')
	await form.getByRole('checkbox', { name: 'Spaces and comments in code' }).check()
	await expect(list).toContainText('3 of 4 objects differ')
	await form.getByRole('button', { name: 'Script', exact: true }).click()
	await expect(window.locator('.cm-content')).toContainText(`USE [${target}]`, { timeout: 20_000 })
	await run()

	// Only the table that was left is still there.
	const back = () => page.getByRole('tab', { name: /^Compare/ }).click()
	await back()
	await compare.click()
	await expect(list).toContainText('1 of 4 objects differ', { timeout: 20_000 })

	// The rows.
	await form.getByRole('radio', { name: 'Rows', exact: true }).check()
	const tables = form.getByRole('group', { name: 'Tables' })
	const item = tables.getByRole('row', { name: /dbo\.Item/ })
	await expect(item).toBeVisible({ timeout: 20_000 })
	await compare.click()
	await expect(item).toContainText('Different: 2 · Only in the source: 1 · Only in the target: 1')
	await item.getByRole('button', { name: 'Show the rows of dbo.Item' }).click()
	const rows = form.getByRole('region', { name: 'Rows that differ' }).last()
	await expect(rows.getByRole('row')).toHaveCount(5)
	await expect(rows.getByRole('row').filter({ hasText: 'Coffee' }).locator('del').first()).toHaveText('coffee')
	await form.getByRole('checkbox', { name: 'Delete rows only the target has' }).check()
	await form.getByRole('button', { name: 'Script', exact: true }).click()
	await expect(window.locator('.cm-content')).toContainText('BEGIN TRANSACTION', { timeout: 20_000 })
	await run()
	await back()
	await compare.click()
	await expect(status).toContainText('Tables compared: 1, with different rows: 0.', { timeout: 20_000 })
	await expect(item).toContainText('The same')

	await page.getByRole('button', { name: 'New Query' }).click()
	await run(`USE master;
ALTER DATABASE [${source}] SET SINGLE_USER WITH ROLLBACK IMMEDIATE;
DROP DATABASE [${source}];
ALTER DATABASE [${target}] SET SINGLE_USER WITH ROLLBACK IMMEDIATE;
DROP DATABASE [${target}];`)
})

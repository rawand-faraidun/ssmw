import { readFileSync } from 'node:fs'
import { expect, test } from '@playwright/test'
import {
	closeTab,
	connectServer,
	contextMenu,
	deleteServer,
	goToServers,
	inApp,
	menu,
	newQuery,
	newServer,
	openFiles,
	queryWindow,
	serverCard,
	serverTest,
	signIn,
	write
} from './helpers'

serverTest('a query window follows the database, and offers other connections', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await expect(window.getByLabel('Database')).toHaveValue('SsmwFixtures')
	// Change Connection (Ctrl+Alt+C) offers the other open servers: none yet.
	await page.keyboard.press('Control+Alt+KeyC')
	const repoint = page.getByRole('dialog', { name: 'Change connection' })
	await expect(repoint).toContainText('No other server is connected')
	await page.keyboard.press('Escape')
	await expect(repoint).toHaveCount(0)
	// The database dropdown switches with USE, like SSMS.
	await window.getByLabel('Database').focus()
	await expect(window.getByLabel('Database').locator('option[value="master"]')).toHaveCount(1)
	await window.getByLabel('Database').selectOption('master')
	await expect(window.getByLabel('Database')).toHaveValue('master')
	await window.getByLabel('Database').selectOption('SsmwFixtures')
	await expect(window.getByLabel('Database')).toHaveValue('SsmwFixtures')
})

serverTest('a script runs: grid, NULL, messages, CSV', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(page, window, "SELECT 42 AS answer, NULL AS nothing;\nPRINT 'hello';")
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.locator('.vgrid')).toContainText('answer')
	await expect(window.locator('.vgrid-cell.num')).toHaveText('42')
	await expect(window.locator('.vgrid-cell.null')).toHaveText('NULL')
	const saved = page.waitForEvent('download')
	await window.getByRole('button', { name: 'Save as' }).click()
	await page.getByRole('menuitem', { name: /CSV/ }).first().click()
	const csv = await saved
	expect(csv.suggestedFilename()).toBe('results-1.csv')
	expect(readFileSync(await csv.path(), 'utf8')).toBe('\ufeffanswer,nothing\r\n42,NULL\r\n')
	await expect(window.getByRole('status')).toContainText('Query executed successfully')
	await window.getByRole('tab', { name: 'Messages' }).click()
	await expect(window.getByRole('tabpanel', { name: 'Messages' })).toContainText('hello')
})

serverTest('values typed over in a result are saved, reverted one by one, and not lost', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(page, window, 'SELECT CustomerId, Name FROM sales.Customer ORDER BY CustomerId;')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status').first()).toContainText('Query executed successfully')
	const names = window.locator('.vgrid-row .vgrid-cell:nth-child(3)')
	const before = await names.first().textContent()
	for (const [row, name] of ['=typed(1)', 'typed 2'].entries()) {
		await names.nth(row).dblclick()
		await window.getByLabel('Value of Name').fill(name)
		await window.getByLabel('Value of Name').press('Enter')
	}
	await expect(window.locator('.vgrid')).toContainText('2 values changed, not saved yet')
	const saved = page.waitForEvent('download')
	await window.getByRole('button', { name: 'Save as' }).click()
	await page.getByRole('menuitem', { name: /CSV/ }).first().click()
	const csv = readFileSync(await (await saved).path(), 'utf8')
	expect(csv).toContain(",'=typed(1)\r\n")
	expect(csv).toContain(',typed 2\r\n')

	await names.first().click()
	await names.first().click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Revert the changed values' }).click()
	await expect(names.first()).toHaveText(before)
	await expect(window.locator('.vgrid')).toContainText('1 value changed, not saved yet')

	await closeTab(page)
	const question = page.getByRole('alertdialog')
	await expect(question).toContainText('1 changed value in the results was not applied')
	await question.getByRole('button', { name: 'Cancel' }).click()
	await expect(names.nth(1)).toHaveText('typed 2')
	await closeTab(page)
	await question.getByRole('button', { name: 'Close window' }).click()
	await expect(names).toHaveCount(0)
})

serverTest('a .sql file is opened and saved again as it was written', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	const bytes = Buffer.from("\uFEFFSELECT 'from file' AS src;\r\nGO\r\n")
	await openFiles(page, { name: 'hello.sql', mimeType: 'text/plain', buffer: bytes })
	await expect(page.getByRole('tab', { name: /^hello\.sql/ })).toBeVisible()
	await expect(window.locator('.cm-content')).toContainText('from file')
	const savedSql = page.waitForEvent('download')
	// The app would write to the same file; a browser downloads it again.
	await menu(page, 'File', inApp ? 'Save as…' : /^Save$/)
	const saved = await savedSql
	expect(saved.suggestedFilename()).toBe('hello.sql')
	expect(readFileSync(await saved.path()).toString()).toBe(bytes.toString())
})

serverTest('files open beside a script that is there already', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(page, window, 'SELECT 1 AS mine')
	const mine = (await page.locator('.tab.is-active .tab-name').textContent())?.trim()
	const sql = (name: string, text: string) => ({ name, mimeType: 'text/plain', buffer: Buffer.from(text) })
	await openFiles(page, sql('one.sql', 'SELECT 1 AS one'), sql('two.sql', 'SELECT 2 AS two'))
	const tab = (name: string) => page.getByRole('tab', { name: new RegExp(`^${name}`) })
	await expect(tab('two.sql')).toHaveAttribute('aria-selected', 'true')
	await expect(queryWindow(page).locator('.cm-content')).toContainText('AS two')
	await tab('one.sql').click()
	await expect(queryWindow(page).locator('.cm-content')).toContainText('AS one')
	await tab(mine).click()
	await expect(window.locator('.cm-content')).toContainText('AS mine')
})

test('a file opened before a server waits for one', async ({ page }) => {
	await signIn(page)
	await openFiles(page, { name: 'later.sql', mimeType: 'text/plain', buffer: Buffer.from('SELECT 3 AS later') })
	const note = page.getByText('later.sql opens in the server you open next.')
	await expect(note).toBeVisible()
	await connectServer(page, `E2E ${Date.now()}`)
	await expect(queryWindow(page).locator('.cm-content')).toContainText('AS later')
	await expect(page.getByRole('tab', { name: /^later\.sql/ })).toHaveAttribute('aria-selected', 'true')
	await goToServers(page)
	await expect(note).toBeHidden()
})

serverTest('an xml cell opens indented', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(page, window, "SELECT CAST(N'<a><b>1</b></a>' AS xml) AS doc;")
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query executed successfully')
	await window.getByRole('gridcell', { name: '<a><b>1</b></a>' }).dblclick()
	const cell = page.getByRole('dialog', { name: 'Cell value' })
	await expect(cell.locator('pre')).toHaveText('<a>\n  <b>1</b>\n</a>')
	await cell.getByRole('button', { name: 'Formatted' }).click()
	await expect(cell.locator('pre')).toHaveText('<a><b>1</b></a>')
	await cell.getByRole('button', { name: 'Close' }).click()
	await expect(cell).toBeHidden()
})

serverTest('spatial values are drawn', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(
		page,
		window,
		"SELECT name, shape FROM (VALUES (N'square', geometry::STGeomFromText('POLYGON((0 0, 4 0, 4 4, 0 4, 0 0), (1 1, 2 1, 2 2, 1 1))', 0)), (N'line', geometry::STGeomFromText('LINESTRING(5 5, 6 6, 7 5)', 0)), (N'dot', geometry::Point(8, 8, 0))) AS t(name, shape); SELECT geography::Point(47.65, -122.35, 4326) AS place;"
	)
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query executed successfully')
	await window.getByRole('tab', { name: 'Spatial results' }).click()
	const spatial = window.getByRole('tabpanel', { name: 'Spatial results' })
	await expect(spatial.locator('.spatial-shape')).toHaveCount(3)
	await expect(spatial).not.toContainText("couldn't be read")
	await spatial.getByLabel('Column').selectOption('Result 2 · place')
	await expect(spatial.locator('.spatial-shape circle')).toHaveCount(1)
	await window.getByRole('tab', { name: 'Results', exact: true }).click()
})

serverTest('an error leads to its line; results as text, to a file and in the clipboard', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(page, window, 'SELECT 1 AS one;\nSELECT 1/0 AS boom;')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query completed with errors')
	await expect(window.locator('.message-error')).toContainText('Msg 8134, Level 16, State 1, Line 2')
	await window.getByRole('button', { name: 'Go to line 2' }).click()
	await expect(window.locator('.cm-activeLine')).toContainText('1/0')
	// SSMS keys: Ctrl+Alt+T / Ctrl+D results to text / grid, Ctrl+R hides and shows the results, Ctrl+F5 parses.
	await page.keyboard.press('Control+Alt+KeyT')
	await window.getByRole('tab', { name: 'Results' }).click()
	await expect(window.locator('.results-text')).toContainText('(1 row affected)')
	await page.keyboard.press('Control+d')
	await expect(window.getByRole('button', { name: 'Results to text' })).toHaveCount(0)
	// Right-click a selection: copy it as an IN list (what the copy event writes is kept by the page: the test site
	// isn't a secure context, so the clipboard API can't read it back).
	await page.evaluate(() => {
		globalThis.addEventListener('copy', e => {
			;(globalThis as unknown as { copied?: string }).copied = e.clipboardData?.getData('text/plain')
		})
	})
	await window.getByRole('gridcell', { name: '1', exact: true }).first().click()
	await window.getByRole('gridcell', { name: '1', exact: true }).first().click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Copy as IN list' }).click()
	expect(await page.evaluate(() => (globalThis as unknown as { copied?: string }).copied)).toBe('IN (1)')
	// Ctrl+Shift+F: results to file, a .csv download when the run ends.
	await page.keyboard.press('Control+Shift+KeyF')
	await expect(window.getByRole('button', { name: 'Results to file' })).toHaveAttribute('aria-pressed', 'true')
	const report = page.waitForEvent('download')
	await window.getByRole('button', { name: /Execute/ }).click()
	expect((await report).suggestedFilename()).toMatch(/\.csv$/)
	await expect(window.getByRole('tabpanel', { name: 'Messages' })).toContainText(/result sets? saved to ./)
})

serverTest('results become an Excel workbook', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(page, window, "SELECT 1 AS id, N'a<b' AS note, CAST(12.5 AS decimal(9,2)) AS price;")
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query executed successfully')
	const workbook = page.waitForEvent('download')
	await window.getByRole('button', { name: 'Save as' }).first().click()
	await page.getByRole('menuitem', { name: 'Excel workbook' }).click()
	const xlsx = await workbook
	expect(xlsx.suggestedFilename()).toBe('results-1.xlsx')
})

serverTest('client statistics, hidden results and parsing', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(page, window, 'SELECT 1 AS one;\nSELECT 1/0 AS boom;')
	// Shift+Alt+S: client statistics, one trial per run.
	await page.keyboard.press('Shift+Alt+KeyS')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query completed with errors')
	await window.getByRole('button', { name: /Execute/ }).click()
	const stats = window.getByRole('tabpanel', { name: 'Client statistics' })
	// A run that ends with an error brings Messages to the front.
	await expect(async () => {
		await window.getByRole('tab', { name: 'Client statistics' }).click()
		await expect(stats.getByRole('columnheader', { name: /^Trial 2/ })).toBeVisible({ timeout: 500 })
	}).toPass({ timeout: 10_000 })
	await expect(stats.getByRole('row', { name: /Result sets/ })).toContainText('2')
	await page.keyboard.press('Shift+Alt+KeyS')
	await page.keyboard.press('Control+r')
	await expect(window.locator('.query-output')).toBeHidden()
	await page.keyboard.press('Control+r')
	await expect(window.locator('.query-output')).toBeVisible()
	await page.keyboard.press('Control+F5')
	await expect(window.getByRole('status')).toContainText('Parse completed successfully')
})

serverTest('bookmarks, a split editor and sp_help', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(page, window, 'SELECT 1 AS one;\nSELECT 1/0 AS boom;')
	await page.keyboard.press('Escape')
	// Bookmarks: Ctrl+K Ctrl+K marks the line, F2 jumps back to it, Ctrl+K Ctrl+L clears them.
	await window.locator('.cm-content').click()
	await page.keyboard.press('ControlOrMeta+Home')
	await page.keyboard.press('ControlOrMeta+k')
	await page.keyboard.press('ControlOrMeta+k')
	await expect(window.locator('.cm-bookmark')).toHaveCount(1)
	await page.keyboard.press('ControlOrMeta+End')
	await page.keyboard.press('F2')
	await expect(window.locator('.cm-activeLine')).toContainText('SELECT 1 AS one')
	await page.keyboard.press('ControlOrMeta+k')
	await page.keyboard.press('ControlOrMeta+l')
	await expect(window.locator('.cm-bookmark')).toHaveCount(0)
	await expect(window.getByRole('status')).not.toContainText('Executing')
	// Split: two panes on the same text; what is typed in one shows in the other.
	await menu(page, 'View', 'Split editor')
	await expect(window.locator('.cm-editor')).toHaveCount(2)
	await window.locator('.cm-content').first().click()
	await page.keyboard.press('ControlOrMeta+End')
	await page.keyboard.type('\n-- split')
	await expect(window.locator('.cm-content').nth(1)).toContainText('-- split')
	await window.getByRole('button', { name: 'Split', exact: true }).click()
	await expect(window.locator('.cm-editor')).toHaveCount(1)
	// Alt+F1: sp_help on the selected name.
	await write(page, window, 'sales.Customer')
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Alt+F1')
	await expect(window.getByRole('status')).toContainText('Query executed successfully')
	await expect(window.locator('.vgrid').first()).toContainText('Customer')
})

serverTest('many rows stay fast and sort', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await window.locator('.cm-content').click()
	// Delete first: typing over a selection makes Chrome try an inline-styled span (CSP blocks it; harmless).
	await write(
		page,
		window,
		'SELECT TOP (50000) ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) AS n FROM sys.all_objects a CROSS JOIN sys.all_objects b;'
	)
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query executed successfully', { timeout: 30_000 })
	await expect(window.getByRole('grid')).toHaveAttribute('aria-rowcount', '50001')
	expect(await window.locator('.vgrid-row').count()).toBeLessThan(200)
	await window.getByRole('button', { name: 'Sort by n' }).click()
	await window.getByRole('button', { name: 'Sort by n' }).click()
	await expect(window.locator('.vgrid-row').first().locator('.vgrid-cell')).toHaveText('50000')
})

serverTest('a million rows, down to the last one', async ({ page, tree }) => {
	test.setTimeout(180_000)
	const window = await newQuery(page, tree)
	await menu(page, 'Query', 'Query options…')
	const options = page.getByRole('dialog', { name: 'Query Options' })
	await options.getByLabel(/^Rows kept per result set/).fill('2000000')
	await options.getByRole('button', { name: 'OK' }).click()
	await write(
		page,
		window,
		'SELECT TOP (1000000) ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) AS n, a.name FROM sys.all_objects a CROSS JOIN sys.all_columns b;'
	)
	const started = Date.now()
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query executed successfully', { timeout: 120_000 })
	expect(Date.now() - started).toBeLessThan(60_000)
	const grid = window.getByRole('grid')
	await expect(grid).toHaveAttribute('aria-rowcount', '1000001')
	const numbers = grid.locator('.vgrid-row .vgrid-cell.num')
	await numbers.first().click()
	await page.keyboard.press('ControlOrMeta+End')
	await expect(numbers.last()).toHaveText('1000000')
	await page.keyboard.press('ControlOrMeta+Home')
	await expect(numbers.first()).toHaveText('1')
	// The scroll bar reaches every row, though the page is no taller than browsers can draw.
	const ends = await grid.evaluate(element => {
		const all = [element, ...element.querySelectorAll('*')]
		const bar = all.find(e => e.scrollHeight > 1_000_000 && e.clientHeight < 10_000)
		if (bar) bar.scrollTop = bar.scrollHeight
		return bar?.scrollHeight ?? 0
	})
	expect(ends).toBeGreaterThan(1_000_000)
	expect(ends).toBeLessThan(16_000_000)
	await expect(numbers.last()).toHaveText('1000000')
	expect(await grid.locator('.vgrid-row').count()).toBeLessThan(200)
})

serverTest('closing a window with an open transaction asks first', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(page, window, 'BEGIN TRAN;')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('1 open transaction')
	const closeTab = page.locator('.tab.is-active .tab-close')
	// The question is part of the page: the safe button has focus, Escape cancels and gives focus back.
	const ask = page.getByRole('alertdialog')
	await closeTab.click()
	await expect(ask).toContainText('1 open transaction')
	await expect(ask.getByRole('button', { name: 'Cancel' })).toBeFocused()
	await page.keyboard.press('Tab')
	await expect(ask.getByRole('button', { name: 'Close window' })).toBeFocused()
	await page.keyboard.press('Tab')
	await expect(ask.getByRole('button', { name: 'Cancel' })).toBeFocused()
	await page.keyboard.press('Escape')
	await expect(ask).toBeHidden()
	await expect(closeTab).toBeFocused()
	await expect(window).toBeVisible()
	await closeTab.click()
	await ask.getByRole('button', { name: 'Close window' }).click()
	await expect(page.locator('.query-window')).toHaveCount(1)
})

serverTest('the history keeps what ran, and Scripts keep what is saved', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(page, window, 'SELECT ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) AS n;')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query executed successfully')
	// Every run lands in the query history and can be reopened.
	await page.getByRole('button', { name: 'History', exact: true }).click()
	const history = page.getByRole('region', { name: 'Query History' })
	await history.getByLabel('Search query history').fill('ROW_NUMBER')
	await expect(history.locator('.history-entry').first()).toContainText('ROW_NUMBER')
	await expect(history.locator('.history-entry').first()).not.toContainText('||')
	await history.getByRole('button', { name: 'Open in New Query' }).first().click()
	const reopened = queryWindow(page).locator('.cm-content')
	await expect(reopened).toContainText('ROW_NUMBER')

	// Save to Scripts keeps the script on SSMW; Scripts lists it, moves it into a folder, opens and deletes it.
	const scriptName = `e2e-${Date.now()}`
	await menu(page, 'File', 'Save to Scripts…')
	const saveDialog = page.getByRole('dialog', { name: 'Save to Scripts' })
	await saveDialog.getByLabel('Folder / name').fill(scriptName)
	await saveDialog.getByRole('button', { name: 'Save' }).click()
	await expect(saveDialog).toHaveCount(0)
	await expect(page.getByRole('tab', { name: new RegExp(`^${scriptName}\\.sql`), selected: true })).toBeVisible()
	await page.getByRole('button', { name: 'Scripts', exact: true }).click()
	const scriptsPage = page.getByRole('region', { name: 'Scripts' })
	const scriptRow = scriptsPage.getByRole('row', { name: new RegExp(scriptName) })
	await scriptRow.getByRole('button', { name: 'Rename…' }).click()
	const renameDialog = page.getByRole('dialog', { name: 'Rename script' })
	await renameDialog.getByLabel('Folder / name').fill(`E2E/${scriptName}`)
	await renameDialog.getByRole('button', { name: 'Rename' }).click()
	await expect(scriptsPage.getByRole('row', { name: new RegExp(`^E2E ${scriptName}`) })).toBeVisible()
	await scriptRow.getByRole('button', { name: 'Open' }).click()
	await expect(page.getByRole('tab', { name: new RegExp(`^${scriptName}\\.sql`), selected: true })).toBeVisible()
	await expect(reopened).toContainText('ROW_NUMBER')
	await closeTab(page)
	await page.getByRole('button', { name: 'Scripts', exact: true }).click()
	await scriptRow.getByRole('button', { name: 'Delete' }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Delete script' }).click()
	await expect(scriptRow).toHaveCount(0)
	await closeTab(page)
	await expect(reopened).toContainText('ROW_NUMBER')
})

serverTest('scripts that were not saved are offered after a reload', async ({ page, tree }) => {
	test.skip(inApp, 'loads the page again, or changes what a browser does')
	const window = await newQuery(page, tree)
	await write(page, window, "SELECT 'keep me';")
	await page.waitForTimeout(1500)
	// Leaving with a server open asks first (it would drop the connections).
	page.once('dialog', d => d.accept())
	await page.reload()
	const recover = page.getByRole('region', { name: 'Unsaved scripts' })
	await expect(recover).toContainText('SQLQuery', { timeout: 15_000 })
	// Newest first: the script typed last.
	await expect(recover.getByRole('button', { name: /^SQLQuery/ }).first()).toBeDisabled()
	const recovered = page.waitForEvent('download')
	await recover
		.getByRole('button', { name: /^Save .* as a file$/ })
		.first()
		.click()
	expect(readFileSync(await (await recovered).path(), 'utf8')).toBe("SELECT 'keep me';")
	const discard = recover.getByRole('button', { name: /^Discard / })
	while ((await discard.count()) > 0) await discard.first().click()
	await expect(recover).toBeHidden()
})

test('one script on several servers of a folder', async ({ page }) => {
	test.setTimeout(120_000)
	const stamp = Date.now()
	const names = ['A', 'B', 'C'].map(letter => `Many ${stamp} ${letter}`)
	const folder = `Many ${stamp}`
	await signIn(page)
	await page.getByRole('button', { name: 'New folder' }).click()
	const dialog = page.getByRole('dialog', { name: 'New folder' })
	await dialog.getByLabel('Folder name').fill(folder)
	await dialog.getByRole('button', { name: 'Create folder' }).click()
	for (const name of names) {
		const form = await newServer(page, name)
		if (name.endsWith('B')) await form.getByText('Production', { exact: true }).click()
		await form.getByRole('button', { name: 'Add server' }).click()
		const card = serverCard(page, name).getByRole('button', { name, exact: true })
		await expect(card).toBeVisible()
		if (!name.endsWith('C')) await contextMenu(page, card, 'Move to', folder)
	}
	await page.getByRole('heading', { name: folder }).getByRole('button', { name: 'Actions on this folder' }).click()
	await page.getByRole('menuitem', { name: 'New Query on All Servers' }).click()

	const list = page.getByRole('complementary', { name: 'Servers' })
	const window = queryWindow(page)
	const execute = window.getByRole('button', { name: /Execute/ })
	const status = window.getByRole('status')
	await list.getByLabel('Filter by name').fill(`${stamp}`)
	await expect(list.getByRole('checkbox', { name: names[0] })).toBeChecked()
	await expect(list.getByRole('checkbox', { name: names[1] })).toBeChecked()
	await expect(list.getByRole('checkbox', { name: names[2] })).not.toBeChecked()

	// It only reads: no question. The rows of both in one grid, the server in front.
	await window.getByLabel('Database on every server').fill('SsmwFixtures')
	await write(page, window, "SELECT DB_NAME() AS place; PRINT 'hello';")
	await execute.click()
	await expect(status).toContainText('Finished on 2 servers', { timeout: 30_000 })
	const grid = window.getByRole('grid')
	await expect(grid).toHaveCount(1)
	await expect(grid.getByRole('columnheader', { name: 'Server' })).toBeVisible()
	for (const name of names.slice(0, 2)) await expect(grid.getByText(name)).toBeVisible()
	await expect(grid.getByText('SsmwFixtures')).toHaveCount(2)
	await window.getByRole('tab', { name: 'Messages' }).click()
	const messages = window.getByRole('tabpanel', { name: 'Messages' })
	await expect(messages.getByText('hello')).toHaveCount(2)
	await expect(messages).toContainText(names[1])

	// It changes something: a question names the production server.
	await write(page, window, 'UPDATE nowhere SET n = 1;')
	await execute.click()
	const question = page.getByRole('alertdialog')
	await expect(question).toContainText(names[1])
	await expect(question).not.toContainText(names[0])
	await question.getByRole('button', { name: 'Run', exact: true }).click()
	await expect(status).toContainText('Errors on 2 of 2 servers', { timeout: 30_000 })
	await expect(messages).toContainText("Invalid object name 'nowhere'")

	// Stopped on every server.
	await write(page, window, "WAITFOR DELAY '00:01:00';")
	await execute.click()
	const asked = question.getByRole('button', { name: 'Run', exact: true })
	const stop = window.getByRole('button', { name: 'Stop' })
	await expect(asked.or(stop)).toBeVisible()
	if (await asked.isVisible()) await asked.click()
	await expect(list.getByText('Running')).toHaveCount(2)
	await stop.click()
	await expect(list.getByText('Stopped')).toHaveCount(2, { timeout: 20_000 })

	await closeTab(page)
	for (const name of names) await deleteServer(page, name)
	await page.getByRole('heading', { name: folder }).getByRole('button', { name: 'Actions on this folder' }).click()
	await page.getByRole('menuitem', { name: 'Delete…' }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Delete folder' }).click()
})

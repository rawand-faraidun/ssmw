import { readFileSync } from 'node:fs'
import { expect, test } from '@playwright/test'
import { contextMenu, deleteServer, expectServer, goToServers, menu, newServer, serverCard, signIn } from './helpers'

test('sign in, save a server, connect and browse the tree', async ({ page, browserName }) => {
	// The main path, every page on it in turn: longer than one ordinary test.
	test.setTimeout(150_000)
	const name = `E2E ${Date.now()}`
	const errors: string[] = []
	page.on('pageerror', e => errors.push(e.message))
	page.on('console', m => {
		// Playwright adds a style element of its own for every WebKit screenshot, and the CSP refuses it.
		if (browserName === 'webkit' && m.text().startsWith('Refused to apply a stylesheet')) return
		// Browsers warn that COOP is ignored on plain-HTTP origins; it applies once served over HTTPS.
		if (m.type() === 'error' && !m.text().includes('Cross-Origin-Opener-Policy')) errors.push(m.text())
	})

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

	const tree = page.getByRole('tree', { name: 'Object Explorer' })
	await expect(tree.getByRole('button', { name: new RegExp(`^${name}`) })).toBeVisible({ timeout: 20_000 })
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

	await page.screenshot({ path: 'test-results/smoke-explorer.png', fullPage: true })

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
	await page.locator('.tab.is-active .tab-close').click()
	await page.getByRole('tab', { name: 'Find Object' }).click()
	await page.locator('.tab.is-active .tab-close').click()

	// New Query opens a window in the selected database; results and messages come back like SSMS.
	await page.getByRole('button', { name: 'New Query' }).click()
	const window = page.locator('.query-window')
	await expect(window.getByRole('status')).toContainText('Ready', { timeout: 20_000 })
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

	// Completion knows the database: tables after "FROM schema.", columns through an alias.
	await window.locator('.cm-content').click()
	await page.keyboard.type('SELECT * FROM sales.')
	const suggestions = window.locator('.cm-tooltip-autocomplete')
	await expect(suggestions).toContainText('Customer', { timeout: 10_000 })
	await page.keyboard.press('Escape')
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type('SELECT c. FROM sales.Customer AS c')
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
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type('SELECT DATEADD(day, 1, ')
	await expect(window.locator('.cm-signature')).toContainText('DATEADD(part, number, date)')
	await expect(window.locator('.cm-signature-active')).toHaveText('date')
	await page.keyboard.press('Escape')
	// Procedures: their parameters complete after EXEC and show as parameter info.
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type('EXEC sales.usp_PlaceOrder 1, ')
	await expect(window.locator('.cm-signature')).toContainText('EXEC sales.usp_PlaceOrder @CustomerId int, @Lines')
	await expect(window.locator('.cm-signature-active')).toHaveText('@Lines OrderLineList')
	await page.keyboard.press('Control+Space')
	await expect(suggestions).toContainText('@OrderId')
	await page.keyboard.press('Escape')
	// Estimated execution plan: drawn like SSMS, an operator's properties on click.
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type(
		'SELECT c.Name, COUNT_BIG(*) AS Orders FROM sales.Customer AS c JOIN sales.[Order] AS o ON o.CustomerId = c.CustomerId GROUP BY c.Name'
	)
	await page.keyboard.press('Escape')
	await window.getByRole('button', { name: 'Estimated plan' }).click()
	await expect(window.getByRole('tab', { name: 'Execution plan' })).toHaveAttribute('aria-selected', 'true')
	const nodes = window.locator('.plan-node')
	await expect(nodes.first()).toBeVisible()
	expect(await nodes.count()).toBeGreaterThanOrEqual(3)
	await nodes.nth(1).click()
	const operator = window.getByRole('complementary', { name: 'Operator properties' })
	await expect(operator).toContainText('Estimated rows')
	await operator.getByText('Everything the plan says about it').click()
	await expect(operator).toContainText('PhysicalOp')
	await page.screenshot({ path: 'test-results/smoke-plan.png', fullPage: true })
	// Save it as .sqlplan and open it again (the server reads the XML).
	const planSaved = page.waitForEvent('download')
	await window.getByRole('button', { name: 'Save plan' }).click()
	const planFile = await planSaved
	expect(planFile.suggestedFilename()).toBe('plan-1.sqlplan')
	const planXml = readFileSync(await planFile.path())
	expect(planXml.toString()).toContain('<ShowPlanXML')
	await window.getByRole('tab', { name: 'Messages' }).click()
	await window
		.locator('input[type=file]')
		.setInputFiles({ name: 'saved.sqlplan', mimeType: 'application/xml', buffer: planXml })
	await expect(window.getByRole('tab', { name: 'Execution plan' })).toHaveAttribute('aria-selected', 'true')
	await expect(window.locator('.plan-node').first()).toBeVisible()
	await window.locator('.cm-content').click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	// Live Query Statistics: a long query shows its plan with counters while it runs; cancel it.
	await page.keyboard.type(
		'SELECT COUNT_BIG(*) FROM sys.all_columns AS a CROSS JOIN sys.all_columns AS b CROSS JOIN sys.all_columns AS c OPTION (MAXDOP 1)'
	)
	await page.keyboard.press('Escape')
	await menu(page, 'Query', 'Include live statistics')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('tab', { name: 'Live statistics' })).toHaveAttribute('aria-selected', 'true', {
		timeout: 20_000
	})
	await expect(window.getByRole('tabpanel', { name: 'Live statistics' }).locator('.plan-node').first()).toBeVisible()
	await window.getByRole('button', { name: 'Stop' }).first().click()
	await expect(window.getByRole('tab', { name: 'Live statistics' })).toBeHidden({ timeout: 20_000 })
	await window.getByRole('button', { name: 'Live statistics' }).click()
	await window.locator('.cm-content').click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await window.locator('.cm-content').click()
	await page.keyboard.type("SELECT 42 AS answer, NULL AS nothing;\nPRINT 'hello';")
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.locator('.vgrid')).toContainText('answer')
	await expect(window.locator('.vgrid-cell.num')).toHaveText('42')
	await expect(window.locator('.vgrid-cell.null')).toHaveText('NULL')
	const saved = page.waitForEvent('download')
	await window.getByRole('button', { name: 'Save as' }).click()
	await page.getByRole('menuitem', { name: /CSV/ }).first().click()
	const csv = await saved
	expect(csv.suggestedFilename()).toBe('results-1.csv')
	const fs = await import('node:fs/promises')
	expect(await fs.readFile((await csv.path()) ?? '', 'utf8')).toBe('answer,nothing\r\n42,NULL\r\n')

	// Open a .sql file into the window and save it back.
	await window.locator('input[type=file]').setInputFiles({
		name: 'hello.sql',
		mimeType: 'text/plain',
		buffer: Buffer.from("SELECT 'from file' AS src;")
	})
	await expect(page.getByRole('tab', { name: /^hello\.sql/ })).toBeVisible()
	await expect(window.locator('.cm-content')).toContainText('from file')
	const savedSql = page.waitForEvent('download')
	await menu(page, 'File', 'Save as file')
	expect((await savedSql).suggestedFilename()).toBe('hello.sql')
	await expect(window.getByRole('status')).toContainText('Query executed successfully')
	await window.getByRole('tab', { name: 'Messages' }).click()
	await expect(window.getByRole('tabpanel', { name: 'Messages' })).toContainText('hello')
	await page.screenshot({ path: 'test-results/smoke-query.png', fullPage: true })

	// An xml cell opens indented; the stored text is one click away.
	await window.locator('.cm-content').click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type("SELECT CAST(N'<a><b>1</b></a>' AS xml) AS doc;")
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query executed successfully')
	await window.getByRole('gridcell', { name: '<a><b>1</b></a>' }).dblclick()
	const cell = page.getByRole('dialog', { name: 'Cell value' })
	await expect(cell.locator('pre')).toHaveText('<a>\n  <b>1</b>\n</a>')
	await cell.getByRole('button', { name: 'Formatted' }).click()
	await expect(cell.locator('pre')).toHaveText('<a><b>1</b></a>')
	await cell.getByRole('button', { name: 'Close' }).click()
	await expect(cell).toBeHidden()

	// geometry / geography values add the Spatial results tab: every value drawn, a column to pick per result set.
	await window.locator('.cm-content').click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type(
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

	// An error on the Messages tab leads to its line; results can also come back as text.
	await window.locator('.cm-content').click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type('SELECT 1 AS one;\nSELECT 1/0 AS boom;')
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
		window.addEventListener('copy', e => {
			;(window as unknown as { copied?: string }).copied = e.clipboardData?.getData('text/plain')
		})
	})
	await window.getByRole('gridcell', { name: '1', exact: true }).first().click()
	await window.getByRole('gridcell', { name: '1', exact: true }).first().click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Copy as IN list' }).click()
	expect(await page.evaluate(() => (window as unknown as { copied?: string }).copied)).toBe('IN (1)')
	// Ctrl+Shift+F: results to file, a .csv download when the run ends.
	await page.keyboard.press('Control+Shift+KeyF')
	await expect(window.getByRole('button', { name: 'Results to file' })).toHaveAttribute('aria-pressed', 'true')
	const report = page.waitForEvent('download')
	await window.getByRole('button', { name: /Execute/ }).click()
	expect((await report).suggestedFilename()).toMatch(/\.csv$/)
	await expect(window.getByRole('tabpanel', { name: 'Messages' })).toContainText(/result sets? saved to .+\.csv/)
	await page.keyboard.press('Control+d')
	// Save as… Excel workbook: an .xlsx download (a zip).
	await page.keyboard.press('Control+d')
	await window.locator('.cm-content').click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type("SELECT 1 AS id, N'a<b' AS note, CAST(12.5 AS decimal(9,2)) AS price;")
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query executed successfully')
	const workbook = page.waitForEvent('download')
	await window.getByRole('button', { name: 'Save as' }).first().click()
	await page.getByRole('menuitem', { name: 'Excel workbook' }).click()
	const xlsx = await workbook
	expect(xlsx.suggestedFilename()).toBe('results-1.xlsx')
	await xlsx.saveAs('test-results/results-1.xlsx')
	await window.locator('.cm-content').click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type('SELECT 1 AS one;\nSELECT 1/0 AS boom;')
	// Shift+Alt+S: client statistics, one trial per run.
	await page.keyboard.press('Shift+Alt+KeyS')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query completed with errors')
	await window.getByRole('button', { name: /Execute/ }).click()
	await window.getByRole('tab', { name: 'Client statistics' }).click()
	const stats = window.getByRole('tabpanel', { name: 'Client statistics' })
	await expect(stats.getByRole('columnheader', { name: /^Trial 2/ })).toBeVisible()
	await expect(stats.getByRole('row', { name: /Result sets/ })).toContainText('2')
	await page.keyboard.press('Shift+Alt+KeyS')
	await page.keyboard.press('Control+r')
	await expect(window.locator('.query-output')).toBeHidden()
	await page.keyboard.press('Control+r')
	await expect(window.locator('.query-output')).toBeVisible()
	await page.keyboard.press('Control+F5')
	await expect(window.getByRole('status')).toContainText('Parse completed successfully')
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
	await window.locator('.cm-content').click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type('sales.Customer')
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Alt+F1')
	await expect(window.getByRole('status')).toContainText('Query executed successfully')
	await expect(window.locator('.vgrid').first()).toContainText('Customer')

	// Big results stay fast: only the visible rows are in the page, and sorting works on all of them.
	await window.getByRole('tab', { name: 'Results' }).click()
	await window.locator('.cm-content').click()
	// Delete first: typing over a selection makes Chrome try an inline-styled span (CSP blocks it; harmless).
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type(
		'SELECT TOP (50000) ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) AS n FROM sys.all_objects a CROSS JOIN sys.all_objects b;'
	)
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('Query executed successfully', { timeout: 30_000 })
	await expect(window.locator('.vgrid')).toHaveAttribute('aria-rowcount', '50001')
	expect(await window.locator('.vgrid-row').count()).toBeLessThan(200)
	await window.getByRole('button', { name: 'Sort by n' }).click()
	await window.getByRole('button', { name: 'Sort by n' }).click()
	await expect(window.locator('.vgrid-row').first().locator('.vgrid-cell')).toHaveText('50000')
	await page.screenshot({ path: 'test-results/smoke-grid.png', fullPage: true })

	// Closing a window with an open transaction asks first, like SSMS.
	await window.locator('.cm-content').click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type('BEGIN TRAN;')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('1 open transaction')
	const closeTab = page.getByRole('button', { name: /^Close hello\.sql/ })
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
	await expect(window).toBeHidden()

	// Every run lands in the query history and can be reopened.
	await page.getByRole('button', { name: 'History', exact: true }).click()
	const history = page.getByRole('region', { name: 'Query History' })
	await history.getByLabel('Search query history').fill('ROW_NUMBER')
	await expect(history.locator('.history-entry').first()).toContainText('ROW_NUMBER')
	await expect(history.locator('.history-entry').first()).not.toContainText('||')
	await history.getByRole('button', { name: 'Open in New Query' }).first().click()
	const reopened = page.locator('.tab-panel:not([hidden]) .query-window .cm-content')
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
	await page.locator('.tab.is-active .tab-close').click()
	await page.getByRole('button', { name: 'Scripts', exact: true }).click()
	await scriptRow.getByRole('button', { name: 'Delete' }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Delete script' }).click()
	await expect(scriptRow).toHaveCount(0)
	await page.locator('.tab.is-active .tab-close').click()
	await expect(reopened).toContainText('ROW_NUMBER')

	// SSMS editor keys: comment / uncomment lines, lower-case, find.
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
	await expect(page.locator('.tab-panel:not([hidden]) .cm-search')).toBeVisible()

	// Format: keywords upper case, one clause per line.
	await page.keyboard.press('Escape')
	await reopened.click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type('select name from sys.objects where type = 1')
	await page.locator('.tab-panel:not([hidden]) .query-window').getByRole('button', { name: 'Format' }).click()
	await expect(reopened).toContainText('SELECT name')
	// Three clauses plus the final empty line (the formatter ends with a newline).
	await expect(reopened.locator('.cm-line')).toHaveCount(4)

	// Query Options: SET NOCOUNT ON hides "(n rows affected)", like SSMS.
	const current = page.locator('.tab-panel:not([hidden]) .query-window')
	await reopened.click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type('SELECT 1 AS x;')
	await menu(page, 'Query', 'Query options…')
	const options = page.getByRole('dialog', { name: 'Query Options' })
	await options.getByLabel('SET NOCOUNT').check()
	await options.getByRole('button', { name: 'OK' }).click()
	await expect(options).toBeHidden()
	await current.getByRole('button', { name: /Execute/ }).click()
	await expect(current.getByRole('status')).toContainText('Query executed successfully')
	await current.getByRole('tab', { name: 'Messages' }).click()
	await expect(current.getByRole('tabpanel', { name: 'Messages' })).not.toContainText('affected')

	// Squiggles: an unclosed comment at once (quotes and brackets are closed while typing); Parse checks the syntax on the server without running anything.
	await reopened.click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type('SELECT 1 /* not closed')
	await expect(current.locator('.cm-lintRange-error')).toHaveCount(1, { timeout: 5_000 })
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type('SELECT 1;\nSELEC 2;')
	await expect(current.locator('.cm-lintRange-error')).toHaveCount(0)
	await current.getByRole('button', { name: /Parse/ }).click()
	await expect(current.getByRole('status')).toContainText('Parse found errors')
	await expect(current.locator('.cm-lintRange-error')).toHaveCount(1)
	await current.getByRole('tab', { name: 'Messages' }).click()
	await expect(current.getByRole('tabpanel', { name: 'Messages' })).toContainText('Line 2')

	// SQLCMD mode: :setvar and $(var); commands that reach outside the window are refused.
	await menu(page, 'Query', 'SQLCMD mode')
	await reopened.click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type(":setvar who world\nPRINT 'hello $(who) in $(SQLCMDDBNAME)';")
	await current.getByRole('button', { name: /Execute/ }).click()
	await current.getByRole('tab', { name: 'Messages' }).click()
	await expect(current.getByRole('tabpanel', { name: 'Messages' })).toContainText('hello world in SsmwFixtures')
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await reopened.click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type(':r other.sql')
	await current.getByRole('button', { name: /Execute/ }).click()
	await expect(current.getByRole('tabpanel', { name: 'Messages' })).toContainText("isn't available")
	await current.getByRole('button', { name: 'SQLCMD mode' }).click()

	// Right-click a table: Select Top 1000 Rows opens a window and runs it.
	await tree.getByRole('button', { name: /sales\.Customer/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Select Top 1000 Rows' }).click()
	const top = page.locator('.tab-panel:not([hidden]) .query-window')
	await expect(top.locator('.cm-content')).toContainText('SELECT TOP (1000) [CustomerId]')
	await expect(top.getByRole('status')).toContainText('Query executed successfully', { timeout: 20_000 })
	await expect(top.locator('.vgrid')).toHaveAttribute('aria-rowcount', '4')
	await page.screenshot({ path: 'test-results/smoke-select-top.png', fullPage: true })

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
	await page.screenshot({ path: 'test-results/smoke-edit.png', fullPage: true })
	await editor.getByRole('button', { name: 'See the script' }).click()
	const editScript = page.locator('.tab-panel:not([hidden]) .query-window .cm-content')
	await expect(editScript).toContainText(
		"UPDATE [sales].[Customer] SET [Name] = N'Edited in e2e' WHERE [CustomerId] = "
	)
	await page.locator('.tab.is-active .tab-close').click()
	await page.getByRole('tab', { name: /^Edit · sales\.Customer/ }).click()
	await editor.getByRole('button', { name: 'Refresh' }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Discard changes' }).click()
	await expect(editor.getByText('not saved yet')).toHaveCount(0)
	await page.locator('.tab.is-active .tab-close').click()

	// Script Table as DROP and CREATE: columns, constraints and indexes from the catalog.
	await tree.getByRole('button', { name: /sales\.Customer/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Script as', exact: true }).click()
	await page.getByRole('menuitem', { name: 'Script as DROP and CREATE' }).click()
	const tableScript = page.locator('.tab-panel:not([hidden]) .query-window .cm-content')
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
	const altered = page.locator('.tab-panel:not([hidden]) .query-window')
	await expect(altered.locator('.cm-content')).toContainText('USE [SsmwFixtures]')
	await expect(altered.locator('.cm-content')).toContainText(/ALTER PROC/i)
	await expect(altered.getByRole('status')).toContainText('Ready')

	// Back Up Database: the dialog fills in the server's backup folder; the backup runs with progress and verify.
	await tree.getByRole('button', { name: /SsmwFixtures/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Back Up…' }).click()
	const backup = page.getByRole('form', { name: 'Back Up Database' })
	await expect(backup.getByLabel('Backup file 1', { exact: true })).toHaveValue(
		/^\/var\/opt\/mssql\/.*SsmwFixtures_FULL_\d{8}_\d{6}\.bak$/
	)
	// A URL destination without a server credential asks for one (the secret goes straight to the server).
	await backup.getByLabel('URL (Azure Blob / S3)').check()
	await backup.getByLabel('Backup file 1', { exact: true }).fill('https://ssmwe2e.blob.core.windows.net/backups/x.bak')
	await expect(backup.getByText('No credential for https://ssmwe2e.blob.core.windows.net/backups yet')).toBeVisible()
	await expect(backup.getByLabel('Shared access signature')).toHaveAttribute('type', 'password')
	await backup.getByLabel('Disk', { exact: true }).check()
	// Backup component: a filegroup takes its files along; choosing nothing is a problem the dialog names.
	const component = backup.getByRole('radiogroup', { name: 'Backup component' })
	await component.getByLabel('Files and filegroups').check()
	const backupProblems = backup.locator('.page-actions .problems')
	await expect(backupProblems).toContainText('Choose at least one file or filegroup.')
	await backup.getByRole('checkbox', { name: 'Filegroup PRIMARY' }).check()
	await expect(backup.locator('.scope-files input').first()).toBeChecked()
	await expect(backup.locator('.scope-files input').first()).toBeDisabled()
	await expect(backupProblems).not.toContainText('Choose at least one file or filegroup.')
	await component.getByLabel('Database', { exact: true }).check()
	// Into the backup share (the dev compose file mounts it into SSMW as well), so it can be downloaded later.
	const backupFile = `/var/opt/mssql/backup/SsmwFixtures_e2e_${Date.now()}.bak`
	await backup.getByLabel('Backup file 1', { exact: true }).fill(backupFile)
	// Not copy-only: the fixtures database is new at each run, and the log backup below needs a full backup first.
	await backup.getByLabel('Verify backup when finished').check()
	await backup.getByLabel('Perform checksum before writing to media').check()
	// Schedule it as an Agent job: the script names a new file at each run.
	await backup.getByText('Schedule as a SQL Server Agent job').click()
	await backup.getByLabel('Runs').selectOption('minutes')
	await backup.getByLabel('Interval').fill('30')
	await backup.getByRole('button', { name: 'Script job' }).click()
	const jobScript = page.locator('.tab-panel:not([hidden]) .query-window')
	await expect(jobScript.locator('.cm-content')).toContainText("sp_add_job @job_name = N'Back up SsmwFixtures'")
	await expect(jobScript.locator('.cm-content')).toContainText('@freq_subday_type = 4, @freq_subday_interval = 30')
	await page.getByRole('tab', { name: /^Back Up · SsmwFixtures/ }).click()
	await page.screenshot({ path: 'test-results/smoke-backup.png', fullPage: true })
	await backup.getByRole('button', { name: 'Back up now' }).click()
	const running = page.locator('.tab-panel:not([hidden]) .query-window')
	await expect(running.getByRole('status')).toContainText('Query executed successfully', { timeout: 60_000 })
	await running.getByRole('tab', { name: 'Messages' }).click()
	const log = running.getByRole('tabpanel', { name: 'Messages' })
	await expect(log).toContainText('percent processed')
	await expect(log).toContainText('BACKUP DATABASE successfully processed')
	await expect(log).toContainText('is valid')

	// Backup History lists the backup just taken, and the database is no longer "never backed up".
	await tree.getByRole('button', { name: /SsmwFixtures/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Backup History…' }).click()
	const backupHistory = page.getByRole('region', { name: 'Backup History' })
	await expect(backupHistory.getByText('No backup or restore is running.')).toBeVisible()
	const lastBackups = backupHistory.getByRole('table', { name: 'Last backups' })
	await expect(lastBackups.getByRole('row', { name: /SsmwFixtures/ })).not.toContainText('Never backed up')
	const sets = backupHistory.getByRole('table', { name: 'Backup sets' })
	await expect(
		sets.getByRole('row', { name: new RegExp(backupFile.split('/').pop()?.replace('.', '\\.') ?? '') })
	).toContainText('checksum')
	await page.screenshot({ path: 'test-results/smoke-backup-history.png', fullPage: true })
	await backupHistory.getByRole('button', { name: 'Script' }).first().click()
	const cleanupScript = page.locator('.tab-panel:not([hidden]) .query-window')
	await expect(cleanupScript.locator('.cm-content')).toContainText('sp_delete_backuphistory @oldest_date')

	// Back Up Databases: several at once; types a database can't take are skipped with the reason.
	await tree
		.getByRole('button', { name: /^Databases$/ })
		.first()
		.click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Back Up Databases…' }).click()
	const multi = page.getByRole('form', { name: 'Back Up Databases' })
	await multi.getByLabel('Back up SsmwFixtures').check()
	await multi.getByLabel('Back up master').check()
	await multi.getByLabel('Backup type').selectOption('log')
	await expect(multi.getByText(/master.*skipped: master takes full backups only/)).toBeVisible()
	await expect(multi.locator('.page-status')).toContainText('1 database will')
	await multi.getByRole('button', { name: 'Open as script' }).click()
	const multiScript = page.locator('.tab-panel:not([hidden]) .query-window')
	await expect(multiScript.locator('.cm-content')).toContainText('BACKUP LOG [SsmwFixtures]')
	await expect(multiScript.locator('.cm-content')).not.toContainText('BACKUP LOG [master]')

	// Restore that backup file as a new database: files are relocated to new names automatically.
	const copy = `SsmwE2ECopy${Date.now()}`
	await tree
		.getByRole('button', { name: /^Databases$/ })
		.first()
		.click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Restore Database…' }).click()
	const restore = page.getByRole('form', { name: 'Restore Database' })
	// Find the file with the server file browser (it opens in the server's backup folder).
	await restore.getByRole('button', { name: 'Browse…' }).click()
	const picker = page.getByRole('dialog', { name: 'Locate file on the server' })
	await picker.getByLabel('Folder', { exact: true }).fill('/var/opt/mssql/backup')
	await picker.getByLabel('Folder', { exact: true }).press('Enter')
	const fileName = backupFile.split('/').pop() ?? ''
	await picker.getByRole('row', { name: new RegExp(fileName.replace('.', '\\.')) }).click()
	// The backup folder is a backup share here, so the file can be downloaded to this computer…
	await page.screenshot({ path: 'test-results/smoke-file-picker.png' })
	const downloading = page.waitForEvent('download')
	await picker.getByRole('link', { name: 'Download' }).click()
	const downloaded = await downloading
	expect(downloaded.suggestedFilename()).toBe(fileName)
	const bytes = readFileSync(await downloaded.path())
	expect(bytes.length).toBeGreaterThan(100_000)
	await picker.getByRole('button', { name: 'OK' }).click()
	await expect(restore.getByRole('textbox', { name: /Backup files/ })).toHaveValue(backupFile)
	// …and uploaded back under another name (going on after a lost connection), which reads its backup sets straight away.
	const uploaded = `e2e-upload-${Date.now()}.bak`
	let lost = 0
	await page.route('**/api/shares/upload*', route =>
		route.request().method() === 'PUT' && lost++ === 0 ? route.abort('connectionreset') : route.fallback()
	)
	await restore
		.locator('input[type=file]')
		.setInputFiles({ name: uploaded, mimeType: 'application/octet-stream', buffer: bytes })
	await expect(restore.getByRole('textbox', { name: /Backup files/ })).toHaveValue(`/var/opt/mssql/backup/${uploaded}`)
	expect(lost, 'sent again after the lost connection').toBe(2)
	await page.unroute('**/api/shares/upload*')
	// The browser reports the connection that was cut on purpose.
	const cut = errors.indexOf('Failed to load resource: net::ERR_CONNECTION_RESET')
	if (cut >= 0) errors.splice(cut, 1)
	await expect(restore.getByLabel('Restore set 1')).toBeChecked()
	// Page restore (in place): damaged pages come from msdb; the fixtures have none.
	await restore.getByLabel('Pages', { exact: true }).check()
	await restore.getByRole('button', { name: 'Load damaged pages' }).click()
	await expect(restore.getByText('No damaged pages are recorded for this database.')).toBeVisible()
	await expect(restore.getByLabel('Tail-log backup file')).toHaveValue(/_LogBackup_.*\.trn$/)
	await restore.getByLabel('Whole database').check()
	await restore.getByLabel('Target database').fill(copy)
	await restore.getByLabel('Target database').press('Tab')
	await expect(restore.getByLabel(/^Restore .* as$/).first()).toHaveValue(new RegExp(`${copy}\\.mdf$`))
	await page.screenshot({ path: 'test-results/smoke-restore.png', fullPage: true })
	// Verify backup media first (RESTORE VERIFYONLY in its own window), then come back to the dialog.
	await restore.getByRole('button', { name: 'Verify backup media' }).click()
	const verifying = page.locator('.tab-panel:not([hidden]) .query-window')
	await expect(verifying.getByRole('status')).toContainText('Query executed successfully', { timeout: 60_000 })
	await verifying.getByRole('tab', { name: 'Messages' }).click()
	await expect(verifying.getByRole('tabpanel', { name: 'Messages' })).toContainText('is valid')
	await page.getByRole('tab', { name: /^Restore Database/ }).click()
	await restore.getByRole('button', { name: 'Restore', exact: true }).click()
	const restoring = page.locator('.tab-panel:not([hidden]) .query-window')
	await expect(restoring.getByRole('status')).toContainText('Query executed successfully', { timeout: 60_000 })
	await restoring.getByRole('tab', { name: 'Messages' }).click()
	await expect(restoring.getByRole('tabpanel', { name: 'Messages' })).toContainText(
		'RESTORE DATABASE successfully processed'
	)
	await restoring.locator('.cm-content').click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type(`DROP DATABASE [${copy}];`)
	await restoring.getByRole('button', { name: /Execute/ }).click()
	await expect(restoring.getByRole('status')).toContainText('Query executed successfully')

	// Activity Monitor (a lazily loaded chunk): the server's sessions, filtered; a session's details.
	await tree.getByRole('button', { name: new RegExp(`^${name}`) }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Activity Monitor' }).click()
	const monitor = page.getByRole('region', { name: 'Activity Monitor' })
	const processes = monitor.getByRole('table', { name: 'Processes' })
	await expect(processes.locator('tbody tr').first()).toBeVisible({ timeout: 20_000 })
	// Server panes: the overview graphs, and waits per second once two snapshots are in (refresh every 5 s).
	await expect(monitor.getByText('Processor time')).toBeVisible()
	await monitor.getByRole('tab', { name: 'Resource waits' }).click()
	await expect(monitor.getByRole('table', { name: 'Resource waits' })).toBeVisible({ timeout: 15_000 })
	await monitor.getByRole('tab', { name: 'Data file I/O' }).click()
	await expect(monitor.getByRole('table', { name: 'Data file I/O' })).toContainText('SsmwFixtures', { timeout: 15_000 })
	// Active expensive queries: what runs now (perhaps nothing).
	await monitor.getByRole('tab', { name: 'Active expensive queries' }).click()
	await expect(
		monitor.getByRole('table', { name: 'Active expensive queries' }).or(monitor.getByText('No query is running now.'))
	).toBeVisible()
	// Blocking: nobody holds up anyone here.
	await monitor.getByRole('tab', { name: 'Blocking' }).click()
	await expect(monitor.getByText('No session is holding up another.')).toBeVisible()
	// Locks, read only while their tab is open; a filter that matches nothing empties the list.
	await monitor.getByRole('tab', { name: 'Locks', exact: true }).click()
	const locks = monitor.getByRole('table', { name: 'Locks', exact: true })
	await expect(locks).toBeVisible({ timeout: 15_000 })
	await monitor.getByLabel('Filter locks').fill('no such object')
	await expect(locks.locator('tbody tr')).toHaveCount(0)
	await expect(monitor.getByText('No locks match the filter.')).toBeVisible()
	await monitor.getByRole('tab', { name: 'Processes' }).click()
	await monitor.getByLabel('Filter sessions').fill('sa')
	await processes.locator('tbody tr').first().click()
	await expect(monitor.getByRole('group', { name: /^Session \d+ — sa on / })).toBeVisible()
	await monitor.getByLabel('Filter sessions').fill('no such session')
	await expect(processes.locator('tbody tr')).toHaveCount(0)
	await page.screenshot({ path: 'test-results/smoke-activity.png', fullPage: true })
	// Closing it returns to the window it was opened from.
	await page.getByRole('button', { name: /^Close Activity Monitor/ }).click()

	// New Database (lazy chunk): files follow the name; the script, not run.
	await tree
		.getByRole('button', { name: /Databases$/ })
		.first()
		.click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'New Database…' }).click()
	const newDb = page.getByRole('form', { name: 'New Database' })
	await newDb.getByLabel('Database name').fill('E2ENewDb')
	await expect(newDb.getByLabel('Logical name').first()).toHaveValue('E2ENewDb')
	await expect(newDb.getByLabel('Logical name').nth(1)).toHaveValue('E2ENewDb_log')
	await newDb.getByRole('button', { name: 'Open as script' }).click()
	const createScript = page.locator('.tab-panel:not([hidden]) .query-window .cm-content')
	await expect(createScript).toContainText('CREATE DATABASE [E2ENewDb]')
	await expect(createScript).toContainText('E2ENewDb_log.ldf')
	await page.locator('.tab.is-active .tab-close').click()
	await page.getByRole('tab', { name: 'New Database' }).click()
	await page.locator('.tab.is-active .tab-close').click()

	// New Login (lazy chunk): the script without the password, created on the server, then deleted again.
	await tree
		.getByRole('button', { name: /^Security$/ })
		.last()
		.click()
	await tree.getByRole('button', { name: /^Logins/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'New Login…' }).click()
	const newLogin = page.getByRole('form', { name: 'New Login' })
	const loginName = `e2e_login_${Date.now()}`
	await newLogin.getByLabel('Login name').fill(loginName)
	await newLogin.getByLabel('Password', { exact: true }).fill('E2e-Passw0rd!x')
	await newLogin.getByLabel('Repeat password').fill('E2e-Passw0rd!x')
	await newLogin.getByLabel('Map to tempdb').check()
	await newLogin.getByRole('button', { name: 'Open as script' }).click()
	const loginScript = page.locator('.tab-panel:not([hidden]) .query-window .cm-content')
	await expect(loginScript).toContainText(`CREATE LOGIN [${loginName}]`)
	await expect(loginScript).not.toContainText('E2e-Passw0rd')
	await expect(loginScript).toContainText(`EXEC [tempdb].sys.sp_executesql N'CREATE USER [${loginName}]`)
	await page.locator('.tab.is-active .tab-close').click()
	await page.getByRole('tab', { name: 'New Login' }).click()
	await newLogin.getByRole('button', { name: 'Create login' }).click()
	await expect(page.getByRole('heading', { name: `Login Properties · ${loginName}` })).toBeVisible({ timeout: 15_000 })
	await expect(page.getByLabel('Map to tempdb')).toBeChecked({ timeout: 15_000 })
	await tree.getByRole('button', { name: /^Logins/ }).click()
	await expect(tree.getByRole('button', { name: new RegExp(`^${loginName}`) })).toBeVisible({ timeout: 15_000 })
	await tree.getByRole('button', { name: new RegExp(`^${loginName}`) }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Delete…' }).click()
	await page.getByRole('button', { name: 'Delete login' }).click()
	await expect(tree.getByRole('button', { name: new RegExp(`^${loginName}`) })).toHaveCount(0, { timeout: 15_000 })
	await expect(page.getByRole('tab', { name: `Login · ${loginName}` })).toHaveCount(0)

	// New Credential (lazy chunk): the script without the secret, created on the server, then deleted again.
	await tree.getByRole('button', { name: /^Credentials/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'New Credential…' }).click()
	const newCredential = page.getByRole('form', { name: 'New Credential' })
	const credentialName = `e2e_cred_${Date.now()}`
	await newCredential.getByLabel('Credential name').fill(credentialName)
	await newCredential.getByLabel('Identity').fill('e2e_identity')
	await newCredential.getByLabel('Secret', { exact: true }).fill('E2e-Cr3d-Secret')
	await newCredential.getByLabel('Confirm secret').fill('E2e-Cr3d-Secret')
	await newCredential.getByRole('button', { name: 'Open as script' }).click()
	const credentialScript = page.locator('.tab-panel:not([hidden]) .query-window .cm-content')
	await expect(credentialScript).toContainText(
		`CREATE CREDENTIAL [${credentialName}] WITH IDENTITY = N'e2e_identity', SECRET = <secret>;`
	)
	await expect(credentialScript).not.toContainText('E2e-Cr3d-Secret')
	await page.locator('.tab.is-active .tab-close').click()
	await page.getByRole('tab', { name: 'New Credential' }).click()
	await newCredential.getByRole('button', { name: 'Create credential' }).click()
	await expect(page.getByRole('heading', { name: `Credential Properties · ${credentialName}` })).toBeVisible({
		timeout: 15_000
	})
	await tree.getByRole('button', { name: /^Credentials/ }).click()
	await expect(tree.getByRole('button', { name: new RegExp(`^${credentialName}`) })).toBeVisible({ timeout: 15_000 })
	await tree.getByRole('button', { name: new RegExp(`^${credentialName}`) }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Delete…' }).click()
	await page.getByRole('button', { name: 'Delete credential' }).click()
	await expect(tree.getByRole('button', { name: new RegExp(`^${credentialName}`) })).toHaveCount(0, {
		timeout: 15_000
	})
	await expect(page.getByRole('tab', { name: `Credential · ${credentialName}` })).toHaveCount(0)

	// New User in SsmwFixtures (lazy chunk): one without login, scripted, created, then deleted again.
	await tree
		.getByRole('button', { name: /^Security$/ })
		.first()
		.click()
	await tree
		.getByRole('button', { name: /^Users/ })
		.first()
		.click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'New User…' }).click()
	const newUser = page.getByRole('form', { name: 'New User' })
	const userName = `e2e_user_${Date.now()}`
	await newUser.getByLabel('User type').selectOption({ label: 'SQL user without login' })
	await newUser.getByLabel('User name').fill(userName)
	await newUser.getByRole('button', { name: 'Open as script' }).click()
	await expect(page.locator('.tab-panel:not([hidden]) .query-window .cm-content')).toContainText(
		`CREATE USER [${userName}] WITHOUT LOGIN;`
	)
	await page.locator('.tab.is-active .tab-close').click()
	await page.getByRole('tab', { name: /^New User/ }).click()
	await newUser.getByRole('button', { name: 'Create user' }).click()
	await expect(page.getByRole('heading', { name: `User Properties · SsmwFixtures.${userName}` })).toBeVisible({
		timeout: 15_000
	})
	// Its effective permissions on the database: CONNECT, as SQL Server works it out acting as the user.
	await page.getByRole('button', { name: 'Securables', exact: true }).click()
	const userSecurables = page.getByRole('form', { name: 'Securables' })
	await userSecurables.getByLabel('Kind of securable').selectOption('database')
	await userSecurables.getByRole('button', { name: 'Add', exact: true }).click()
	await userSecurables.getByRole('button', { name: 'Effective', exact: true }).click()
	await expect(
		userSecurables.getByRole('table', { name: 'Effective permissions' }).getByRole('rowheader', { name: 'CONNECT' })
	).toBeVisible({ timeout: 15_000 })
	await page.locator('.tab.is-active .tab-close').click()
	await tree
		.getByRole('button', { name: /^Users/ })
		.first()
		.click()
	await expect(tree.getByRole('button', { name: new RegExp(`^${userName}`) })).toBeVisible({ timeout: 15_000 })
	await tree.getByRole('button', { name: new RegExp(`^${userName}`) }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Delete…' }).click()
	await page.getByRole('button', { name: 'Delete user' }).click()
	await expect(tree.getByRole('button', { name: new RegExp(`^${userName}`) })).toHaveCount(0, { timeout: 15_000 })
	await expect(page.getByRole('tab', { name: `User · SsmwFixtures.${userName}` })).toHaveCount(0)

	// New Database Role in SsmwFixtures (lazy chunk): scripted with its owner, created, then deleted again.
	await tree
		.getByRole('button', { name: /^Roles/ })
		.first()
		.click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'New Database Role…' }).click()
	const newRole = page.getByRole('form', { name: 'New Database Role' })
	const roleName = `e2e_role_${Date.now()}`
	await newRole.getByLabel('Role name').fill(roleName)
	await newRole.getByLabel('Owner').fill('dbo')
	await newRole.getByRole('button', { name: 'Open as script' }).click()
	await expect(page.locator('.tab-panel:not([hidden]) .query-window .cm-content')).toContainText(
		`CREATE ROLE [${roleName}] AUTHORIZATION [dbo];`
	)
	await page.locator('.tab.is-active .tab-close').click()
	await page.getByRole('tab', { name: /^New Role/ }).click()
	await newRole.getByRole('button', { name: 'Create role' }).click()
	await expect(page.getByRole('heading', { name: `Database Role Properties · SsmwFixtures.${roleName}` })).toBeVisible({
		timeout: 15_000
	})
	// Its Securables (lazy chunk): SELECT on schema dbo, scripted, saved, read back.
	await page.getByRole('button', { name: 'Securables', exact: true }).click()
	const securables = page.getByRole('form', { name: 'Securables' })
	await securables.getByLabel('Securable to add').fill('dbo')
	await securables.getByRole('button', { name: 'Add', exact: true }).click()
	await securables.getByLabel('SELECT: state').selectOption('grant')
	await securables.getByRole('button', { name: 'Open as script' }).click()
	await expect(page.locator('.tab-panel:not([hidden]) .query-window .cm-content')).toContainText(
		`GRANT SELECT ON SCHEMA::[dbo] TO [${roleName}];`
	)
	await page.locator('.tab.is-active .tab-close').click()
	await page.getByRole('tab', { name: `Securables · SsmwFixtures.${roleName}` }).click()
	await securables.getByRole('button', { name: /^Save/ }).click()
	await expect(securables.getByText(`Permissions of ${roleName} saved.`)).toBeVisible({ timeout: 15_000 })
	await expect(securables.getByLabel('SELECT from dbo: state')).toHaveValue('grant')
	await page.locator('.tab.is-active .tab-close').click()
	await tree
		.getByRole('button', { name: /^Roles/ })
		.first()
		.click()
	await expect(tree.getByRole('button', { name: new RegExp(`^${roleName}`) })).toBeVisible({ timeout: 15_000 })
	await tree.getByRole('button', { name: new RegExp(`^${roleName}`) }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Delete…' }).click()
	await page.getByRole('button', { name: 'Delete role' }).click()
	await expect(tree.getByRole('button', { name: new RegExp(`^${roleName}`) })).toHaveCount(0, { timeout: 15_000 })
	await expect(page.getByRole('tab', { name: `Role · SsmwFixtures.${roleName}` })).toHaveCount(0)

	// New Schema in SsmwFixtures (lazy chunk): scripted with its owner, created, then deleted again.
	await tree
		.getByRole('button', { name: /^Schemas/ })
		.first()
		.click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'New Schema…' }).click()
	const newSchema = page.getByRole('form', { name: 'New Schema' })
	const schemaName = `e2e_schema_${Date.now()}`
	await newSchema.getByLabel('Schema name').fill(schemaName)
	await newSchema.getByLabel('Owner').fill('dbo')
	await newSchema.getByRole('button', { name: 'Open as script' }).click()
	await expect(page.locator('.tab-panel:not([hidden]) .query-window .cm-content')).toContainText(
		`CREATE SCHEMA [${schemaName}] AUTHORIZATION [dbo];`
	)
	await page.locator('.tab.is-active .tab-close').click()
	await page.getByRole('tab', { name: /^New Schema/ }).click()
	await newSchema.getByRole('button', { name: 'Create schema' }).click()
	await expect(page.getByRole('heading', { name: `Schema Properties · SsmwFixtures.${schemaName}` })).toBeVisible({
		timeout: 15_000
	})
	await tree
		.getByRole('button', { name: /^Schemas/ })
		.first()
		.click()
	await expect(tree.getByRole('button', { name: new RegExp(`^${schemaName}`) })).toBeVisible({ timeout: 15_000 })
	await tree.getByRole('button', { name: new RegExp(`^${schemaName}`) }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Delete…' }).click()
	await page.getByRole('button', { name: 'Delete schema' }).click()
	await expect(tree.getByRole('button', { name: new RegExp(`^${schemaName}`) })).toHaveCount(0, { timeout: 15_000 })
	await expect(page.getByRole('tab', { name: `Schema · SsmwFixtures.${schemaName}` })).toHaveCount(0)

	// Server Configuration (lazy chunk): change an option, see the sp_configure script — not applied.
	await tree.getByRole('button', { name: new RegExp(`^${name}`) }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Server Configuration' }).click()
	const config = page.getByRole('region', { name: 'Server Configuration' })
	await config.getByLabel('Filter options').fill('cost threshold')
	const cost = config.getByLabel('Value of cost threshold for parallelism')
	await expect(cost).toBeVisible({ timeout: 20_000 })
	await cost.fill('51')
	await expect(config.getByRole('heading', { name: '1 change waiting' })).toBeVisible()
	await config.getByRole('button', { name: 'Open as script' }).click()
	await expect(page.locator('.tab-panel:not([hidden]) .query-window .cm-content')).toContainText(
		"EXEC sys.sp_configure N'cost threshold for parallelism', 51;"
	)
	await page.locator('.tab.is-active .tab-close').click()
	await page.getByRole('tab', { name: /^Configuration · / }).click()
	await page.locator('.tab.is-active .tab-close').click()

	// Job Activity Monitor (another lazy chunk): the fixtures' disabled job, enabled and disabled again.
	await tree.getByRole('button', { name: /^SQL Server Agent/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Job Activity Monitor' }).click()
	const agentJobs = page.getByRole('region', { name: 'Job Activity Monitor' })
	const fixtureJob = agentJobs.getByRole('row', { name: /SSMW fixture job/ })
	await expect(fixtureJob).toContainText('No', { timeout: 20_000 })
	await fixtureJob.click()
	const jobCard = agentJobs.getByRole('group', { name: 'Job "SSMW fixture job"' })
	await expect(jobCard.getByRole('button', { name: 'Start Job' })).toBeEnabled()
	await jobCard.getByRole('button', { name: 'Enable' }).click()
	await expect(agentJobs.getByRole('status')).toContainText('enabled')
	await expect(fixtureJob.getByRole('cell').nth(1)).toHaveText('Yes')
	// Disabling asks first and says on which server.
	await jobCard.getByRole('button', { name: 'Disable' }).click()
	await expect(page.getByRole('alertdialog')).toContainText(name)
	await page.getByRole('alertdialog').getByRole('button', { name: 'Disable job' }).click()
	await expect(fixtureJob.getByRole('cell').nth(1)).toHaveText('No')
	// Script: the msdb calls in a query window instead of running them.
	await jobCard.getByRole('button', { name: 'Script', exact: true }).click()
	await expect(page.locator('.tab-panel:not([hidden]) .query-window .cm-content')).toContainText('sp_start_job')
	await page.locator('.tab.is-active .tab-close').click()
	await page.getByRole('button', { name: /^Close Job Activity Monitor/ }).click()

	// Log File Viewer (lazy chunk): the SQL Server log from Management, filtered; then the Agent log.
	await tree.getByRole('button', { name: /^Management$/ }).click()
	await tree.getByRole('button', { name: /^SQL Server Logs/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'View SQL Server Log' }).click()
	const logViewer = page.getByRole('region', { name: 'Log File Viewer' })
	const logEntries = logViewer.getByRole('table', { name: 'Log entries' })
	await expect(logEntries.locator('tbody tr').first()).toBeVisible({ timeout: 20_000 })
	await logViewer.getByLabel('Filter log entries').fill('Microsoft SQL Server')
	await logViewer.getByLabel('Filter log entries').press('Enter')
	await expect(logEntries).toContainText('Microsoft SQL Server', { timeout: 20_000 })
	await logViewer.getByLabel('Log', { exact: true }).selectOption('agent')
	await expect(logViewer.getByRole('table', { name: 'Log entries' }).or(logViewer.getByRole('alert'))).toBeVisible({
		timeout: 20_000
	})
	await page.locator('.tab.is-active .tab-close').click()

	// Query Store (lazy chunk): its state, and — when it captured something — a query's plans.
	await tree.getByRole('button', { name: /SsmwFixtures/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Query Store' }).click()
	const store = page.getByRole('region', { name: 'Query Store' })
	await expect(store.getByText(/^Query Store is /)).toBeVisible({ timeout: 20_000 })
	const topQueries = store.getByRole('table', { name: 'Top queries' })
	if (await topQueries.isVisible()) {
		await topQueries.locator('tbody tr').first().click()
		await expect(store.getByRole('table', { name: 'Plans' })).toBeVisible()
	}
	await page.screenshot({ path: 'test-results/smoke-querystore.png', fullPage: true })
	await page.getByRole('button', { name: /^Close Query Store/ }).click()

	// Reports (lazy chunk): disk usage, index usage, fragmentation.
	await tree.getByRole('button', { name: /SsmwFixtures/ }).click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Reports' }).click()
	const reports = page.getByRole('region', { name: 'Reports' })
	await expect(reports.getByRole('table', { name: 'Files' })).toContainText('SsmwFixtures_log', { timeout: 20_000 })
	await expect(reports.getByRole('table', { name: 'Tables by size' })).toContainText('sales.Customer')
	// Columns sort on click: largest first for numbers, then smallest, then the server's order again.
	const bySize = reports.getByRole('table', { name: 'Tables by size' })
	const rowsHeader = bySize.getByRole('columnheader', { name: 'Rows' })
	await rowsHeader.getByRole('button').click()
	await expect(rowsHeader).toHaveAttribute('aria-sort', 'descending')
	const counts = (await bySize.locator('tbody tr td:nth-child(2)').allTextContents()).map(text =>
		Number(text.replaceAll(/\D/g, ''))
	)
	expect(counts.length).toBeGreaterThan(1)
	expect(counts).toEqual([...counts].sort((a, b) => b - a))
	await rowsHeader.getByRole('button').click()
	await expect(rowsHeader).toHaveAttribute('aria-sort', 'ascending')
	await rowsHeader.getByRole('button').click()
	await expect(rowsHeader).toHaveAttribute('aria-sort', 'none')
	await reports.getByRole('button', { name: 'Measure fragmentation' }).click()
	await expect(reports.getByRole('table', { name: 'Index statistics' })).toContainText(/PK_Customer.*%/)
	await page.screenshot({ path: 'test-results/smoke-reports.png', fullPage: true })
	await page.getByRole('button', { name: /^Close Reports/ }).click()

	// Unsaved scripts survive a reload (like SSMS's AutoRecover) and are offered on Connections.
	await reopened.click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type("SELECT 'keep me';")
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
	const fs2 = await import('node:fs/promises')
	expect(await fs2.readFile((await (await recovered).path()) ?? '', 'utf8')).toBe("SELECT 'keep me';")
	const discard = recover.getByRole('button', { name: /^Discard / })
	while ((await discard.count()) > 0) await discard.first().click()
	await expect(recover).toBeHidden()

	await deleteServer(page, name)
	await expect(card).toBeHidden()
	expect(errors).toEqual([])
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

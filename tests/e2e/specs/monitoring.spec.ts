import { expect } from '@playwright/test'
import { closeTab, openDatabase, serverTest } from './helpers'

serverTest('Activity Monitor', async ({ page, name, tree }) => {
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
	// Closing it returns to the window it was opened from.
	await page.getByRole('button', { name: /^Close Activity Monitor/ }).click()
})

serverTest('Query Store', async ({ page, tree }) => {
	await openDatabase(tree)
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
	await page.getByRole('button', { name: /^Close Query Store/ }).click()
})

serverTest('reports sort and measure fragmentation', async ({ page, tree }) => {
	await openDatabase(tree)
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
	await page.getByRole('button', { name: /^Close Reports/ }).click()
})

serverTest('the logs of SQL Server and of its Agent', async ({ page, tree }) => {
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
	await closeTab(page)
})

import { readFileSync } from 'node:fs'
import { expect } from '@playwright/test'
import { menu, newQuery, openFiles, queryWindow, serverTest, write } from './helpers'

serverTest('an estimated plan is drawn, saved as a file and opened again', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(
		page,
		window,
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
	// Save it as .sqlplan and open it again (the server reads the XML).
	const planSaved = page.waitForEvent('download')
	await window.getByRole('button', { name: 'Save plan' }).click()
	const planFile = await planSaved
	expect(planFile.suggestedFilename()).toBe('plan-1.sqlplan')
	const planXml = readFileSync(await planFile.path())
	expect(planXml.toString()).toContain('<ShowPlanXML')
	await openFiles(page, { name: 'saved.sqlplan', mimeType: 'application/xml', buffer: planXml })
	await expect(page.getByRole('tab', { name: 'saved.sqlplan' })).toHaveAttribute('aria-selected', 'true')
	const opened = queryWindow(page)
	await expect(opened.getByRole('tab', { name: 'Execution plan' })).toHaveAttribute('aria-selected', 'true')
	await expect(opened.locator('.plan-node').first()).toBeVisible()
})

serverTest('live statistics show the plan while a script runs', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	await write(
		page,
		window,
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
})

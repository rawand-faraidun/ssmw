import { mkdirSync, writeFileSync } from 'node:fs'
import { expect, type Locator, type Page, test } from '@playwright/test'
import {
	closeTab,
	contextMenu,
	expectServer,
	goToServers,
	menu,
	newServer,
	queryWindow,
	signIn,
	write
} from '../specs/helpers'

// Each page of the README in light and in dark, with the databases of shop.sql, into `pictures/out`.

const OUT = 'pictures/out'

/** Both themes of what shows now. The picture's format is made by a browser: nothing else here can. */
async function picture(page: Page, name: string) {
	for (const theme of ['light', 'dark'] as const) {
		await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' })
		await page.mouse.move(640, 2)
		await page.waitForTimeout(500)
		const png = (await page.screenshot({ animations: 'disabled', caret: 'hide' })).toString('base64')
		const blank = await page.context().newPage()
		const webp = await blank.evaluate(async png => {
			const image = new Image()
			image.src = `data:image/png;base64,${png}`
			await image.decode()
			const canvas = document.createElement('canvas')
			canvas.width = image.width
			canvas.height = image.height
			canvas.getContext('2d')?.drawImage(image, 0, 0)
			return canvas.toDataURL('image/webp', 0.86).split(',')[1]
		}, png)
		await blank.close()
		writeFileSync(`${OUT}/${name}-${theme}.webp`, Buffer.from(webp, 'base64'))
	}
	await page.emulateMedia({ colorScheme: 'light' })
}

async function run(page: Page, window: Locator, script: string) {
	await write(page, window, '')
	await page.keyboard.insertText(script)
	await page.keyboard.press('Escape')
	await window.getByRole('button', { name: /^Execute/ }).click()
}

const QUERY = `-- What the customers in two countries bought this year.
SELECT TOP (50)
	c.Name AS Customer,
	g.Name AS Category,
	COUNT(DISTINCT o.OrderId) AS Orders,
	SUM(l.Quantity * l.UnitPrice) AS Total
FROM sales.Customer AS c
JOIN sales.[Order] AS o ON o.CustomerId = c.CustomerId
JOIN sales.OrderLine AS l ON l.OrderId = o.OrderId
JOIN sales.Product AS p ON p.ProductId = l.ProductId
JOIN sales.Category AS g ON g.CategoryId = p.CategoryId
WHERE o.OrderedAt >= '2026-01-01' AND c.Country IN ('IQ', 'DE')
GROUP BY c.Name, g.Name
ORDER BY Total DESC;`

test('pictures', async ({ page }) => {
	mkdirSync(OUT, { recursive: true })
	await page.emulateMedia({ colorScheme: 'light' })
	await signIn(page)
	const tree = page.getByRole('tree', { name: 'Object Explorer' })
	const add = async (name: string, environment: string) => {
		const form = await newServer(page, name)
		await form.getByLabel('Environment').selectOption({ label: environment })
		await form.getByRole('button', { name: 'Add and connect' }).click()
		await expectServer(page, name)
		await goToServers(page)
	}
	await add('Shop test', 'Test')
	await add('Shop', 'Production')
	await expect(page.locator('.server-card').first()).toContainText('Online', { timeout: 20_000 })
	await page.waitForTimeout(3_000)
	await picture(page, 'servers')

	// Only the server the rest is about.
	await page
		.locator('.server-card', { hasText: 'Shop' })
		.filter({ hasNotText: 'test' })
		.getByRole('button', { name: 'Shop', exact: true })
		.dblclick()
	await expectServer(page, 'Shop')
	await tree
		.getByRole('button', { name: /^Databases$/ })
		.first()
		.click()
	const shop = tree.getByRole('button', { name: /^Shop\s*\d/ })
	await shop.click()
	await tree
		.getByRole('button', { name: /Tables$/ })
		.first()
		.click()
	await expect(tree.getByRole('button', { name: /^sales\.Customer/ })).toBeVisible()

	await page.getByRole('button', { name: 'New Query' }).first().click()
	const window = queryWindow(page)
	await expect(window.getByRole('status')).toContainText('Ready', { timeout: 20_000 })
	await window.getByLabel('Database').selectOption('Shop')
	await run(page, window, QUERY)
	await expect(window.getByRole('status')).toContainText('successfully', { timeout: 30_000 })
	await picture(page, 'query')

	await menu(page, 'Query', 'Include actual plan')
	await window.getByRole('button', { name: /^Execute/ }).click()
	await expect(window.getByRole('tab', { name: 'Execution plan' })).toBeVisible({ timeout: 30_000 })
	await window.getByRole('tab', { name: 'Execution plan' }).click()
	await expect(window.locator('.plan-node').first()).toBeVisible()
	await picture(page, 'plan')
	await menu(page, 'Query', 'Include actual plan')

	const opened = async (name: string, ...path: string[]) => {
		await contextMenu(page, shop, ...path)
		await expect(page.locator('.tab.is-active')).toContainText(name, { timeout: 20_000 })
		await expect(page.getByText('Loading…', { exact: true })).toHaveCount(0, { timeout: 30_000 })
		await page.waitForTimeout(1_500)
	}
	await opened('Back', 'Back Up…')
	await picture(page, 'backup')
	await closeTab(page)
	await opened('Restore', 'Restore…')
	await expect(page.getByLabel('Restore set 1')).toBeVisible({ timeout: 20_000 })
	await picture(page, 'restore')
	await closeTab(page)
	await opened('Diagram', 'Database Diagram')
	await expect(page.locator('.diagram-table')).toHaveCount(5)
	await picture(page, 'diagram')
	await closeTab(page)
	await opened('Reports', 'Reports')
	await picture(page, 'reports')
	await closeTab(page)

	await contextMenu(page, tree.getByRole('button', { name: /^sales\.Product/ }), 'Design')
	await expect(page.locator('.tab.is-active')).toContainText('Design', { timeout: 20_000 })
	await page.waitForTimeout(1_500)
	await picture(page, 'design')
	await closeTab(page)

	await opened('Compare', 'Compare…')
	const compare = page.getByRole('form', { name: 'Compare' })
	await compare.getByLabel('Database').last().selectOption('ShopTest')
	await compare.getByRole('button', { name: 'Compare', exact: true }).click()
	await expect(compare.getByText('sales.OldPrice')).toBeVisible({ timeout: 30_000 })
	await compare
		.getByRole('button', { name: /sales\.CustomerTotal/ })
		.first()
		.click()
	await page.waitForTimeout(1_000)
	await picture(page, 'compare')
	await closeTab(page)

	// Somebody holds a row, and somebody else waits for it.
	await run(
		page,
		queryWindow(page),
		'BEGIN TRANSACTION;\nUPDATE sales.Product SET Price = Price + 1 WHERE ProductId = 7;'
	)
	await expect(queryWindow(page).getByRole('status')).toContainText('successfully', { timeout: 30_000 })
	await page.getByRole('button', { name: 'New Query' }).first().click()
	await expect(queryWindow(page).getByRole('status')).toContainText('Ready', { timeout: 20_000 })
	await queryWindow(page).getByLabel('Database').selectOption('Shop')
	await run(page, queryWindow(page), 'SELECT Name, Price FROM sales.Product WHERE ProductId = 7;')
	await contextMenu(page, tree.getByRole('button', { name: /^Shop/ }).first(), 'Activity Monitor')
	await expect(page.locator('.tab.is-active')).toContainText('Activity', { timeout: 20_000 })
	await page.waitForTimeout(40_000)
	await picture(page, 'activity')
})

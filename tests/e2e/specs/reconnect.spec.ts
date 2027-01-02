import { expect, test } from '@playwright/test'
import { connectServer, deleteServer, disconnect, expectServer, inApp, queryWindow, signIn, write } from './helpers'

test('a lost connection to SSMW keeps the server tab, its window and the open transaction', async ({ page }) => {
	test.skip(inApp, 'loads the page again, or changes what a browser does')
	const errors: string[] = []
	page.on('pageerror', e => errors.push(e.message))
	// The page's socket goes through the test, which can cut it the way a network does: no goodbye, both ends just
	// closed. While `down`, new sockets are refused too.
	let cut: () => void = () => {}
	let down = false
	await page.routeWebSocket(/\/ws$/, ws => {
		if (down) {
			ws.close()
			return
		}
		const server = ws.connectToServer()
		cut = () => {
			server.close()
			ws.close()
		}
	})
	const name = `Grace ${Date.now()}`
	await signIn(page)
	await connectServer(page, name)

	// Connecting opens a first query window: start a transaction and leave it open.
	const window = page.locator('.tab-panel:not([hidden]) .query-window')
	await expect(window.getByRole('status')).toContainText('Ready', { timeout: 20_000 })
	await window.locator('.cm-content').click()
	await page.keyboard.type('CREATE TABLE #kept (n int); BEGIN TRANSACTION; INSERT #kept VALUES (42);')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.getByRole('status')).toContainText('1 open transaction')

	// The network drops under the page (no goodbye is sent) and comes back.
	const footer = page.locator('.statusbar')
	down = true
	cut()
	await expect(footer).toContainText('Disconnected', { timeout: 15_000 })
	// Nothing is thrown away while waiting: the server's tab and its window stay.
	await expectServer(page, name)
	await expect(footer).toContainText('kept for a few minutes')
	down = false
	await expect(footer).toContainText('Ready', { timeout: 30_000 })

	// Same window, same SQL Server session: the temp table and the transaction are still there.
	await expect(window.getByRole('status')).toContainText('1 open transaction')
	await window.locator('.cm-content').click()
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.press('Backspace')
	await page.keyboard.type('SELECT n FROM #kept; ROLLBACK;')
	await window.getByRole('button', { name: /Execute/ }).click()
	await expect(window.locator('.vgrid-row').first().locator('.vgrid-cell')).toHaveText('42')
	await expect(window.getByRole('status')).not.toContainText('open transaction')

	await disconnect(page)
	await deleteServer(page, name)
	expect(errors).toEqual([])
})

test('a script runs as soon as its window is connected', async ({ page }) => {
	test.skip(inApp, 'loads the page again, or changes what a browser does')
	// What SSMW answers waits while `slow`: a server that takes its time.
	let slow = false
	const waiting: (() => void)[] = []
	await page.routeWebSocket(/\/ws$/, ws => {
		const server = ws.connectToServer()
		server.onMessage(message => {
			if (slow) waiting.push(() => ws.send(message))
			else ws.send(message)
		})
	})
	const name = `Hopper ${Date.now()}`
	await signIn(page)
	await connectServer(page, name)
	const window = queryWindow(page)
	await expect(window.getByRole('status')).toContainText('Ready', { timeout: 20_000 })

	slow = true
	await page.getByRole('button', { name: 'New Query' }).first().click()
	await write(page, window, 'SELECT 7 AS early;')
	await page.keyboard.press('F5')
	await expect(window.getByRole('status')).toContainText('Connecting')
	slow = false
	for (const send of waiting.splice(0)) send()
	await expect(window.locator('.vgrid-row').first().locator('.vgrid-cell')).toHaveText('7')

	await disconnect(page)
	await deleteServer(page, name)
})

import { expect, test } from '@playwright/test'
import { contextMenu, deleteServer, expectServer, goToServers, newServer, serverCard, signIn } from './helpers'

test('a server is tried, saved, opened once, and deleted', async ({ page }) => {
	const name = `E2E ${Date.now()}`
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
	await goToServers(page)
	await deleteServer(page, name)
	await expect(card).toBeHidden()
})

test('the new server form stands beside the list and Escape closes it', async ({ page }) => {
	await signIn(page)
	await page.getByRole('button', { name: 'New server', exact: true }).click()
	const form = page.getByRole('form', { name: 'New server' })
	await form.getByRole('button', { name: 'More options' }).click()
	await form.getByLabel('Instance').fill('SQLEXPRESS')
	await expect(form.getByLabel('Port')).toBeDisabled()
	// Something was typed: it asks first.
	await form.getByLabel('Instance').press('Escape')
	await page.getByRole('alertdialog').getByRole('button', { name: 'Leave' }).click()
	await expect(form).toHaveCount(0)
	await expect(page.getByRole('heading', { name: 'Connect to Server' })).toBeVisible()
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

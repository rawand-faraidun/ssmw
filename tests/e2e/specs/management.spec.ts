import { expect, type Locator, type Page } from '@playwright/test'
import { closeTab, contextMenu, queryWindow, serverTest } from './helpers'

async function openManagement(tree: Locator) {
	await tree.getByRole('button', { name: /^Management$/ }).click()
	await expect(tree.getByRole('button', { name: /^Extended Events/ })).toBeVisible({ timeout: 15_000 })
}

/** Answers a question. */
async function sayYes(page: Page, name: string) {
	await page.getByRole('alertdialog').getByRole('button', { name, exact: true }).click()
}

/** A change that runs as a script opens a query window: waits for its end and closes it. */
async function scriptRan(page: Page) {
	await expect(queryWindow(page).getByRole('status')).toContainText('Query executed successfully', { timeout: 20_000 })
	await closeTab(page)
}

serverTest('an Extended Events session is made, watched and deleted', async ({ page, tree }) => {
	await openManagement(tree)
	const name = `e2e_xe_${Date.now()}`
	const folder = tree.getByRole('button', { name: /^Extended Events/ })
	await contextMenu(page, folder, 'New Session…')
	const form = page.getByRole('form', { name: 'New Session' })
	await form.getByLabel('Name', { exact: true }).fill(name)
	await form.getByLabel('Start from').selectOption('Errors')
	await form.getByLabel('Start it once it is created').check()
	await form.getByRole('button', { name: 'Open as script' }).click()
	const script = queryWindow(page).locator('.cm-content')
	await expect(script).toContainText(`CREATE EVENT SESSION [${name}] ON SERVER`)
	await closeTab(page)
	await page.getByRole('tab', { name: 'New Session' }).click()
	await form.getByRole('button', { name: 'Apply' }).click()
	await scriptRan(page)

	await folder.click()
	const session = tree.getByRole('button', { name: new RegExp(`^${name}`) })
	await expect(session).toBeVisible({ timeout: 15_000 })
	await contextMenu(page, session, 'Watch Live Data')
	const data = page.getByRole('region', { name: new RegExp(`Live data · ${name}`) })
	await expect(data.getByText('Running')).toBeVisible({ timeout: 15_000 })
	await closeTab(page)
	await contextMenu(page, session, 'Stop Session')
	await expect(session).toHaveClass(/is-disabled/, { timeout: 15_000 })
	await contextMenu(page, session, 'Delete…')
	await sayYes(page, 'Delete')
	await scriptRan(page)
	await expect(session).toHaveCount(0, { timeout: 15_000 })
})

serverTest('a Database Mail account is scripted, saved and deleted; the audit trail knows', async ({ page, tree }) => {
	await openManagement(tree)
	await contextMenu(page, tree.getByRole('button', { name: /^Database Mail/ }), 'Configure Database Mail…')
	const mail = page.getByRole('form', { name: 'Database Mail' })
	const name = `e2e_mail_${Date.now()}`
	await mail.getByRole('button', { name: 'New account' }).click()
	const form = mail.getByRole('group', { name: 'New account' })
	await form.getByLabel('Name', { exact: true }).fill(name)
	await form.getByLabel('E-mail address').fill('dba@example.com')
	await form.getByLabel('SMTP server').fill('smtp.example.com')
	await form.getByLabel('Sign-in').selectOption({ label: 'With a user name and password' })
	await form.getByRole('textbox', { name: 'User name' }).fill('mailer')
	await form.getByRole('textbox', { name: 'Password' }).fill('E2e-Mail-Secret')
	await form.getByRole('button', { name: 'Open as script' }).click()
	const script = queryWindow(page).locator('.cm-content')
	await expect(script).toContainText('sysmail_add_account_sp')
	await expect(script).not.toContainText('E2e-Mail-Secret')
	await closeTab(page)
	await page.getByRole('tab', { name: /^Database Mail/ }).click()
	await form.getByRole('button', { name: 'Save' }).click()
	const row = mail.getByRole('row', { name: new RegExp(name) })
	await expect(row).toContainText('smtp.example.com', { timeout: 15_000 })
	await row.getByRole('button', { name: `Delete ${name}` }).click()
	await sayYes(page, 'Delete')
	await scriptRan(page)
	await page.getByRole('tab', { name: /^Database Mail/ }).click()
	await expect(mail.getByRole('button', { name: 'New account' })).toBeVisible()
	await expect(row).toHaveCount(0, { timeout: 15_000 })

	// The audit trail has who saved it, on the screen and as a file (deleting ran a script).
	await page.getByRole('navigation', { name: 'SSMW' }).getByRole('button', { name: 'Settings' }).click()
	await page.getByRole('navigation', { name: 'Settings pages' }).getByRole('button', { name: 'Audit' }).click()
	await page.getByLabel('Find in the audit trail').fill(name)
	const trail = page.getByRole('table', { name: 'Audit' })
	await expect(async () => {
		await page.getByRole('button', { name: 'Find', exact: true }).click()
		await expect(trail.getByRole('row').nth(1)).toContainText(name, { timeout: 1_000 })
	}).toPass({ timeout: 15_000 })
	const file = page.waitForEvent('download')
	await page.getByRole('link', { name: 'Export all (CSV)' }).click()
	expect((await file).suggestedFilename()).toMatch(/\.csv$/)
})

serverTest('a Resource Governor pool is scripted', async ({ page, tree }) => {
	await openManagement(tree)
	await contextMenu(page, tree.getByRole('button', { name: /^Resource Governor/ }), 'Properties')
	const governor = page.getByRole('form', { name: 'Resource Governor' })
	await governor.getByRole('button', { name: 'New pool' }).click()
	await governor.getByLabel('Pool name').last().fill('e2e_pool')
	await governor.getByRole('button', { name: 'New workload group' }).click()
	await governor.getByLabel('Group name').last().fill('e2e_group')
	await governor.getByLabel('Pool of e2e_group').selectOption('e2e_pool')
	await governor.getByRole('button', { name: 'Open as script' }).click()
	const script = queryWindow(page).locator('.cm-content')
	await expect(script).toContainText('CREATE RESOURCE POOL [e2e_pool]')
	await expect(script).toContainText('CREATE WORKLOAD GROUP [e2e_group]')
	await closeTab(page)
})

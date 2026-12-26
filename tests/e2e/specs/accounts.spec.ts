import { expect, type Page, test } from '@playwright/test'
import { menu, signIn, signInAs } from './helpers'

async function settings(page: Page, name: string) {
	await menu(page, 'File', 'Settings')
	await page.getByRole('navigation', { name: 'Settings pages' }).getByRole('button', { name, exact: true }).click()
}

test('an administrator makes, changes and deletes a user, who changes their own password', async ({
	page,
	browser,
	baseURL
}) => {
	const name = `e2e-user-${Date.now()}`
	await signIn(page)
	await settings(page, 'Users')
	const users = page.getByRole('table', { name: 'Users' })
	await expect(users.getByRole('row', { name: /admin.*\(you\)/ })).toContainText('Administrator')

	await page.getByRole('button', { name: 'New user' }).click()
	const form = page.locator('form.account-form')
	await form.getByLabel('User name').fill(name)
	await form.getByLabel('Display name').fill('Erin')
	await form.getByLabel('Role').selectOption('reader')
	await form.getByLabel('Password', { exact: true }).fill('short')
	await form.getByRole('button', { name: 'Create user' }).click()
	await expect(form.getByRole('alert')).toContainText('at least 10 characters')
	await form.getByLabel('Password', { exact: true }).fill('erin-first-pass')
	await form.getByLabel('Type it again').fill('erin-first-pass')
	await form.getByRole('button', { name: 'Create user' }).click()
	const row = users.getByRole('row', { name: new RegExp(name) })
	await expect(row).toContainText('Reader')

	// Erin, in a browser of their own: no accounts of others, no audit trail.
	const theirs = await browser.newContext({ baseURL })
	const erin = await theirs.newPage()
	await signInAs(erin, name, 'erin-first-pass')
	await settings(erin, 'Account')
	await expect(erin.getByRole('button', { name: 'Users', exact: true })).toHaveCount(0)
	await expect(erin.getByRole('button', { name: 'Audit', exact: true })).toHaveCount(0)
	await erin.getByLabel('Current password').fill('not this one')
	await erin.getByLabel('New password').fill('erin-second-pass')
	await erin.getByLabel('Type it again').fill('erin-second-pass')
	await erin.getByRole('button', { name: 'Change password' }).click()
	await expect(erin.locator('form.account-form').getByRole('alert')).not.toBeEmpty()
	await erin.getByLabel('Current password').fill('erin-first-pass')
	await erin.getByRole('button', { name: 'Change password' }).click()
	await expect(erin.getByText('Password changed.')).toBeVisible()

	// A new role signs them out, and the new password lets them in again.
	await row.getByRole('button', { name: `Change ${name}` }).click()
	await form.getByLabel('Role').selectOption('operator')
	await form.getByRole('button', { name: 'Save' }).click()
	await expect(row).toContainText('Operator')
	await erin.reload()
	await expect(erin.getByRole('heading', { name: 'Sign in to SSMW' })).toBeVisible()
	await signInAs(erin, name, 'erin-second-pass')

	// A disabled account can't sign in.
	await row.getByRole('button', { name: `Change ${name}` }).click()
	await form.getByLabel(/^Disabled/).check()
	await form.getByRole('button', { name: 'Save' }).click()
	await expect(row).toContainText('Disabled')
	await erin.reload()
	await erin.getByLabel('User name').fill(name)
	await erin.getByLabel('Password').fill('erin-second-pass')
	await erin.getByRole('button', { name: 'Sign in' }).click()
	await expect(erin.getByRole('alert')).toBeVisible()
	await theirs.close()

	await row.getByRole('button', { name: `Delete ${name}` }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Delete user' }).click()
	await expect(row).toHaveCount(0)

	// All of it is in the audit trail.
	await page.getByRole('button', { name: 'Audit', exact: true }).click()
	await page.getByLabel('Find in the audit trail').fill(name)
	await page.getByRole('button', { name: 'Find', exact: true }).click()
	const trail = page.getByRole('table', { name: 'Audit' })
	await expect(trail.getByRole('row').nth(1)).toContainText(name)
	expect(await trail.getByRole('row').count()).toBeGreaterThan(4)
})

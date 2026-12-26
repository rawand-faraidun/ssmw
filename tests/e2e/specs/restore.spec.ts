import { expect, test } from '@playwright/test'
import { connectServer, signIn } from './helpers'

test('restores to a marked transaction, a step at a time', async ({ page }) => {
	const db = `SsmwE2EMarks${Date.now()}`
	const file = `/var/opt/mssql/backup/${db}.bak`
	await signIn(page)
	await connectServer(page, `E2E restore ${Date.now()}`)
	const query = page.locator('.tab-panel:not([hidden]) .query-window')
	const run = async (text: string) => {
		await query.locator('.cm-content').click()
		await page.keyboard.press('ControlOrMeta+a')
		await page.keyboard.insertText(text)
		await query.getByRole('button', { name: /Execute/ }).click()
		await expect(query.getByRole('status')).toContainText('Query executed successfully', { timeout: 60_000 })
	}
	await expect(query.getByRole('status')).toContainText('Ready', { timeout: 20_000 })
	await run(`CREATE DATABASE [${db}];
GO
ALTER DATABASE [${db}] SET RECOVERY FULL;
GO
USE [${db}];
CREATE TABLE T (Id int);
BACKUP DATABASE [${db}] TO DISK = N'${file}' WITH FORMAT;
BEGIN TRAN Prices WITH MARK N'before the sale'; INSERT T VALUES (1); COMMIT;
BACKUP LOG [${db}] TO DISK = N'${file}';
BEGIN TRAN Prices WITH MARK N'after the sale'; INSERT T VALUES (2); COMMIT;
BACKUP LOG [${db}] TO DISK = N'${file}';
GO
USE master;`)

	await page
		.getByRole('tree', { name: 'Object Explorer' })
		.getByRole('button', { name: /^Databases$/ })
		.first()
		.click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'Restore Database…' }).click()
	const restore = page.getByRole('form', { name: 'Restore Database' })
	await restore.getByRole('textbox', { name: /Backup files/ }).fill(file)
	await restore.getByRole('button', { name: 'Read backup sets' }).click()
	await expect(restore.getByLabel('Restore set 3')).toBeChecked()
	await restore.getByLabel('Restore up to').selectOption('mark')
	const marks = restore.getByLabel('Marked transactions')
	const sale = await marks.locator('option', { hasText: 'before the sale' }).getAttribute('value')
	await marks.selectOption(sale)
	await expect(restore.getByLabel('Restore set 3')).not.toBeChecked()
	await restore.getByLabel('Target database').fill(`${db}Copy`)
	await restore.getByLabel('Target database').press('Tab')
	await expect(restore.getByLabel(/^Restore .* as$/).first()).toHaveValue(/Copy\.mdf$/)
	await restore.getByLabel('Ask before restoring each backup set').check()
	await restore.getByRole('button', { name: 'Restore', exact: true }).click()

	const steps = query.getByRole('group', { name: 'Restore step by step' })
	await expect(steps).toContainText('Step 2 of 2 is next: Transaction Log', { timeout: 60_000 })
	await steps.getByRole('button', { name: 'Stop here' }).click()
	await expect(steps).toContainText('Stopped before step 2 of 2')
	await steps.getByRole('button', { name: 'Continue' }).click()
	await expect(steps).toBeHidden({ timeout: 60_000 })
	await run(`SELECT CONCAT('rows: ', STRING_AGG(Id, ',')) FROM [${db}Copy].dbo.T;`)
	await expect(query.getByText('rows: 1', { exact: true })).toBeVisible()
	await run(`DROP DATABASE [${db}Copy]; DROP DATABASE [${db}];`)
})

import { readFileSync } from 'node:fs'
import { expect, test } from '@playwright/test'
import { connectServer, inApp, openDatabase, queryWindow, serverTest, signIn, withShare, write } from './helpers'

serverTest('back up, its history, and restore as another database', async ({ page, tree }) => {
	await openDatabase(tree)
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
	const jobScript = queryWindow(page)
	await expect(jobScript.locator('.cm-content')).toContainText("sp_add_job @job_name = N'Back up SsmwFixtures'")
	await expect(jobScript.locator('.cm-content')).toContainText('@freq_subday_type = 4, @freq_subday_interval = 30')
	await page.getByRole('tab', { name: /^Back Up · SsmwFixtures/ }).click()
	await backup.getByRole('button', { name: 'Back up now' }).click()
	const running = queryWindow(page)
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
	await backupHistory.getByRole('button', { name: 'Script' }).first().click()
	const cleanupScript = queryWindow(page)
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
	const multiScript = queryWindow(page)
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
	let bytes: Buffer | undefined
	if (withShare) {
		// The backup folder is a backup share here, so the file can be downloaded to this computer…
		const downloading = page.waitForEvent('download')
		await picker.getByRole('link', { name: 'Download' }).click()
		const downloaded = await downloading
		expect(downloaded.suggestedFilename()).toBe(fileName)
		bytes = readFileSync(await downloaded.path())
		expect(bytes.length).toBeGreaterThan(100_000)
	}
	await picker.getByRole('button', { name: 'OK' }).click()
	await expect(restore.getByRole('textbox', { name: /Backup files/ })).toHaveValue(backupFile)
	if (bytes) {
		// …and uploaded back under another name (going on after a lost connection), which reads its backup sets straight away.
		const uploaded = `e2e-upload-${Date.now()}.bak`
		let lost = 0
		if (!inApp) {
			await page.route('**/api/shares/upload*', route =>
				route.request().method() === 'PUT' && lost++ === 0 ? route.abort('connectionreset') : route.fallback()
			)
		}
		await restore
			.locator('input[type=file]')
			.setInputFiles({ name: uploaded, mimeType: 'application/octet-stream', buffer: bytes })
		await expect(restore.getByRole('textbox', { name: /Backup files/ })).toHaveValue(
			`/var/opt/mssql/backup/${uploaded}`
		)
		if (!inApp) {
			expect(lost, 'sent again after the lost connection').toBe(2)
			await page.unroute('**/api/shares/upload*')
		}
	} else await restore.getByRole('button', { name: 'Read backup sets' }).click()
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
	// Verify backup media first (RESTORE VERIFYONLY in its own window), then come back to the dialog.
	await restore.getByRole('button', { name: 'Verify backup media' }).click()
	const verifying = queryWindow(page)
	await expect(verifying.getByRole('status')).toContainText('Query executed successfully', { timeout: 60_000 })
	await verifying.getByRole('tab', { name: 'Messages' }).click()
	await expect(verifying.getByRole('tabpanel', { name: 'Messages' })).toContainText('is valid')
	await page.getByRole('tab', { name: /^Restore Database/ }).click()
	await restore.getByRole('button', { name: 'Restore', exact: true }).click()
	const restoring = queryWindow(page)
	await expect(restoring.getByRole('status')).toContainText('Query executed successfully', { timeout: 60_000 })
	await restoring.getByRole('tab', { name: 'Messages' }).click()
	await expect(restoring.getByRole('tabpanel', { name: 'Messages' })).toContainText(
		'RESTORE DATABASE successfully processed'
	)
	await write(page, restoring, `DROP DATABASE [${copy}];`)
	await restoring.getByRole('button', { name: /Execute/ }).click()
	await expect(restoring.getByRole('status')).toContainText('Query executed successfully')
})

test('a folder typed in the file browser stays when the server answers late', async ({ page }) => {
	test.skip(inApp, 'changes what a browser does')
	let late = 0
	await page.routeWebSocket(/\/ws$/, ws => {
		const server = ws.connectToServer()
		server.onMessage(message => {
			if (late) setTimeout(() => ws.send(message), late)
			else ws.send(message)
		})
	})
	await signIn(page)
	await connectServer(page, `E2E late ${Date.now()}`)
	await expect(queryWindow(page).getByRole('status')).toContainText('Ready', { timeout: 20_000 })
	await page
		.getByRole('tree', { name: 'Object Explorer' })
		.getByRole('button', { name: /^Databases$/ })
		.first()
		.click({ button: 'right' })
	late = 2000
	await page.getByRole('menuitem', { name: 'Restore Database…' }).click()
	await page.getByRole('form', { name: 'Restore Database' }).getByRole('button', { name: 'Browse…' }).click()
	const picker = page.getByRole('dialog', { name: 'Locate file on the server' })
	const folder = picker.getByLabel('Folder', { exact: true })
	await folder.fill('/var/opt/mssql')
	// The server's own folder is listed meanwhile; what was typed waits for Enter.
	await expect(picker.getByRole('table')).toBeVisible({ timeout: 20_000 })
	await expect(folder).toHaveValue('/var/opt/mssql')
	await folder.press('Enter')
	await expect(picker.getByRole('row', { name: /^data/ })).toBeVisible({ timeout: 20_000 })
	await expect(folder).toHaveValue('/var/opt/mssql')
})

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

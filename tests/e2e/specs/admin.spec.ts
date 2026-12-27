import { expect } from '@playwright/test'
import { closeTab, contextMenu, newQuery, openDatabase, queryWindow, serverTest, write } from './helpers'

serverTest('a new database, as a script', async ({ page, tree }) => {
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
	const createScript = queryWindow(page).locator('.cm-content')
	await expect(createScript).toContainText('CREATE DATABASE [E2ENewDb]')
	await expect(createScript).toContainText('E2ENewDb_log.ldf')
	await closeTab(page)
	await page.getByRole('tab', { name: 'New Database' }).click()
	await closeTab(page)
})

serverTest('a login is scripted, made and deleted', async ({ page, tree }) => {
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
	const loginScript = queryWindow(page).locator('.cm-content')
	await expect(loginScript).toContainText(`CREATE LOGIN [${loginName}]`)
	await expect(loginScript).not.toContainText('E2e-Passw0rd')
	await expect(loginScript).toContainText(`EXEC [tempdb].sys.sp_executesql N'CREATE USER [${loginName}]`)
	await closeTab(page)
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
})

serverTest('a credential is scripted, made and deleted', async ({ page, tree }) => {
	await tree
		.getByRole('button', { name: /^Security$/ })
		.last()
		.click()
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
	const credentialScript = queryWindow(page).locator('.cm-content')
	await expect(credentialScript).toContainText(
		`CREATE CREDENTIAL [${credentialName}] WITH IDENTITY = N'e2e_identity', SECRET = <secret>;`
	)
	await expect(credentialScript).not.toContainText('E2e-Cr3d-Secret')
	await closeTab(page)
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
})

serverTest('a user is made, its effective permissions shown, and deleted', async ({ page, tree }) => {
	// New User in SsmwFixtures (lazy chunk): one without login, scripted, created, then deleted again.
	await openDatabase(tree)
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
	await expect(queryWindow(page).locator('.cm-content')).toContainText(`CREATE USER [${userName}] WITHOUT LOGIN;`)
	await closeTab(page)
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
	await closeTab(page)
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
})

serverTest('a role is made, gets a permission, and is deleted', async ({ page, tree }) => {
	await openDatabase(tree)
	await tree
		.getByRole('button', { name: /^Security$/ })
		.first()
		.click()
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
	await expect(queryWindow(page).locator('.cm-content')).toContainText(`CREATE ROLE [${roleName}] AUTHORIZATION [dbo];`)
	await closeTab(page)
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
	await expect(queryWindow(page).locator('.cm-content')).toContainText(
		`GRANT SELECT ON SCHEMA::[dbo] TO [${roleName}];`
	)
	await closeTab(page)
	await page.getByRole('tab', { name: `Securables · SsmwFixtures.${roleName}` }).click()
	await securables.getByRole('button', { name: /^Save/ }).click()
	await expect(securables.getByText(`Permissions of ${roleName} saved.`)).toBeVisible({ timeout: 15_000 })
	await expect(securables.getByLabel('SELECT from dbo: state')).toHaveValue('grant')
	await closeTab(page)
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
})

serverTest('permissions on a table go down to its columns', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	const table = `e2e_perm_${Date.now()}`
	await write(
		page,
		window,
		`CREATE TABLE dbo.${table} (id int, secret int); CREATE ROLE ${table}_r; GRANT SELECT ON dbo.${table} TO ${table}_r;`
	)
	await page.keyboard.press('F5')
	await expect(window.getByRole('status')).toContainText('Query executed', { timeout: 20_000 })
	await tree
		.getByRole('button', { name: /Tables$/ })
		.first()
		.click()
	await contextMenu(page, tree.getByRole('button', { name: new RegExp(`^dbo\\.${table}`) }), 'Permissions')
	const permissions = page.getByRole('form', { name: 'Permissions' })
	await expect(permissions.getByRole('heading')).toHaveText(`Permissions · SsmwFixtures.dbo.${table}`)
	await expect(permissions.getByLabel('SELECT from dbo: state')).toHaveValue('grant', { timeout: 15_000 })
	// One column without what the table has.
	await permissions.getByLabel('On the whole object or a column').selectOption('secret')
	const state = permissions.getByLabel('SELECT from dbo: state')
	await expect(state.locator('option:checked')).toHaveText('As the whole object (Grant)')
	await state.selectOption('revoke')
	await permissions.getByRole('button', { name: 'Open as script' }).click()
	await expect(queryWindow(page).locator('.cm-content')).toContainText(
		`REVOKE SELECT ON OBJECT::[dbo].[${table}] ([secret]) FROM [${table}_r] AS [dbo];`
	)
	await closeTab(page)
	await page.getByRole('tab', { name: `Permissions · SsmwFixtures.dbo.${table}` }).click()
	await permissions.getByRole('button', { name: /^Save/ }).click()
	await expect(permissions.getByText(`Permissions on dbo.${table} saved.`)).toBeVisible({ timeout: 15_000 })
	await expect(permissions.getByLabel('SELECT from dbo: state')).toHaveValue('revoke')
	await expect(permissions.locator('.column-grants')).toContainText('secret SELECT: Revoke')
	// Someone else is added from the list.
	await permissions.getByLabel('User or role to add').fill('public')
	await permissions.getByRole('button', { name: 'Add', exact: true }).click()
	await expect(permissions.getByLabel('SELECT: state')).toHaveValue('none')
	await closeTab(page)
	await write(page, queryWindow(page), `DROP TABLE dbo.${table}; DROP ROLE ${table}_r;`)
	await page.keyboard.press('F5')
	await expect(queryWindow(page).getByRole('status')).toContainText('Query executed', { timeout: 20_000 })
})

serverTest('a server role gets a permission on the server', async ({ page, name, tree }) => {
	await tree
		.getByRole('button', { name: /^Security$/ })
		.first()
		.click()
	await tree
		.getByRole('button', { name: /^Server Roles/ })
		.first()
		.click({ button: 'right' })
	await page.getByRole('menuitem', { name: 'New Server Role…' }).click()
	const newRole = page.getByRole('form', { name: 'New Server Role' })
	const role = `e2e_server_role_${Date.now()}`
	await newRole.getByLabel('Role name').fill(role)
	await newRole.getByRole('button', { name: 'Create role' }).click()
	await page.getByRole('button', { name: 'Securables', exact: true }).click({ timeout: 15_000 })
	const securables = page.getByRole('form', { name: 'Securables' })
	await expect(securables.getByRole('heading')).toHaveText(`Securables · ${role}`)
	await securables.getByRole('button', { name: 'Add', exact: true }).click()
	await securables.getByLabel('VIEW SERVER STATE: state').selectOption('grant')
	await securables.getByRole('button', { name: /^Save/ }).click()
	await expect(securables.getByText(`Permissions of ${role} saved.`)).toBeVisible({ timeout: 15_000 })
	await expect(securables.getByLabel('VIEW SERVER STATE from sa: state')).toHaveValue('grant')
	await closeTab(page)
	// The same entry from the server's side.
	await contextMenu(page, tree.getByRole('button', { name: new RegExp(`^${name}`) }), 'Permissions')
	const server = page.getByRole('form', { name: 'Permissions' })
	await expect(server.getByRole('heading')).toHaveText('Server permissions')
	await server.getByRole('button', { name: `Server role ${role}` }).click({ timeout: 15_000 })
	await expect(server.getByLabel('VIEW SERVER STATE from sa: state')).toHaveValue('grant')
	await closeTab(page)
	await tree
		.getByRole('button', { name: /^Server Roles/ })
		.first()
		.click()
	await contextMenu(page, tree.getByRole('button', { name: new RegExp(`^${role}`) }), 'Delete…')
	await page.getByRole('button', { name: 'Delete role' }).click()
	await expect(tree.getByRole('button', { name: new RegExp(`^${role}`) })).toHaveCount(0, { timeout: 15_000 })
})

serverTest('a schema is made and deleted', async ({ page, tree }) => {
	await openDatabase(tree)
	await tree
		.getByRole('button', { name: /^Security$/ })
		.first()
		.click()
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
	await expect(queryWindow(page).locator('.cm-content')).toContainText(
		`CREATE SCHEMA [${schemaName}] AUTHORIZATION [dbo];`
	)
	await closeTab(page)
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
})

serverTest('a table moves to another schema', async ({ page, tree }) => {
	const window = await newQuery(page, tree)
	const table = `e2e_move_${Date.now()}`
	await write(page, window, `CREATE TABLE dbo.${table} (id int);`)
	await page.keyboard.press('F5')
	await expect(window.getByRole('status')).toContainText('Query executed', { timeout: 20_000 })
	await tree
		.getByRole('button', { name: /Tables$/ })
		.first()
		.click()
	await contextMenu(
		page,
		tree.getByRole('button', { name: new RegExp(`^dbo\\.${table}`) }),
		'Move to Another Schema…'
	)
	const move = page.getByRole('form', { name: 'Move to another schema' })
	await expect(move.getByRole('checkbox', { name: `Move ${table}` })).toBeChecked({ timeout: 15_000 })
	await expect(move.getByRole('button', { name: 'Move', exact: true })).toBeDisabled()
	await expect(move).toContainText('Choose the schema to move to.')
	await move.getByRole('combobox', { name: /^Schema/ }).selectOption('audit')
	await move.getByRole('button', { name: 'Open as script' }).click()
	await expect(queryWindow(page).locator('.cm-content')).toContainText(
		`ALTER SCHEMA [audit] TRANSFER OBJECT::[dbo].[${table}];`
	)
	await closeTab(page)
	await page.getByRole('tab', { name: /^Move to another schema/ }).click()
	await move.getByRole('button', { name: 'Move', exact: true }).click()
	await page.getByRole('alertdialog').getByRole('button', { name: 'Move', exact: true }).click()
	await expect(move).toContainText('Moved to the schema audit.', { timeout: 15_000 })
	await expect(move.getByRole('checkbox', { name: `Move ${table}` })).toHaveCount(0)
	// The tree shows it in its new schema by itself.
	await expect(tree.getByRole('button', { name: new RegExp(`^audit\\.${table}`) })).toBeVisible({ timeout: 15_000 })
	await closeTab(page)
	await write(page, queryWindow(page), `DROP TABLE audit.${table};`)
	await page.keyboard.press('F5')
	await expect(queryWindow(page).getByRole('status')).toContainText('Query executed', { timeout: 20_000 })
})

serverTest('server configuration, as a script', async ({ page, name, tree }) => {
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
	await expect(queryWindow(page).locator('.cm-content')).toContainText(
		"EXEC sys.sp_configure N'cost threshold for parallelism', 51;"
	)
	await closeTab(page)
	await page.getByRole('tab', { name: /^Configuration · / }).click()
	await closeTab(page)
})

serverTest('jobs are enabled and disabled', async ({ page, name, tree }) => {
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
	await expect(queryWindow(page).locator('.cm-content')).toContainText('sp_start_job')
	await closeTab(page)
	await page.getByRole('button', { name: /^Close Job Activity Monitor/ }).click()
})

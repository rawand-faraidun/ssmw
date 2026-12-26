import { expect, test } from '@playwright/test'
import { connectServer, deleteServer, disconnect, expectServer, goToServers, menu, serverCard, signIn } from './helpers'

test('panes hide, show and resize, and the layout is remembered', async ({ page }) => {
	await signIn(page)
	const name = `Layout ${Date.now()}`
	await connectServer(page, name)
	const explorer = page.getByRole('complementary', { name: 'Object Explorer' })
	const properties = page.getByRole('complementary', { name: 'Properties' })

	// Properties start hidden, to leave the width to the documents.
	await expect(properties).toBeHidden()
	await page.getByRole('button', { name: 'Hide Object Explorer' }).click()
	await expect(explorer).toBeHidden()
	await page.keyboard.press('F8')
	await expect(explorer).toBeVisible()
	await page.keyboard.press('F4')
	await expect(properties).toBeVisible()
	await page.getByRole('button', { name: 'Hide Properties' }).click()
	await expect(properties).toBeHidden()
	await menu(page, 'View', 'Properties')
	await expect(properties).toBeVisible()

	const before = (await explorer.boundingBox())?.width ?? 0
	const splitter = page.getByRole('separator', { name: 'Resize Object Explorer' })
	const box = await splitter.boundingBox()
	if (!box) throw new Error('splitter not laid out')
	await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
	await page.mouse.down()
	await page.mouse.move(box.x + 120, box.y + box.height / 2, { steps: 5 })
	await page.mouse.up()
	const after = (await explorer.boundingBox())?.width ?? 0
	expect(after).toBeGreaterThan(before + 80)

	// The servers page has no side panes; a reload starts there, the remembered layout shows with the server.
	// Alt+1…9 switch workspaces.
	const servers = page.getByRole('heading', { name: 'Connect to Server' })
	await page.keyboard.press('Alt+1')
	await expect(servers).toBeVisible()
	await expect(explorer).toBeHidden()
	await page.keyboard.press('Alt+2')
	await expectServer(page, name)

	// A second server brings the tabs of the servers; arrow keys move along them.
	await goToServers(page)
	const second = `${name} B`
	await connectServer(page, second)
	const tabs = page.getByRole('tablist', { name: 'Servers' })
	await expect(tabs.getByRole('tab', { name: second, exact: true, selected: true })).toBeVisible()
	await tabs.getByRole('tab', { name: second, exact: true }).press('ArrowLeft')
	await expect(tabs.getByRole('tab', { name, exact: true, selected: true })).toBeFocused()
	await tabs.getByRole('tab', { name, exact: true }).press('ArrowLeft')
	await expect(tabs.getByRole('tab', { name: 'Servers', selected: true })).toBeFocused()

	page.once('dialog', d => d.accept())
	await page.reload()
	await expect(servers).toBeVisible({ timeout: 15_000 })
	await expect(explorer).toBeHidden()
	await page.getByRole('button', { name: `Connect to ${name}`, exact: true }).click()
	await expect(explorer).toBeVisible({ timeout: 20_000 })
	expect(Math.abs(((await explorer.boundingBox())?.width ?? 0) - after)).toBeLessThan(2)

	// Disconnecting closes its windows: it asks first, in the page, naming the server.
	await explorer.getByRole('button', { name: 'Disconnect' }).click()
	await expect(page.getByRole('alertdialog')).toContainText(name)
	await page.keyboard.press('Escape')
	await disconnect(page)
	await deleteServer(page, second)
	await expect(serverCard(page, second)).toHaveCount(0)
	await deleteServer(page, name)
	await expect(serverCard(page, name)).toHaveCount(0)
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

test('the theme is kept with the user, not just in this browser', async ({ page }) => {
	await signIn(page)
	const html = page.locator('html')
	const choose = async (name: string) => {
		await page.getByRole('button', { name: 'Theme', exact: true }).click()
		await page.getByRole('menuitemcheckbox', { name }).click()
	}
	await choose('Dark')
	await expect(html).toHaveAttribute('data-theme', 'dark')
	// Saved a moment after the change; then forget this browser's copy: the server's brings it back.
	await page.waitForTimeout(1_500)
	await page.evaluate(() => localStorage.clear())
	page.once('dialog', d => d.accept())
	await page.reload()
	await expect(page.locator('.statusbar')).toContainText('Ready', { timeout: 15_000 })
	await expect(html).toHaveAttribute('data-theme', 'dark')
	await page.getByRole('button', { name: 'Theme', exact: true }).click()
	await expect(page.getByRole('menuitemcheckbox', { name: 'Dark' })).toHaveAttribute('aria-checked', 'true')
	await page.keyboard.press('Escape')

	await choose('System')
	await expect(html).not.toHaveAttribute('data-theme', /./)
	await page.waitForTimeout(1_500)
})

test('a template opens in a query window and Ctrl+Shift+M fills in its parameters', async ({ page }) => {
	await signIn(page)
	await connectServer(page, `Browse ${Date.now()}`)
	await menu(page, 'Tools', 'Template Browser')
	const browser = page.getByRole('region', { name: 'Template Browser' })
	await browser.getByLabel('Filter templates').fill('table create')
	const row = browser.locator('tr', { hasText: 'Create Table' }).first()
	await row.getByRole('button', { name: 'Open' }).click()
	const window = page.locator('.query-window').last()
	await expect(window.locator('.cm-content')).toContainText('<table_name, sysname, Orders>', { timeout: 20_000 })
	await window.locator('.cm-content').click()
	await page.keyboard.press('Control+Shift+KeyM')
	const dialog = page.getByRole('dialog', { name: 'Specify Values for Template Parameters' })
	await expect(dialog.getByLabel('Value of schema_name')).toHaveValue('dbo')
	await dialog.getByLabel('Value of table_name').fill('Invoices')
	await dialog.getByRole('button', { name: 'OK' }).click()
	await expect(dialog).toHaveCount(0)
	await expect(window.locator('.cm-content')).toContainText('CREATE TABLE [dbo].[Invoices] (')
	await expect(window.locator('.cm-content')).toContainText('[PK_Invoices]')
	await expect(window.locator('.cm-content')).not.toContainText('<table_name')
	// Snippets come with the completion list where a statement can start; Tab moves between their fields. Again if the
	// database's objects arrived meanwhile (the list reopens).
	const suggestions = window.locator('.cm-tooltip-autocomplete')
	await expect(async () => {
		await page.keyboard.press('ControlOrMeta+a')
		await page.keyboard.press('Backspace')
		await page.keyboard.type('createta')
		await expect(suggestions.locator('[aria-selected="true"]')).toContainText('createtable', { timeout: 3_000 })
		await page.keyboard.press('Enter')
		await expect(window.locator('.cm-content')).toContainText('CREATE TABLE schema.table (', { timeout: 1_000 })
	}).toPass({ timeout: 20_000 })
	await page.keyboard.type('sales')
	await expect(window.locator('.cm-content')).toContainText('CREATE TABLE sales.table (')
	// SQLCMD mode shades its directive lines and marks variables.
	await page.keyboard.press('Escape')
	await page.keyboard.press('ControlOrMeta+a')
	await page.keyboard.type(':setvar Who world')
	await page.keyboard.press('Escape')
	await page.keyboard.press('Enter')
	await page.keyboard.type("SELECT N'$(Who)';")
	await page.keyboard.press('Escape')
	await expect(window.locator('.cm-sqlcmd-directive')).toHaveCount(0)
	await menu(page, 'Query', 'SQLCMD mode')
	await expect(window.locator('.cm-sqlcmd-directive')).toHaveCount(1)
	await expect(window.locator('.cm-sqlcmd-variable')).toHaveText('$(Who)')
	// On, it is a chip in the toolbar that turns it off.
	await window.getByRole('button', { name: 'SQLCMD mode' }).click()
	await expect(window.locator('.cm-sqlcmd-variable')).toHaveCount(0)
})

test('a long run that finishes while the page is in the background notifies', async ({ page }) => {
	// A stand-in for the browser's notifications and visibility (headless has neither).
	await page.addInitScript(() => {
		const seen: string[][] = []
		Object.assign(window, { ssmwNotes: seen, ssmwHidden: false })
		class FakeNotification {
			static permission = 'granted'
			static requestPermission() {
				return Promise.resolve('granted')
			}
			constructor(title: string, options?: { body?: string }) {
				seen.push([title, options?.body ?? ''])
			}
		}
		Object.defineProperty(window, 'Notification', { value: FakeNotification })
		Object.defineProperty(Document.prototype, 'hidden', {
			get: () => (window as unknown as { ssmwHidden: boolean }).ssmwHidden
		})
	})
	await signIn(page)
	await connectServer(page, `Notify ${Date.now()}`)
	await page.getByRole('button', { name: 'New Query' }).click()
	const query = page.locator('.query-window').last()
	await query.locator('.cm-content').click()
	await page.keyboard.type("WAITFOR DELAY '00:00:10.5'; PRINT 'done';")
	await query.getByRole('button', { name: /Execute/ }).click()
	await page.evaluate(() => {
		Object.assign(window, { ssmwHidden: true })
	})
	const notes = () => page.evaluate(() => (window as unknown as { ssmwNotes: string[][] }).ssmwNotes)
	await expect.poll(notes, { timeout: 30_000 }).toHaveLength(1)
	const [[title, body]] = await notes()
	expect(title).toMatch(/finished$/)
	expect(body).toBe('Completed successfully.')
})

test('the menu bar works with the keyboard, and zooming changes the size of everything', async ({ page }) => {
	await signIn(page)
	const rootSize = () => page.evaluate(() => Number.parseFloat(getComputedStyle(document.documentElement).fontSize))
	expect(await rootSize()).toBeCloseTo(81, 1)
	// F10 goes to the names, the arrows along them and into a menu; Left and Right move to the menu beside it.
	await page.keyboard.press('F10')
	const name = (text: string) => page.locator('.menubar').getByRole('menuitem', { name: text, exact: true })
	await expect(name('File')).toBeFocused()
	await page.keyboard.press('ArrowRight')
	await page.keyboard.press('ArrowDown')
	await expect(page.getByRole('menu', { name: 'Edit' })).toBeVisible()
	await page.keyboard.press('ArrowRight')
	await expect(page.getByRole('menu', { name: 'View' })).toBeVisible()
	// Into a submenu and out again with the keys.
	await page.getByRole('menuitem', { name: 'Zoom' }).focus()
	await page.keyboard.press('ArrowRight')
	await expect(page.getByRole('menu', { name: 'Zoom' }).getByRole('menuitem').first()).toBeFocused()
	await page.keyboard.press('ArrowLeft')
	await expect(page.getByRole('menuitem', { name: 'Zoom' })).toBeFocused()
	await page.keyboard.press('Escape')
	await expect(name('View')).toBeFocused()

	// 100% is 81% of the design size: 125% is 101.25px to the rem, 110% is 89.1px.
	await menu(page, 'View', 'Zoom', '125%')
	await expect.poll(rootSize).toBeCloseTo(101.25, 1)
	await page.reload()
	await expect.poll(rootSize).toBeCloseTo(101.25, 1)
	await page.keyboard.press('Control+Alt+-')
	await expect.poll(rootSize).toBeCloseTo(89.1, 1)
	await page.keyboard.press('Control+Alt+0')
	await expect.poll(rootSize).toBeCloseTo(81, 1)
	await page.waitForTimeout(1_500)
})

test('another language: from the browser, chosen in the menu, and remembered', async ({ page, browser }) => {
	// Nobody chose one: the browser's language, from the sign-in page on.
	const kurdish = await browser.newContext({ locale: 'ckb-IQ' })
	const first = await kurdish.newPage()
	await first.goto('/')
	await expect(first.locator('html[lang="ckb"][dir="rtl"]')).toBeVisible()
	await expect(first.getByRole('button', { name: 'چوونەژوورەوە' })).toBeVisible()
	await kurdish.close()

	await signIn(page)
	const html = page.locator('html')
	await expect(html).toHaveAttribute('lang', 'en')
	await page.locator('#menu-Language').click()
	await page.getByRole('menuitemcheckbox', { name: 'کوردی' }).click()
	await expect(html).toHaveAttribute('lang', 'ckb')
	try {
		await expect(page.getByRole('heading', { name: 'پەیوەستبوون بە سێرڤەر' })).toBeVisible()
		// Right to left: the rail is at the right, and Left goes on to the next menu.
		const rail = await page.locator('.rail').boundingBox()
		expect(rail?.x).toBeGreaterThan(600)
		await page.keyboard.press('F10')
		await page.keyboard.press('ArrowLeft')
		await expect(page.locator('#menu-Edit')).toBeFocused()
		await page.keyboard.press('Escape')
		// When its texts don't load, the page says so in English, and doesn't start again and again.
		await page.route('**/locales/ckb.json', route => route.abort())
		await page.reload()
		await expect(page.locator('.toasts')).toContainText("couldn't be loaded")
		await expect(html).toHaveAttribute('lang', 'en')
		await page.unroute('**/locales/ckb.json')
		await page.reload()
		await expect(html).toHaveAttribute('lang', 'ckb')
	} finally {
		// The choice is the user's, on the server: the other tests read English.
		await page.locator('#menu-Language').click()
		await page.getByRole('menuitemcheckbox', { name: 'English' }).click()
		await expect(html).toHaveAttribute('lang', 'en')
	}
	await expect(page.getByRole('heading', { name: 'Connect to Server' })).toBeVisible()
})

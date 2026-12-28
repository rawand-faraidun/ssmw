import AxeBuilder from '@axe-core/playwright'
import { expect, type Locator, type Page, test } from '@playwright/test'
import { contextMenu, goToServers, menu, newQuery, newServer, openTables, serverTest, write } from './helpers'

// Every page is looked at by axe: names and roles for screen readers, and contrast in each theme. The app shows the same
// pages, so these run in browsers only. Keys have tests of their own, with what they do.

const LEVELS = ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa', 'best-practice']
/**
 * `region`: the bars that resize the panes are between the landmarks, not in one.
 * `target-size`: a check box is chosen with its whole line, which axe doesn't count; with a finger they are larger.
 */
const LEFT_OUT = ['region', 'target-size']
const THEMES = ['light', 'dark', 'contrast']

/** A table in a diagram is called by its name alone; its columns are its description. */
const named = (rule: string, html: string) => rule === 'label-content-name-mismatch' && html.includes('diagram-table')

/** What is wrong on the page as it is, a line for each kind and place. */
async function look(page: Page, where: string): Promise<string[]> {
	await expect(page.getByText('Loading…', { exact: true }).filter({ visible: true })).toHaveCount(0, {
		timeout: 30_000
	})
	const root = page.locator('html')
	const theme = (await root.getAttribute('data-theme')) ?? 'light'
	const found: string[] = []
	for (const now of THEMES) {
		await root.evaluate((element, now) => element.setAttribute('data-theme', now), now)
		// Colors fade from one to the other.
		await page.waitForTimeout(250)
		const axe = new AxeBuilder({ page }).options({ iframes: false })
		const { violations } = await (now === THEMES[0]
			? axe.withTags(LEVELS).disableRules(LEFT_OUT)
			: axe.withRules(['color-contrast'])
		).analyze()
		for (const { id, nodes } of violations)
			for (const { target, any } of nodes.filter(node => !named(id, node.html)).slice(0, 4))
				found.push(`${where} · ${now} · ${id} · ${target.flat().join(' ')} · ${any[0]?.message ?? ''}`)
	}
	await root.evaluate((element, theme) => element.setAttribute('data-theme', theme), theme)
	return found
}

const report = (found: string[]) => expect([...new Set(found)].join('\n')).toBe('')

/** Menu items that open a page or ask first; others act at once. */
const OPENS =
	/…$|^(Properties|Permissions|Design|Activity Monitor|Database Diagram|Database Encryption|Query Store|.* Log|.*Reports?)$/
const ACTS = /^(Delete|Rename|Disconnect|New Query|Filter|Open file|Choose)/

/** The items of a menu that can be chosen, without their keys. */
const listed = (list: Locator) =>
	list.evaluate(menu =>
		[...menu.querySelectorAll<HTMLButtonElement>(':scope [role=menuitem]')]
			.filter(item => !item.disabled && item.getAttribute('aria-disabled') !== 'true')
			.map(item => {
				const copy = item.cloneNode(true) as HTMLElement
				for (const other of copy.querySelectorAll('.menu-keys, svg')) other.remove()
				return { name: (copy.textContent ?? '').trim(), more: item.hasAttribute('aria-haspopup') }
			})
	)

/** Opens each page that a node of the tree leads to, looks at it, and closes it. */
async function pagesOf(page: Page, node: Locator): Promise<string[]> {
	const found: string[] = []
	const lists = page.getByRole('menu')
	await node.click({ button: 'right' })
	await expect(lists).toHaveCount(1)
	const title = (await node.textContent())?.trim().slice(0, 30) ?? ''
	const paths: string[][] = []
	const inside: string[] = []
	for (const { name, more } of await listed(lists.first())) {
		if (more) inside.push(name)
		else paths.push([name])
	}
	await page.keyboard.press('Escape')
	for (const name of inside) {
		await contextMenu(page, node, name)
		await expect(lists).toHaveCount(2)
		for (const item of await listed(lists.last())) if (!item.more) paths.push([name, item.name])
		await page.keyboard.press('Escape')
		await page.keyboard.press('Escape')
		await expect(lists).toHaveCount(0)
	}
	for (const path of paths) {
		const name = path[path.length - 1]
		if (!OPENS.test(name) || ACTS.test(name)) continue
		const before = await page.locator('.tab-close').count()
		await contextMenu(page, node, ...path)
		const dialog = page.locator('[aria-modal=true]')
		await expect(async () => {
			expect((await page.locator('.tab-close').count()) - before + (await dialog.count())).toBeGreaterThan(0)
		}).toPass({ timeout: 20_000 })
		found.push(...(await look(page, `${title} › ${name}`)))
		if ((await dialog.count()) > 0) await page.keyboard.press('Escape')
		else await page.locator('.tab.is-active .tab-close').click()
		const question = page.getByRole('alertdialog')
		if ((await question.count()) > 0) await question.getByRole('button').last().click()
	}
	return found
}

test('sign-in and the servers page', async ({ page }) => {
	await page.goto('/')
	await expect(page.getByRole('button', { name: 'Sign in' })).toBeVisible()
	report(await look(page, 'Sign-in'))
})

serverTest(
	'servers, settings and what the menus open',
	async ({ page }) => {
		const found: string[] = []
		await goToServers(page)
		found.push(...(await look(page, 'Servers')))
		await newServer(page, 'A11y')
		found.push(...(await look(page, 'New server')))
		await page.keyboard.press('F1')
		await expect(page.getByRole('dialog', { name: 'Command palette' })).toBeVisible()
		found.push(...(await look(page, 'Command palette')))
		await page.keyboard.press('Escape')
		await menu(page, 'File', 'Settings')
		const settings = page.getByRole('region', { name: 'Settings' })
		const pages = settings.getByRole('navigation').getByRole('button')
		await expect(pages.last()).toBeVisible()
		expect(await pages.count()).toBeGreaterThan(4)
		for (const item of await pages.all()) {
			const name = (await item.textContent())?.trim() ?? ''
			await item.click()
			found.push(...(await look(page, `Settings › ${name}`)))
		}
		report(found)
	},
	300_000
)

serverTest(
	'a query window with results, messages and a plan',
	async ({ page, tree }) => {
		const found: string[] = []
		const window = await newQuery(page, tree)
		await write(
			page,
			window,
			"SELECT TOP (5) name, object_id, NULL AS nothing FROM sys.objects; PRINT N'done'; SELECT 1/0;"
		)
		await menu(page, 'Query', 'Include actual plan')
		await window.getByRole('button', { name: /^Execute/ }).click()
		await expect(window.getByRole('status')).toContainText('errors', { timeout: 30_000 })
		for (const name of ['Results', 'Messages', 'Execution plan']) {
			await window.getByRole('tab', { name: new RegExp(`^${name}`, 'i') }).click()
			found.push(...(await look(page, name)))
		}
		await menu(page, 'Query', 'Query options…')
		found.push(...(await look(page, 'Query options')))
		await page.keyboard.press('Escape')
		await menu(page, 'View', 'Properties')
		found.push(...(await look(page, 'Properties')))
		await menu(page, 'View', 'Properties')
		for (const name of ['History', 'Scripts', 'Activity']) {
			const place = page.getByRole('navigation', { name: 'SSMW' }).getByRole('button', { name })
			await place.click()
			found.push(...(await look(page, name)))
		}
		report(found)
	},
	300_000
)

serverTest(
	'the pages of a server and its folders',
	async ({ page, name, tree }) => {
		const found = await pagesOf(page, tree.getByRole('button', { name: new RegExp(`^${name}`) }))
		for (const folder of [/^Databases$/, /^Security$/, /^Server Objects$/, /^Management$/, /^SQL Server Agent/])
			await tree.getByRole('button', { name: folder }).first().click()
		for (const node of [
			/^Databases$/,
			/^Logins/,
			/^Server Roles/,
			/^Credentials/,
			/^Linked Servers/,
			/^Database Mail/,
			/^Resource Governor/,
			/^Extended Events/,
			/^Jobs/,
			/^Alerts/,
			/^Operators/,
			/^Proxies/
		]) {
			const button = tree.getByRole('button', { name: node }).first()
			if ((await button.count()) > 0) found.push(...(await pagesOf(page, button)))
		}
		report(found)
	},
	900_000
)

serverTest(
	'the pages of a database and its objects',
	async ({ page, tree }) => {
		await openTables(tree)
		const found = await pagesOf(page, tree.getByRole('button', { name: /^SsmwFixtures/ }).first())
		await tree
			.getByRole('button', { name: /^Security$/ })
			.first()
			.click()
		for (const node of [/^Tables/, /^sales\.Customer/, /^Schemas/, /^Users/, /^Database Roles/]) {
			const button = tree.getByRole('button', { name: node }).first()
			if ((await button.count()) > 0) found.push(...(await pagesOf(page, button)))
		}
		report(found)
	},
	900_000
)

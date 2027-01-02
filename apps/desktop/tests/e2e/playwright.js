// The part of Playwright the browser tests use (`tests/e2e/specs`), inside the page of the real app: the web view has no
// driver on macOS, and this way one set of tests covers both products. `cargo xtask desktop e2e` puts it in the place of
// `@playwright/test` and of `node:fs`. Clicks are events of the page; keys are real ones, pressed by the app.

const ask = what => window.__TAURI_INTERNALS__.invoke('smoke', { ask: what })
const sleep = ms => new Promise(done => setTimeout(done, ms))
/** Lets the page go on, without a timer: macOS slows those of a window that is covered down to one a second. */
const turn = () =>
	new Promise(done => {
		const { port1, port2 } = new MessageChannel()
		port1.onmessage = () => done()
		port2.postMessage(null)
	})
const mac = () => window.ssmwApp.system === 'macos'

/* ------------------------------------------------------------------------------------------------ what is on the page */

const squash = text => text.replace(/\s+/g, ' ').trim()

/** Every match below `root`, also inside the editor's shadow root. */
const deep = (root, selector) => {
	const found = [...root.querySelectorAll(selector)]
	for (const host of root.querySelectorAll('*')) {
		if (host.shadowRoot) found.push(...deep(host.shadowRoot, selector))
	}
	return found
}
const inOrder = elements =>
	[...new Set(elements)].sort((a, b) => (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_PRECEDING ? 1 : -1))
const parentOf = element => element.parentElement ?? element.getRootNode().host ?? null
const isVisible = element => {
	if (!element.isConnected || !element.checkVisibility({ visibilityProperty: true })) return false
	const box = element.getBoundingClientRect()
	return box.width > 0 && box.height > 0
}
const isExposed = element => {
	if (!element.checkVisibility({ visibilityProperty: true })) return false
	for (let e = element; e; e = parentOf(e)) if (e.getAttribute('aria-hidden') === 'true') return false
	return true
}

const IMPLICIT = {
	button: 'button, summary, input[type=button], input[type=submit], input[type=reset]',
	cell: 'td',
	checkbox: 'input[type=checkbox]',
	columnheader: 'thead th, th[scope=col]',
	combobox: 'select:not([multiple]):not([size])',
	complementary: 'aside',
	dialog: 'dialog',
	form: 'form',
	group: 'fieldset, details',
	heading: 'h1, h2, h3, h4, h5, h6',
	link: 'a[href]',
	list: 'ul, ol',
	listbox: 'select[multiple], select[size]',
	listitem: 'li',
	navigation: 'nav',
	option: 'option',
	radio: 'input[type=radio]',
	region: 'section',
	row: 'tr',
	rowheader: 'th[scope=row]',
	separator: 'hr',
	status: 'output',
	table: 'table',
	textbox: 'input:not([type]), input[type=text], input[type=password], input[type=email], input[type=url], textarea'
}
const FROM_CONTENT =
	/^(button|cell|checkbox|columnheader|gridcell|heading|link|menuitem|menuitemcheckbox|menuitemradio|option|radio|row|rowheader|switch|tab|tooltip|treeitem)$/

const words = node => {
	if (node.nodeType === Node.TEXT_NODE) return node.data
	if (node.nodeType !== Node.ELEMENT_NODE) return ''
	if (node.getAttribute('aria-hidden') === 'true') return ''
	const display = getComputedStyle(node).display
	if (display === 'none') return ''
	const inside = node.getAttribute('aria-label') ?? node.getAttribute('alt') ?? [...node.childNodes].map(words).join('')
	return display === 'inline' || display === 'contents' ? inside : ` ${inside} `
}
const labelsOf = element => {
	const by = element.getAttribute('aria-labelledby')
	if (by) {
		const root = element.getRootNode()
		return [
			by
				.split(/\s+/)
				.map(id => root.getElementById(id)?.textContent ?? '')
				.join(' ')
		]
	}
	const own = element.getAttribute('aria-label')
	return own ? [own] : [...(element.labels ?? [])].map(label => label.textContent)
}
const nameOf = (element, role) => {
	const labels = labelsOf(element)
	if (labels.length > 0) return squash(labels.join(' '))
	const title = element.querySelector(':scope > caption, :scope > legend')
	if (title) return squash(title.textContent)
	const content = FROM_CONTENT.test(role) ? squash([...element.childNodes].map(words).join('')) : ''
	return content || squash(element.getAttribute('title') ?? element.getAttribute('placeholder') ?? '')
}
const fits = (text, wanted, exact) => {
	if (wanted instanceof RegExp) return wanted.test(text)
	return exact ? text === squash(wanted) : text.toLowerCase().includes(squash(wanted).toLowerCase())
}

const byRole = (root, role, { name, exact, selected } = {}) => {
	const implicit = IMPLICIT[role]
	return deep(root, implicit ? `[role=${role}], ${implicit}` : `[role=${role}]`).filter(
		e =>
			(e.getAttribute('role') ?? role) === role &&
			isExposed(e) &&
			(selected === undefined || (e.getAttribute('aria-selected') === 'true') === selected) &&
			(name === undefined || fits(nameOf(e, role), name, exact))
	)
}
const byLabel = (root, text, { exact } = {}) =>
	deep(root, '[aria-label], [aria-labelledby], input, select, textarea, button').filter(e =>
		labelsOf(e).some(label => fits(squash(label), text, exact))
	)
const byText = (root, text, { exact } = {}) => {
	const says = e => fits(squash(e.textContent), text, exact)
	return deep(root, ':not(script, style, option)').filter(e => says(e) && ![...e.children].some(says))
}

/* ---------------------------------------------------------------------------------------------------------- locators */

const PATIENCE = 20_000

class Locator {
	constructor(find, said) {
		this.find = find
		this.said = said
	}
	below(find, said) {
		return new Locator(() => inOrder(this.find().flatMap(find)), `${this.said} › ${said}`)
	}
	picked(pick, said) {
		return new Locator(() => pick(this.find()), `${this.said}.${said}`)
	}
	getByRole(role, more) {
		return this.below(e => byRole(e, role, more), `${role} ${more?.name ?? ''}`)
	}
	getByLabel(text, more) {
		return this.below(e => byLabel(e, text, more), `label ${text}`)
	}
	getByText(text, more) {
		return this.below(e => byText(e, text, more), `text ${text}`)
	}
	locator(selector, more) {
		const found = this.below(e => deep(e, selector), selector)
		return more ? found.filter(more) : found
	}
	filter({ hasText }) {
		return this.picked(list => list.filter(e => fits(squash(e.textContent), hasText)), `with ${hasText}`)
	}
	or(other) {
		return new Locator(() => inOrder([...this.find(), ...other.find()]), `${this.said} or ${other.said}`)
	}
	first() {
		return this.picked(list => list.slice(0, 1), 'first')
	}
	last() {
		return this.picked(list => list.slice(-1), 'last')
	}
	nth(at) {
		return this.picked(list => list.slice(at, at + 1), at)
	}

	/** The element once it can be used. */
	async ready({ enabled = false, seen = true } = {}) {
		const end = Date.now() + PATIENCE
		for (;;) {
			const element = this.find().find(e => !seen || isVisible(e))
			if (element && !(enabled && element.matches(':disabled'))) return element
			if (Date.now() > end) throw new Error(`${this.said}: ${element ? 'is disabled' : "isn't there"}`)
			await sleep(20)
		}
	}
	async place(element) {
		const end = Date.now() + PATIENCE
		let block = 'nearest'
		for (;;) {
			element.scrollIntoView({ block, inline: 'nearest' })
			const box = element.getBoundingClientRect()
			const at = { x: box.x + box.width / 2, y: box.y + box.height / 2 }
			const hit = under(at.x, at.y)
			for (let e = hit; e; e = parentOf(e)) if (e === element) return { ...at, hit }
			// Bars that stay in place cover what is at the edge.
			block = 'center'
			if (Date.now() > end) throw new Error(`${this.said}: covered by ${hit?.outerHTML.slice(0, 200)}`)
			await sleep(20)
		}
	}
	async click({ button = 'left', times = 1 } = {}) {
		const element = await this.ready({ enabled: true })
		const { x, y, hit } = await this.place(element)
		did(`click on ${this.said}`)
		await mouse.move(x, y)
		for (let detail = 1; detail <= times; detail++) press(hit, x, y, button === 'right' ? 2 : 0, detail)
		if (times === 2) send(hit, 'dblclick', x, y, { detail: 2 })
		await turn()
	}
	dblclick() {
		return this.click({ times: 2 })
	}
	/** What a page hears of a drag. The system's own part of it can't be driven from in here. */
	async dragTo(target, { targetPosition } = {}) {
		const [from, to] = [await this.ready(), await target.ready()]
		const at = to.getBoundingClientRect()
		const { x, y } = targetPosition ?? { x: at.width / 2, y: at.height / 2 }
		const about = {
			bubbles: true,
			cancelable: true,
			dataTransfer: new DataTransfer(),
			clientX: at.left + x,
			clientY: at.top + y
		}
		from.dispatchEvent(new DragEvent('dragstart', about))
		to.dispatchEvent(new DragEvent('dragover', about))
		to.dispatchEvent(new DragEvent('drop', about))
		from.dispatchEvent(new DragEvent('dragend', about))
		await turn()
	}
	async focus() {
		;(await this.ready()).focus()
	}
	async fill(value) {
		const input = await this.ready({ enabled: true })
		input.focus()
		// As if typed: the field says that it changed when it is left.
		if (input.select && !/^(date|time|datetime-local|month|week|range|color)$/.test(input.type)) {
			input.select()
			if (value === '') document.execCommand('delete')
			else document.execCommand('insertText', false, value)
			if (input.value === value) return await turn()
		}
		const proto = Object.getPrototypeOf(input)
		Object.getOwnPropertyDescriptor(proto, 'value').set.call(input, value)
		input.dispatchEvent(new Event('input', { bubbles: true }))
		input.dispatchEvent(new Event('change', { bubbles: true }))
		await turn()
	}
	async press(key) {
		await this.focus()
		await keyboard.press(key)
	}
	async check() {
		if (!(await this.ready({ enabled: true })).checked) await this.click()
		await expect(this).toBeChecked()
	}
	async uncheck() {
		if ((await this.ready({ enabled: true })).checked) await this.click()
		await expect(this).not.toBeChecked()
	}
	async selectOption(wanted) {
		const select = await this.ready({ enabled: true })
		const label = typeof wanted === 'object' ? wanted.label : wanted
		const find = () => [...select.options].find(o => o.value === label || squash(o.label) === label)
		const end = Date.now() + PATIENCE
		while (!find()) {
			if (Date.now() > end) throw new Error(`${this.said}: no option ${label}`)
			await sleep(20)
		}
		select.focus()
		select.value = find().value
		select.dispatchEvent(new Event('input', { bubbles: true }))
		select.dispatchEvent(new Event('change', { bubbles: true }))
		await turn()
	}
	async setInputFiles(files) {
		const input = await this.ready({ seen: false })
		const list = new DataTransfer()
		const at = typeof files === 'string' ? { name: files, buffer: contents.get(files) } : files
		list.items.add(new File([at.buffer], at.name, { type: at.mimeType ?? '' }))
		input.files = list.files
		input.dispatchEvent(new Event('change', { bubbles: true }))
	}
	async boundingBox() {
		const { x, y, width, height } = (await this.ready()).getBoundingClientRect()
		return { x, y, width, height }
	}
	async evaluate(act) {
		return act(await this.ready({ seen: false }))
	}
	async getAttribute(name) {
		return (await this.ready({ seen: false })).getAttribute(name)
	}
	async textContent() {
		return (await this.ready({ seen: false })).textContent
	}
	async allTextContents() {
		return this.find().map(e => e.textContent)
	}
	async count() {
		return this.find().length
	}
	async innerText() {
		await expect(this).toBeVisible()
		return this.find()[0].innerText
	}
	async isVisible() {
		return this.find().some(isVisible)
	}
}

/* -------------------------------------------------------------------------------------------------- mouse and keyboard */

const under = (x, y) => {
	let hit = document.elementFromPoint(x, y)
	while (hit?.shadowRoot) {
		const inner = hit.shadowRoot.elementFromPoint(x, y)
		if (!inner || inner === hit) break
		hit = inner
	}
	return hit
}
const send = (to, type, x, y, more = {}) => {
	const about = { bubbles: true, cancelable: true, composed: true, clientX: x, clientY: y, view: window, ...more }
	const event = type.startsWith('pointer')
		? new PointerEvent(type, { pointerId: 1, isPrimary: true, pointerType: 'mouse', ...about })
		: new MouseEvent(type, about)
	return to.dispatchEvent(event)
}
const TAKES_FOCUS = 'button:enabled, input:enabled, select:enabled, textarea:enabled, a[href], summary, [tabindex]'
const press = (to, x, y, button, detail) => {
	const buttons = button === 2 ? 2 : 1
	send(to, 'pointerdown', x, y, { button, buttons })
	if (send(to, 'mousedown', x, y, { button, buttons, detail })) {
		let focus = to
		while (focus && !focus.isContentEditable && !focus.matches(TAKES_FOCUS)) focus = parentOf(focus)
		if (focus) focus.focus({ preventScroll: true })
		else active()?.blur()
	}
	if (button === 2) send(to, 'contextmenu', x, y, { button, buttons })
	send(to, 'pointerup', x, y, { button })
	send(to, 'mouseup', x, y, { button, detail })
	if (button === 0) send(to, 'click', x, y, { detail })
}
const active = () => {
	let element = document.activeElement
	while (element?.shadowRoot?.activeElement) element = element.shadowRoot.activeElement
	return element
}
const mouse = {
	at: [0, 0],
	held: null,
	async move(x, y) {
		mouse.at = [x, y]
		const to = mouse.held ?? under(x, y) ?? document.body
		const buttons = mouse.held ? 1 : 0
		if (!mouse.held) send(to, 'pointerover', x, y)
		send(to, 'pointermove', x, y, { buttons })
		send(to, 'mousemove', x, y, { buttons })
	},
	async down() {
		mouse.held = under(...mouse.at)
		send(mouse.held, 'pointerdown', ...mouse.at, { buttons: 1 })
		send(mouse.held, 'mousedown', ...mouse.at, { buttons: 1 })
	},
	async up() {
		send(mouse.held, 'pointerup', ...mouse.at)
		send(mouse.held, 'mouseup', ...mouse.at)
		mouse.held = null
	}
}
// These clicks aren't real ones, so a page may not copy, and on a Mac the clipboard is the user's: tell the test, copy
// nothing. The smoke test copies with real keys.
const reallyCopy = Document.prototype.execCommand
Document.prototype.execCommand = function (command, ...more) {
	if (command !== 'copy') return reallyCopy.call(this, command, ...more)
	const event = new ClipboardEvent('copy', { bubbles: true, cancelable: true, clipboardData: new DataTransfer() })
	active()?.dispatchEvent(event)
	return true
}
const keyboard = {
	async press(keys) {
		const names = keys.split('+').map(key => {
			if (key === 'ControlOrMeta') return mac() ? 'Cmd' : 'Ctrl'
			if (key === 'Control') return 'Ctrl'
			const letter = key.replace(/^Key/, '')
			return letter.length === 1 ? letter.toUpperCase() : letter
		})
		// The key comes from the system: wait until the page had it. The menu bar of macOS keeps some for itself.
		// Each key of it goes up again, the last one after what the others did; on a Mac only the last one says so.
		// One that did nothing at all is pressed again: a window that just got the keyboard can lose it.
		did(names.join('+'))
		for (let time = 0; time < 3; time++) {
			let up = mac() ? 1 : names.length
			let down = false
			let done = false
			const hear = event => {
				if (event.type === 'keydown') down = true
				else if (--up <= 0) done = true
			}
			addEventListener('keydown', hear, true)
			addEventListener('keyup', hear, true)
			await ask({ do: 'press', keys: names.join('+') })
			const begun = Date.now()
			while (!done && Date.now() - begun < (mac() ? 400 : down ? 5000 : 3000)) await sleep(10)
			removeEventListener('keydown', hear, true)
			removeEventListener('keyup', hear, true)
			if (down || done || mac()) {
				did(down ? 'heard' : 'not heard by the page')
				break
			}
		}
		await sleep(20)
	},
	async type(text) {
		for (const letter of text) {
			if (letter === '\n') await keyboard.press('Enter')
			else document.execCommand('insertText', false, letter)
			await turn()
		}
	},
	async insertText(text) {
		document.execCommand('insertText', false, text)
		await turn()
	}
}

/* --------------------------------------------------------------------------------------------------------------- files */

const contents = new Map()
let answers = 0

/** What the tests need of Node's: bytes that turn into text. */
class Bytes extends Uint8Array {
	static from(what) {
		return new Bytes(typeof what === 'string' ? new TextEncoder().encode(what) : what)
	}
	includes(what) {
		return typeof what === 'string' ? this.toString('latin1').includes(what) : super.includes(what)
	}
	toString(encoding) {
		if (encoding === 'latin1') return Array.from(this, byte => String.fromCharCode(byte)).join('')
		return new TextDecoder('utf-8', { ignoreBOM: true }).decode(this)
	}
}
globalThis.Buffer = Bytes

export const readFileSync = (path, encoding) => (encoding ? contents.get(path).toString() : contents.get(path))

/** The next file the app asks a place for. */
const download = async () => {
	const place = `e2e-${Date.now()}-${answers++}`
	const dialog = Number(await ask({ do: 'answer', name: place }))
	const end = Date.now() + 60_000
	for (;;) {
		const hex = await ask({ do: 'bytes', name: place })
		if (hex !== null) {
			const bytes = new Bytes(hex.length / 2)
			for (let at = 0; at < bytes.length; at++) bytes[at] = Number.parseInt(hex.slice(at * 2, at * 2 + 2), 16)
			contents.set(place, bytes)
			const name = await ask({ do: 'asked', dialog })
			return { suggestedFilename: () => name, path: async () => place, saveAs: async () => {} }
		}
		if (Date.now() > end) throw new Error('no file was saved')
		await sleep(50)
	}
}

/* ---------------------------------------------------------------------------------------------------------------- page */

const heard = { pageerror: [], console: [] }
/** The last things done, for a fault that shows later. */
const trail = []
const did = what => {
	trail.push(what)
	if (trail.length > 8) trail.shift()
}
addEventListener(
	'error',
	e => {
		const what = e.error ?? new Error(e.message ?? `a file did not load: ${e.target?.src ?? e.target?.href}`)
		for (const hear of heard.pageerror) hear(what)
	},
	true
)
addEventListener('unhandledrejection', e => {
	for (const hear of heard.pageerror) hear(new Error(String(e.reason)))
})
addEventListener('securitypolicyviolation', e => {
	for (const hear of heard.pageerror) hear(new Error(`CSP: ${e.violatedDirective} ${e.blockedURI}`))
})
const complain = console.error
console.error = (...text) => {
	complain(...text)
	for (const hear of heard.console)
		hear({ type: () => 'error', text: () => `after ${trail.join(', ')}: ${text.join(' ')}` })
}

const page = Object.assign(new Locator(() => [document], 'page'), {
	keyboard,
	mouse,
	goto: async () => {},
	on: (what, hear) => heard[what].push(hear),
	evaluate: async act => act(),
	waitForTimeout: sleep,
	waitForEvent: what => {
		if (what !== 'download') throw new Error(`waiting for ${what} isn't written`)
		return download()
	},
	/** What the next dialog for files answers. */
	choose: async files => {
		const folder = `e2e-${Date.now()}-${answers++}`
		const names = files.map(file => `${folder}/${file.name}`)
		for (const [at, name] of names.entries()) {
			await ask({ do: 'write', name, text: files[at].buffer.toString() })
		}
		await ask({ do: 'answers', names })
	},
	/** The menu bar of macOS is at the top of the screen, not in the page. The names of the menus are English. */
	menu: async (top, path) => {
		if (!mac()) return false
		const TOPS = ['File', 'Edit', 'View', 'Query', 'Tools', 'Window', 'Help']
		const end = Date.now() + PATIENCE
		let before
		for (;;) {
			const bar = JSON.parse(await ask({ do: 'bar' }))
			const inside = (list, name) => list?.items?.find(item => item && fits(squash(item.name), name))
			const item = path.reduce(inside, bar?.menus[TOPS.indexOf(top)])
			// Twice the same: a number from an old list does nothing.
			const same = item?.enabled && item.number === before
			before = item?.number
			if (same) {
				await ask({ do: 'choose', number: item.number })
				return true
			}
			if (Date.now() > end) throw new Error(`the menu bar has no ${[top, ...path].join(' › ')}`)
			await sleep(50)
		}
	}
})

/* -------------------------------------------------------------------------------------------------------------- expect */

const show = value => (value instanceof RegExp ? String(value) : JSON.stringify(value))
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b)

/** On a value. Each gives what is wrong, or nothing. */
const VALUES = {
	toBe: (is, should) => Object.is(is, should),
	toEqual: same,
	toBeNull: is => is === null,
	toBeCloseTo: (is, should, digits = 2) => Math.abs(is - should) < 10 ** -digits / 2,
	toBeGreaterThan: (is, than) => is > than,
	toBeGreaterThanOrEqual: (is, than) => is >= than,
	toBeLessThan: (is, than) => is < than,
	toHaveLength: (is, length) => is.length === length,
	toMatch: (is, pattern) => pattern.test(is),
	toContain: (is, part) => is.includes(part)
}
const text = e => squash(e?.textContent ?? '')
/** On elements: what is seen of the first one, and whether it is as it should be. */
const ELEMENTS = {
	toBeVisible: ([e]) => [Boolean(e && isVisible(e)), e ? 'hidden' : 'missing'],
	toBeAttached: ([e]) => [Boolean(e), 'missing'],
	toBeHidden: ([e]) => [!(e && isVisible(e)), 'visible'],
	toBeFocused: ([e]) => [Boolean(e) && active() === e, active()?.outerHTML.slice(0, 200)],
	toBeChecked: ([e]) => [e?.checked ?? e?.getAttribute('aria-checked') === 'true', 'checked'],
	toBeDisabled: ([e]) => [Boolean(e?.matches(':disabled')), 'disabled'],
	toBeEnabled: ([e]) => [Boolean(e && !e.matches(':disabled')), 'enabled'],
	toHaveCount: (all, count) => [all.length === count, all.length],
	toHaveValue: ([e], value) => [value instanceof RegExp ? value.test(e?.value) : e?.value === value, e?.value],
	toHaveAttribute: ([e], name, value) => {
		const is = e?.getAttribute(name) ?? null
		return [is !== null && (value instanceof RegExp ? value.test(is) : is === value), is]
	},
	toHaveJSProperty: ([e], name, value) => [e?.[name] === value, e?.[name]],
	toHaveClass: ([e], pattern) => [Boolean(e) && pattern.test(e.className), e?.className],
	toBeEmpty: ([e]) => [Boolean(e) && (e.value ?? e.textContent) === '', e?.value ?? text(e)],
	toHaveText: ([e], should) => [
		Boolean(e) && (should instanceof RegExp ? should.test(text(e)) : text(e) === squash(should)),
		text(e)
	],
	toContainText: ([e], should) => [
		Boolean(e) && (should instanceof RegExp ? should.test(text(e)) : text(e).includes(squash(should))),
		text(e)
	]
}

const until = async (check, ms) => {
	const end = Date.now() + ms
	for (;;) {
		const wrong = await check()
		if (!wrong) return
		if (Date.now() > end) throw new Error(wrong)
		await sleep(25)
	}
}
const matchers = make => ({ ...make(false), not: make(true) })

export const expect = (what, why = '') => {
	if (what instanceof Locator) {
		return matchers(not =>
			Object.fromEntries(
				Object.entries(ELEMENTS).map(([name, look]) => [
					name,
					(...args) => {
						const options = args.at(-1)?.timeout ? args.pop() : {}
						const check = () => {
							const [right, is] = look(what.find(), ...args)
							return right === not
								? `${what.said}: ${not ? 'not ' : ''}${name} ${args.map(show).join(' ')}; it is ${show(is)?.slice(0, 600)}\n${document.body.innerText.slice(-1500)}`
								: ''
						}
						return until(check, options.timeout ?? 5_000)
					}
				])
			)
		)
	}
	if (typeof what === 'function') {
		return {
			toPass: ({ timeout }) =>
				until(
					() =>
						what().then(
							() => '',
							error => error.message
						),
					timeout
				)
		}
	}
	return matchers(not =>
		Object.fromEntries(
			Object.entries(VALUES).map(([name, right]) => [
				name,
				(...args) => {
					if (right(what, ...args) === not)
						throw new Error(
							`${why} ${show(what)?.slice(0, 600)} ${not ? 'not ' : ''}${name} ${args.map(show).join(' ')}`
						)
				}
			])
		)
	)
}
expect.poll = (get, { timeout = 5_000 } = {}) =>
	Object.fromEntries(
		Object.keys(VALUES).map(name => [
			name,
			(...args) =>
				until(async () => {
					try {
						expect(await get())[name](...args)
						return ''
					} catch (error) {
						return error.message
					}
				}, timeout)
		])
	)

/* --------------------------------------------------------------------------------------------------------------- tests */

class Skipped extends Error {}
const tests = []
let limit = 60_000

export const test = (title, act) => tests.push([title, act])
test.setTimeout = ms => {
	limit = ms
}
test.skip = (when, why) => {
	if (when) throw new Skipped(why)
}

/** One test for each load of the page, as each has a new page in a browser. */
/** A window that is covered draws nothing: the system stops the frames that some steps wait for. */
const states = []
const seen = () =>
	`${states.join(', ')}; now ${document.visibilityState}, ${document.hasFocus() ? 'with' : 'without'} the keyboard`
document.addEventListener('visibilitychange', () => {
	states.push(`${document.visibilityState} at ${Math.round(performance.now())}`)
	states.splice(0, states.length - 6)
})

const run = async () => {
	await sleep(50)
	const wanted = await ask({ do: 'setting', name: 'ONLY' })
	const list = tests.filter(([title]) => !wanted || new RegExp(wanted).test(title))
	const state = JSON.parse(sessionStorage.getItem('ssmw.e2e') ?? '{"at":0,"failed":0}')
	if (state.at >= list.length) {
		await ask({ do: 'end', ok: state.failed === 0 && list.length > 0 })
		return
	}
	const [title, act] = list[state.at]
	const started = Date.now()
	try {
		const late = async () => {
			await sleep(limit)
			while (Date.now() - started < limit) await sleep(1_000)
			throw new Error(`took longer than ${limit} ms`)
		}
		await Promise.race([act({ page, browserName: 'app' }), late()])
		await ask({ do: 'say', text: `✓  ${title} (${Date.now() - started} ms)` })
	} catch (error) {
		if (error instanceof Skipped) await ask({ do: 'say', text: `-  ${title} (${error.message})` })
		else {
			state.failed += 1
			const front = [...document.querySelectorAll('[role=dialog], [role=alertdialog], .tab-panel:not([hidden])')]
			const editors = deep(document, '.cm-content').map(e => squash(e.textContent).slice(0, 200))
			const text = front.map(e => squash(e.innerText).slice(0, 1000)).join('\n--\n')
			const why = `${error.message ?? error}\n${error.stack ?? ''}\nbefore: ${trail.join('; ')}\nwindow: ${seen()}\nfocus: ${active()?.outerHTML.slice(0, 200)}\neditors: ${editors.join(' | ')}\nthe page says: ${text}`
			await ask({ do: 'say', text: `✗  ${title}: ${why}` })
		}
	}
	state.at += 1
	localStorage.clear()
	sessionStorage.setItem('ssmw.e2e', JSON.stringify(state))
	location.reload()
}
setTimeout(run)

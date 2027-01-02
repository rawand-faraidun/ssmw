// Drives the real app from inside its page (`cargo xtask desktop smoke`), three times on one data folder: each run finds
// what the one before left. Every line it says goes to the terminal; the first failure ends the run.
;(() => {
	const ask = ask => window.__TAURI_INTERNALS__.invoke('smoke', { ask })
	const say = text => ask({ do: 'say', text })
	const setting = name => ask({ do: 'setting', name })
	const look = name => ask({ do: 'look', name })
	const sleep = ms => new Promise(done => setTimeout(done, ms))

	const errors = []
	addEventListener(
		'error',
		e => errors.push(e.error?.stack ? `${e.message}\n${e.error.stack}` : (e.message ?? 'a file did not load')),
		true
	)
	addEventListener('unhandledrejection', e => errors.push(String(e.reason)))
	addEventListener('securitypolicyviolation', e => errors.push(`CSP: ${e.violatedDirective} ${e.blockedURI}`))
	const tell = console.error
	console.error = (...text) => {
		errors.push(text.join(' '))
		tell(...text)
	}

	/** What the keyboard did in the page, for the report of a step that failed. */
	const keys = []
	for (const type of ['keydown', 'keyup', 'focus', 'blur'])
		addEventListener(
			type,
			e => {
				if (type.startsWith('key')) {
					const held = ['ctrl', 'shift', 'alt', 'meta'].filter(name => e[`${name}Key`]).join('+')
					keys.push(`${type} ${held ? `${held}+` : ''}${e.key} (${e.code})${e.repeat ? ' again' : ''}`)
				} else if (e.target === window) keys.push(type)
				keys.splice(0, keys.length - 12)
			},
			true
		)

	/** Waits until `get` answers with something. */
	const until = async (what, get, ms = 20_000) => {
		const end = Date.now() + ms
		for (;;) {
			const found = await get()
			if (found) return found
			if (Date.now() > end)
				throw new Error(
					`waited for ${what}; keys: ${keys.join(', ')}; the page says: ${document.body.innerText.slice(0, 1500)}`
				)
			await sleep(50)
		}
	}
	const shown = e => e.getClientRects().length > 0
	const label = e => (e.getAttribute('aria-label') ?? e.innerText ?? '').trim().split('\n')[0]
	const fits = (text, name) => (name instanceof RegExp ? name.test(text) : text === name)
	const all = (selector, name) =>
		[...document.querySelectorAll(selector)].filter(e => shown(e) && (name === undefined || fits(label(e), name)))
	const see = (selector, name) => until(`${selector} ${name ?? ''}`, () => all(selector, name)[0])
	const gone = (selector, name) => until(`no ${selector} ${name ?? ''}`, () => all(selector, name).length === 0)
	const button = name => see('button, [role=menuitem], [role=tab]', name)
	const click = async name => (await button(name)).click()
	const text = words => until(`the text ${words}`, () => document.body.innerText.includes(words))
	const field = async name => {
		const named = await until(`the field ${name}`, () =>
			[...document.querySelectorAll('input, select, textarea')].find(
				e => shown(e) && fits((e.getAttribute('aria-label') ?? e.labels?.[0]?.innerText ?? '').trim(), name)
			)
		)
		return named
	}
	const fill = async (name, value) => {
		const input = await field(name)
		input.focus()
		const proto = input instanceof HTMLSelectElement ? HTMLSelectElement : HTMLInputElement
		Object.getOwnPropertyDescriptor(proto.prototype, 'value').set.call(input, value)
		input.dispatchEvent(new Event('input', { bubbles: true }))
		input.dispatchEvent(new Event('change', { bubbles: true }))
	}
	const key = (key, more = {}) => {
		const target = document.activeElement ?? document.body
		target.dispatchEvent(
			new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, composed: true, ...more })
		)
	}
	/** An item of the menu bar; the names of the menus are the English ones in any language. */
	const TOPS = ['File', 'Edit', 'View', 'Query', 'Tools', 'Window', 'Help']
	const menu = async (top, ...path) => {
		if (window.ssmwApp.system === 'macos') {
			// The one at the top of the screen, once the page has sent its lists: a number from an old list does nothing.
			let before
			const found = await until(`the menu ${[top, ...path].join(' › ')}`, async () => {
				const bar = JSON.parse(await ask({ do: 'bar' }))
				const inside = (list, name) => list?.items?.find(item => item && fits(item.name, name))
				const item = path.reduce(inside, bar?.menus[TOPS.indexOf(top)])
				const same = item?.enabled && item.number === before
				before = item?.number
				return same && item
			})
			await ask({ do: 'choose', number: found.number })
			return
		}
		const name = await until(`the menu ${top}`, () => document.getElementById(`menu-${top}`))
		name.click()
		for (const item of path) (await see('[role=menuitem], [role=menuitemcheckbox], [role=menuitemradio]', item)).click()
	}
	const mac = () => window.ssmwApp.system === 'macos'
	/** Presses real keys (`Ctrl+N`); on a Mac Cmd takes the place of Ctrl. */
	const press = async (keys, onMac) => {
		if (mac()) return await ask({ do: 'press', keys: onMac ?? keys.replace('Ctrl', 'Cmd') })
		// A window that just got the keyboard can lose a key on its way to the page. One that did nothing is pressed again.
		for (let time = 0; time < 3; time++) {
			let heard = false
			const hear = () => {
				heard = true
			}
			addEventListener('keydown', hear, true)
			await ask({ do: 'press', keys })
			for (const end = Date.now() + 3000; !heard && Date.now() < end; ) await sleep(20)
			removeEventListener('keydown', hear, true)
			if (heard) return
		}
		throw new Error(`the page never heard ${keys}`)
	}
	const equal = (is, should, what) => {
		if (is !== should) throw new Error(`${what}: ${JSON.stringify(is)} instead of ${JSON.stringify(should)}`)
	}

	const steps = { FIRST: [], SECOND: [], THIRD: [], UPDATE: [] }
	const step = (run, name, act) => steps[run].push([name, act])
	window.ssmwSmoke = {
		ask,
		all,
		button,
		click,
		equal,
		field,
		fill,
		gone,
		key,
		look,
		mac,
		menu,
		press,
		see,
		setting,
		sleep,
		step,
		text,
		until
	}

	const run = async () => {
		// After a reload the script starts again where it was.
		const which = await setting('RUN')
		let at = Number(sessionStorage.getItem('ssmw.smoke') ?? 0)
		for (; at < steps[which].length; at++) {
			const [name, act] = steps[which][at]
			sessionStorage.setItem('ssmw.smoke', String(at + 1))
			const started = Date.now()
			try {
				if ((await act()) === 'skip') {
					await say(`-  ${name} (skipped)`)
					continue
				}
				if (errors.length > 0) throw new Error(errors.join('\n'))
			} catch (error) {
				await say(`✗  ${name}: ${error.message ?? error}`)
				await ask({ do: 'end', ok: false })
				return
			}
			await say(`✓  ${name} (${Date.now() - started} ms)`)
		}
		// The last step closes the app; it ends here only when that didn't work.
		await sleep(5_000)
		await say('✗  the app is still open')
		await ask({ do: 'end', ok: false })
	}
	addEventListener('load', () => setTimeout(run))
})()

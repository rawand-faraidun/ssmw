// Drives the real app from inside its page (`cargo xtask desktop smoke`), twice on one data folder: the second run finds
// what the first one left. Every line it says goes to the terminal; the first failure ends the run.
;(() => {
	const ask = ask => window.__TAURI_INTERNALS__.invoke('smoke', { ask })
	const say = text => ask({ do: 'say', text })
	const setting = name => ask({ do: 'setting', name })
	const look = name => ask({ do: 'look', name })
	const sleep = ms => new Promise(done => setTimeout(done, ms))

	const errors = []
	addEventListener('error', e => errors.push(e.message ?? 'a file did not load'), true)
	addEventListener('unhandledrejection', e => errors.push(String(e.reason)))
	addEventListener('securitypolicyviolation', e => errors.push(`CSP: ${e.violatedDirective} ${e.blockedURI}`))
	const tell = console.error
	console.error = (...text) => {
		errors.push(text.join(' '))
		tell(...text)
	}

	/** Waits until `get` answers with something. */
	const until = async (what, get, ms = 20_000) => {
		const end = Date.now() + ms
		for (;;) {
			const found = await get()
			if (found) return found
			if (Date.now() > end)
				throw new Error(`waited for ${what}; the page says: ${document.body.innerText.slice(0, 1500)}`)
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
	/** An item of the menu bar; the names are the English ones in any language. */
	const menu = async (top, ...path) => {
		const name = await until(`the menu ${top}`, () => document.getElementById(`menu-${top}`))
		name.click()
		for (const item of path) (await see('[role=menuitem], [role=menuitemcheckbox], [role=menuitemradio]', item)).click()
	}
	const equal = (is, should, what) => {
		if (is !== should) throw new Error(`${what}: ${JSON.stringify(is)} instead of ${JSON.stringify(should)}`)
	}

	const steps = { FIRST: [], SECOND: [] }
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
		menu,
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
					await say(`-  ${name} (skipped: no SQL Server given)`)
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

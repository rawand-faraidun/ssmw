// A real server: save it, connect, run a query, keep the script, and close with a transaction open.
;(() => {
	const { all, ask, click, equal, field, fill, gone, look, mac, menu, press, see, setting, sleep, step, text, until } =
		window.ssmwSmoke
	const withServer = act => async () => ((await setting('SERVER')) ? act() : 'skip')
	const editor = () =>
		until('the editor', () => {
			const hosts = [...document.querySelectorAll('.query-window *')].filter(e => e.shadowRoot)
			return hosts.map(e => e.shadowRoot.querySelector('.cm-content')).find(e => e?.getClientRects().length > 0)
		})
	const write = async script => {
		const place = await editor()
		place.focus()
		document.execCommand('selectAll')
		document.execCommand('insertText', false, script)
	}

	step(
		'FIRST',
		'a server is saved and opened',
		withServer(async () => {
			await click('New server')
			await fill('Server address', await setting('SERVER'))
			await fill('Name in your list', 'Smoke')
			await fill('Login', 'sa')
			await fill('Password', await setting('PASSWORD'))
			;(await field('Trust server certificate')).click()
			await click('Add and connect')
			await see('[role=tree] button', /^Smoke/)
			await until('a query window', () => document.querySelector('.query-window')?.innerText.includes('Ready'))
		})
	)
	step(
		'FIRST',
		'a query runs and shows its result',
		withServer(async () => {
			await write("SELECT 6 * 7 AS answer, N'سڵاو' AS hello;")
			await menu('Query', 'Execute')
			await text('answer')
			await text('42')
			await text('سڵاو')
		})
	)
	const HELLO = "SELECT 6 * 7 AS answer, N'سڵاو' AS hello;"
	const active = () => all('.tabs [role=tab][aria-selected=true]')[0]?.innerText.trim()
	const words = async () => (await editor()).innerText.trim()
	step(
		'FIRST',
		'the script is saved to a file, and then to the same one',
		withServer(async () => {
			await ask({ do: 'answer', name: 'answer.sql' })
			await menu('File', 'Save')
			equal(await until('the file', () => look('answer.sql')), HELLO, 'the script')
			await until('its name on the tab', () => active() === 'answer.sql')
			await write(`${HELLO} -- more`)
			await see('.tab-unsaved')
			;(await editor()).focus()
			await press('Ctrl+S')
			await until('the change', async () => (await look('answer.sql')) === `${HELLO} -- more`)
			await gone('.tab-unsaved')
		})
	)
	step(
		'FIRST',
		'a file another program changed is noticed, and not lost',
		withServer(async () => {
			await ask({ do: 'write', name: 'answer.sql', text: 'SELECT 1 AS theirs' })
			dispatchEvent(new Event('focus'))
			await text('answer.sql was changed by another program')
			await click('Load it again')
			await until('the new text', async () => (await words()) === 'SELECT 1 AS theirs')
			await gone('.tran-bar')

			await write('SELECT 2 AS mine')
			await ask({ do: 'write', name: 'answer.sql', text: 'SELECT 33 AS theirs' })
			await menu('File', 'Save')
			await see('[role=alertdialog]')
			await click('Cancel')
			await gone('[role=alertdialog]')
			equal(await look('answer.sql'), 'SELECT 33 AS theirs', 'the file')
			await menu('File', 'Save')
			await see('[role=alertdialog]')
			await click('Replace')
			await until('my text', async () => (await look('answer.sql')) === 'SELECT 2 AS mine')
		})
	)
	step(
		'FIRST',
		'files from the file manager open in the server in front',
		withServer(async () => {
			await ask({ do: 'write', name: 'from outside/one.sql', text: 'SELECT 1 AS one' })
			await ask({ do: 'write', name: 'from outside/two.sql', text: 'SELECT 2 AS two' })
			const names = ['from outside/one.sql', 'from outside/two.sql']
			await ask({ do: 'handed', names })
			await until('the last one', () => active() === 'two.sql')
			await until('its text', async () => (await words()) === 'SELECT 2 AS two')
			const before = tabs()
			await ask({ do: 'handed', names: names.slice(0, 1) })
			await until('the window that has it', () => active() === 'one.sql')
			equal(tabs(), before, 'windows')
			for (const name of ['one.sql', 'two.sql']) await click(`Close ${name}`)
			await until('the first window', () => active() === 'answer.sql')
			await menu('File', 'Recent files', /from outside.two\.sql$/)
			await until('the recent one', () => active() === 'two.sql')
			await write('SELECT 22 AS two')
			await click('Close two.sql')
			await see('[role=alertdialog]')
			await text('Close two.sql without saving?')
			await click('Close window')
			await until('the first window', () => active() === 'answer.sql')
			equal(await look('from outside/two.sql'), 'SELECT 2 AS two', 'the file')
		})
	)
	const tabs = () => all('.tabs [role=tab]').length
	step(
		'FIRST',
		"SSMS's own keys work",
		withServer(async () => {
			const before = tabs()
			await press('Ctrl+N')
			await until('one more window', () => tabs() === before + 1)
			await sleep(300)
			equal(tabs(), before + 1, 'windows after Ctrl+N')
			await until('the new window', () => all('.query-window')[0]?.innerText.includes('Ready'))
			;(await editor()).focus()
			await press('Ctrl+1')
			await until('sp_who', () => all('.query-window')[0].innerText.includes('spid'))
			await press('Ctrl+Tab', 'Ctrl+Tab')
			await until('the first window', () => !all('.query-window')[0]?.innerText.includes('spid'))
			await press('Ctrl+Shift+Tab', 'Ctrl+Shift+Tab')
			await until('the second window', () => all('.query-window')[0]?.innerText.includes('spid'))
			await press(mac() ? 'Cmd+W' : 'Ctrl+F4')
			await until('one window less', () => tabs() === before)
		})
	)
	step(
		'FIRST',
		'undo and redo work in the editor',
		withServer(async () => {
			await write('SELECT 1;')
			await sleep(700)
			await write('SELECT 2;')
			await press('Ctrl+Z')
			await until('the script before', async () => (await words()) !== 'SELECT 2;')
			await menu('Edit', 'Redo')
			await until('the script after', async () => (await words()) === 'SELECT 2;')
		})
	)
	step(
		'FIRST',
		'copy and paste',
		withServer(async () => {
			// Only where the clipboard isn't somebody's.
			if (!(await setting('CLIPBOARD'))) return 'skip'
			await write("SELECT N'ڕۆژباش' AS copied;")
			await press('Ctrl+A')
			await press('Ctrl+C')
			await write('')
			await until('an empty editor', async () => (await words()) === '')
			await press('Ctrl+V')
			await until('the pasted text', async () => (await words()) === "SELECT N'ڕۆژباش' AS copied;")
		})
	)
	step(
		'FIRST',
		'closing with a transaction open asks, and stays when told to',
		withServer(async () => {
			await write('BEGIN TRANSACTION; SELECT @@TRANCOUNT AS deep;')
			await menu('Query', 'Execute')
			await text('deep')
			await until('one open transaction', () => /1 open transaction/i.test(document.body.innerText))
			await ask({ do: 'close' })
			await see('[role=alertdialog]')
			await text('1 open transaction is rolled back.')
			await click('Cancel')
			await gone('[role=alertdialog]')
			await sleep(1_500)
		})
	)
	step('FIRST', 'closing for good', async () => {
		await ask({ do: 'close' })
		if (await setting('SERVER')) {
			await see('[role=alertdialog]')
			all('[role=alertdialog] button', 'Close')[0].click()
		}
		await sleep(10_000)
	})

	step(
		'SECOND',
		'the script that was not saved is offered again',
		withServer(async () => {
			await text('Left open here')
			await ask({ do: 'answer', name: 'recovered.sql' })
			await click('Save answer.sql as a file')
			equal(
				await until('the file', () => look('recovered.sql')),
				'BEGIN TRANSACTION; SELECT @@TRANCOUNT AS deep;',
				'the script'
			)
		})
	)
	step(
		'SECOND',
		'and it still belongs to its file',
		withServer(async () => {
			await ask({ do: 'write', name: 'answer.sql', text: 'SELECT 4 AS theirs' })
			// SSMW was started with this one (xtask/src/desktop.rs).
			await text('one.sql opens in the server you open next.')
			await click('Connect to Smoke')
			await until('the file that waited', () => active() === 'one.sql')
			await until('its text', async () => (await words()) === 'SELECT 2 -- longer than before')
			// From another page too.
			await click('Settings')
			await see('.settings')
			await click('Servers')
			await click('answer.sql')
			await until('the script', async () => (await words()) === 'BEGIN TRANSACTION; SELECT @@TRANCOUNT AS deep;')
			await text('answer.sql was changed by another program')
			await click('Keep this one')
			await gone('.tran-bar')
			await menu('File', 'Save')
			await until('it in the file', async () => (await look('answer.sql'))?.startsWith('BEGIN TRANSACTION;'))
		})
	)
	step('SECOND', 'closing', async () => {
		await ask({ do: 'close' })
		await sleep(10_000)
	})
})()

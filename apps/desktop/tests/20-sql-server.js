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
	step(
		'FIRST',
		'the script is saved to a file',
		withServer(async () => {
			await ask({ do: 'answer', name: 'answer.sql' })
			await menu('File', 'Save as file')
			equal(
				await until('the file', () => look('answer.sql')),
				"SELECT 6 * 7 AS answer, N'سڵاو' AS hello;",
				'the script'
			)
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
			const words = async () => (await editor()).innerText.trim()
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
			const words = async () => (await editor()).innerText.trim()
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
			await click(/^Save SQLQuery1.* as a file$/)
			equal(
				await until('the file', () => look('recovered.sql')),
				'BEGIN TRANSACTION; SELECT @@TRANCOUNT AS deep;',
				'the script'
			)
		})
	)
	step('SECOND', 'closing', async () => {
		await ask({ do: 'close' })
		await sleep(10_000)
	})
})()

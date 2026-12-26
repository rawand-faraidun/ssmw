// A real server: save it, connect, run a query, keep the script, and close with a transaction open.
;(() => {
	const { all, ask, button, click, equal, field, fill, gone, look, menu, see, setting, sleep, step, text, until } =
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
	void button
})()

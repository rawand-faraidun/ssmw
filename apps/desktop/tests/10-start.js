// The page itself, and what it leaves for the next start.
;(() => {
	const { ask, equal, look, menu, sleep, step, until } = window.ssmwSmoke

	step('FIRST', 'the page is ready and nothing went wrong on the way', async () => {
		await until('the status bar', () => document.querySelector('.statusbar')?.innerText.includes('Ready'))
		equal(typeof window.ssmwApp, 'object', 'the app')
		equal(document.cookie, '', 'cookies a script can read')
	})
	step('FIRST', 'pages from elsewhere get nothing', async () => {
		const answer = await fetch('/enter?ticket=1')
		equal(answer.status, 403, 'a wrong ticket')
		await answer.text()
	})
	step('FIRST', 'a file is saved where the user says, and not at all when they cancel', async () => {
		const blob = new Blob(['x'.repeat(5 * 1024 * 1024), 'end'])
		await ask({ do: 'answer', name: 'large.txt' })
		const chosen = await window.ssmwApp.save('results.csv', { name: 'CSV', extensions: ['csv'] }, blob)
		equal(chosen.name, 'large.txt', 'the chosen name')
		const saved = await look('large.txt')
		equal(saved.length, blob.size, 'the size')
		equal(saved.slice(-3), 'end', 'the last piece')
		await ask({ do: 'answer', name: null })
		equal(await window.ssmwApp.save('results.csv', null, blob), null, 'cancelled')
		equal(await look('results.csv'), null, 'nothing written')
	})
	step('FIRST', 'a file on disk is read, and a change by another program is seen', async () => {
		await ask({ do: 'write', name: 'one.sql', text: 'SELECT N’ä’' })
		await ask({ do: 'answer', name: 'one.sql' })
		const [file] = await window.ssmwApp.open([{ name: 'SQL', extensions: ['sql'] }], false)
		const bytes = await window.ssmwApp.read(file.file)
		equal(new TextDecoder().decode(bytes), 'SELECT N’ä’', 'the text')
		equal(await window.ssmwApp.changed(file.file), false, 'changed')
		await ask({ do: 'write', name: 'one.sql', text: 'SELECT 2 -- longer than before' })
		equal(await window.ssmwApp.changed(file.file), true, 'changed')
		const refused = await window.ssmwApp.read(file.file + 100).catch(error => error)
		equal(refused, 'this file was not chosen', 'another number')
	})
	step('FIRST', 'the theme is kept', async () => {
		await menu('View', 'Theme', 'Dark')
		await until('the dark page', () => document.documentElement.dataset.theme === 'dark')
	})
	const status = () => until('the status bar', () => document.querySelector('.statusbar'))
	step('FIRST', 'the page starts again in Kurdish, from right to left', async () => {
		await menu('View', 'Language', /^کوردی/)
		// The page goes away under this step; the next one finds the new page.
		await sleep(10_000)
	})
	step('FIRST', 'and in English again', async () => {
		await until('the page from right to left', () => document.documentElement.dir === 'rtl')
		await status()
		await menu('View', /^زمان/, 'English')
		await sleep(10_000)
	})
	step('FIRST', 'and it is English', async () => {
		await status()
		equal(document.documentElement.dir || 'ltr', 'ltr', 'the direction')
	})

	step('SECOND', 'what the page kept is there again', async () => {
		await until('the status bar', () => document.querySelector('.statusbar'))
		equal(document.documentElement.dataset.theme, 'dark', 'the theme')
	})
})()

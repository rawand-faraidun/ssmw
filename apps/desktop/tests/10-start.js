// The page itself, and what it leaves for the next start.
;(() => {
	const { ask, equal, gone, look, mac, menu, press, see, sleep, step, until } = window.ssmwSmoke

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
	step('FIRST', 'a download goes where the user says, and a refused one leaves nothing', async () => {
		const app = window.ssmwApp
		await ask({ do: 'answer', name: 'page.html' })
		const chosen = await app.download('/', 'page.html')
		equal(chosen.name, 'page.html', 'the chosen name')
		equal(await look('page.html'), await (await fetch('/')).text(), 'the file')
		await ask({ do: 'answer', name: 'none.html' })
		equal(await app.download('/enter?ticket=1', 'none.html').catch(e => e), 'HTTP 403', 'a refused download')
		equal(await look('none.html'), null, 'nothing written')
	})
	step('FIRST', 'web pages open in the browser of the user, and nothing else opens', async () => {
		const opened = async () => (await ask({ do: 'opened' })).split('\n').filter(Boolean)
		await window.ssmwApp.openLink('https://example.com/one')
		equal((await opened()).join(), 'https://example.com/one', 'a link of the page')
		location.href = 'https://example.com/two'
		await until('the second page', async () => (await opened()).length === 2)
		equal(location.pathname, '/', 'where the window is')
		for (const other of ['file:///etc/hosts', 'javascript:alert(1)', 'ssh://example.com']) {
			equal(await window.ssmwApp.openLink(other).catch(e => e), 'only web pages are opened', other)
		}
		equal((await opened()).length, 2, 'pages opened')
	})
	step('FIRST', 'keys reach the page', async () => {
		await press('F1')
		await see('[role=dialog]')
		await press('F1')
		await gone('[role=dialog]')
		await press('Ctrl+Shift+P')
		await see('[role=dialog]')
		await press('F1')
		await gone('[role=dialog]')
		if (mac()) {
			await press('Cmd+,')
			await until('Settings', () => document.querySelector('.settings'))
			await press('Cmd+W')
			await until('no Settings', () => !document.querySelector('.settings'))
		}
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

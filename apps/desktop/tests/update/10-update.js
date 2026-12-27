// An older SSMW finds a newer one, refuses a file that somebody changed, and makes itself the newer one
// (`cargo xtask desktop update`). The new one runs this script too, and leaves a note that it is there.
;(() => {
	const { ask, click, menu, setting, step, text } = window.ssmwSmoke
	const forEver = () => new Promise(() => {})

	step('UPDATE', 'the newer one says so', async () => {
		const [version, newer] = [await ask({ do: 'version' }), await setting('NEWER')]
		if (version === newer) {
			await ask({ do: 'write', name: 'updated.txt', text: version })
			await ask({ do: 'say', text: `✓  SSMW ${version} runs` })
			await ask({ do: 'end', ok: true })
			await forEver()
		}
		// Told without being asked, at the start.
		await text(`SSMW ${newer} is out`)
	})
	step('UPDATE', 'a file somebody changed is refused', async () => {
		await menu('Help', 'Look for a newer version…')
		await click('Install and start again')
		await text("The update didn't work")
	})
	step('UPDATE', 'the right one takes its place', async () => {
		await click('Look for a newer version')
		await click('Install and start again')
		await forEver()
	})
})()

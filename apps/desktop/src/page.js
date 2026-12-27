// Runs before SSMW's page, in the app's window only. The page finds `ssmwApp` and uses it for what a browser would do
// itself or can't do (apps/ui/src/platform.rs).
;((origin, system, kept) => {
	if (location.origin !== origin) {
		return
	}
	const invoke = window.__TAURI_INTERNALS__.invoke

	// The storage is empty at each start; the app has what was in it. Only once: the page may load again.
	if (!sessionStorage.getItem('ssmw.kept')) {
		sessionStorage.setItem('ssmw.kept', '1')
		for (const [key, value] of Object.entries(kept)) {
			localStorage.setItem(key, value)
		}
	}

	const PIECE = 4 * 1024 * 1024
	const writeAll = async (file, pieces) => {
		await invoke('start_file', { file })
		try {
			for await (const piece of pieces) {
				await invoke('piece_of_file', piece, { headers: { 'ssmw-file': String(file) } })
			}
			await invoke('end_file', { file })
		} catch (error) {
			await invoke('cancel_file', { file })
			throw error
		}
	}
	const write = (file, blob) =>
		writeAll(
			file,
			(async function* () {
				for (let at = 0; at < blob.size; at += PIECE) {
					yield new Uint8Array(await blob.slice(at, at + PIECE).arrayBuffer())
				}
			})()
		)
	/** What a page of the server answers, as it arrives: small bits together, and no more than the disk takes. */
	const arriving = async function* (answer) {
		const reader = answer.body.getReader()
		let piece = new Uint8Array(PIECE)
		let full = 0
		for (;;) {
			const { done, value } = await reader.read()
			for (let at = 0; at < (value?.length ?? 0); ) {
				const bit = value.subarray(at, at + PIECE - full)
				piece.set(bit, full)
				full += bit.length
				at += bit.length
				if (full === PIECE) {
					yield piece
					piece = new Uint8Array(PIECE)
					full = 0
				}
			}
			if (done) {
				if (full > 0) {
					yield piece.slice(0, full)
				}
				return
			}
		}
	}

	// The keys of two parts, ⌘K ⌘C and the like: the menu bar must leave the second one to the editor (src/menu.rs).
	if (system === 'macos') {
		let waiting = 0
		const over = () => {
			clearTimeout(waiting)
			waiting = 0
			invoke('second_key', { waiting: false })
		}
		addEventListener(
			'keydown',
			event => {
				if (['Meta', 'Shift', 'Control', 'Alt'].includes(event.key)) {
					return
				}
				if (waiting) {
					over()
				} else if (event.metaKey && event.code === 'KeyK' && !event.shiftKey && !event.altKey) {
					// As long as the editor waits.
					waiting = setTimeout(over, 4000)
					invoke('second_key', { waiting: true })
				}
			},
			true
		)
	}

	const listeners = new Map()
	// What happened before the page listens waits for it.
	const waiting = []
	const app = {
		keep: (key, value) => invoke('keep', { key, value }),
		// Asks where; null when the user changes their mind, else the file.
		save: async (name, kind, blob) => {
			const chosen = await invoke('choose_file', { name, kind })
			if (chosen) {
				await write(chosen.file, blob)
			}
			return chosen
		},
		write,
		open: (kinds, many) => invoke('choose_files', { kinds, many }),
		read: file => invoke('read_file', { file }),
		// Null, or a text that is another one after each change.
		changed: file => invoke('file_changed', { file }),
		recent: () => invoke('recent_files'),
		forgetRecent: () => invoke('forget_recent_files'),
		toOpen: () => invoke('files_to_open'),
		// Asks where, then writes what `url` answers with, however large. Not a download of the web view: on macOS those
		// go out without the cookie.
		download: async (url, name) => {
			const chosen = await invoke('choose_file', { name, kind: null })
			if (chosen) {
				const answer = await fetch(url)
				if (!answer.ok) {
					throw `HTTP ${answer.status}`
				}
				await writeAll(chosen.file, arriving(answer))
			}
			return chosen
		},
		options: () => invoke('app_options'),
		setOptions: options => invoke('set_app_options', { options }),
		chooseFolder: () => invoke('choose_folder'),
		restart: () => invoke('restart_app'),
		canUpdate: () => invoke('can_update'),
		// The newer version, or null.
		lookForUpdate: () => invoke('look_for_update'),
		// The page hears of it as `update`: percent, or what went wrong.
		installUpdate: () => invoke('install_update'),
		openLink: url => invoke('open_link', { url }),
		system,
		menu: menu => invoke('set_menu', { menu }),
		notify: (title, body) => invoke('notify', { title, body }),
		unsaved: something => invoke('unsaved', { something }),
		closeAnswer: close => invoke('close_answer', { close }),
		listen: (name, listener) => {
			listeners.set(name, listener)
			for (const event of waiting.splice(0)) {
				tell(...event)
			}
		}
	}
	// Called by the app (src/window.rs).
	const tell = (name, detail) => {
		const listener = listeners.get(name)
		if (listener) {
			listener(detail)
		} else {
			waiting.push([name, detail])
		}
	}
	Object.defineProperty(app, 'tell', { value: tell })
	Object.defineProperty(window, 'ssmwApp', { value: Object.freeze(app) })
})(ORIGIN, SYSTEM, KEPT)

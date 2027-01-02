// CodeMirror 6 island for SSMW. The Rust/WASM app owns all state and smarts; this module only renders text.
// Rust binds to these exports via wasm-bindgen (apps/ui/src/editor.rs). Keep the surface small and stable.

import {
	autocompletion,
	type CompletionContext,
	type CompletionResult,
	closeBrackets,
	closeBracketsKeymap,
	completionKeymap,
	startCompletion
} from '@codemirror/autocomplete'
import {
	defaultKeymap,
	history,
	historyKeymap,
	indentWithTab,
	lineComment,
	lineUncomment,
	redo,
	selectAll,
	undo
} from '@codemirror/commands'
import { MSSQL, sql } from '@codemirror/lang-sql'
import { bracketMatching, foldGutter, foldKeymap, indentOnInput, syntaxHighlighting } from '@codemirror/language'
import { type Diagnostic, forceLinting, linter, nextDiagnostic } from '@codemirror/lint'
import { gotoLine, highlightSelectionMatches, openSearchPanel, search, searchKeymap } from '@codemirror/search'
import {
	Annotation,
	Compartment,
	EditorSelection,
	EditorState,
	type Extension,
	RangeSet,
	StateEffect,
	StateField,
	Transaction
} from '@codemirror/state'
import {
	drawSelection,
	EditorView,
	GutterMarker,
	gutter,
	highlightActiveLine,
	highlightActiveLineGutter,
	hoverTooltip,
	keymap,
	lineNumbers,
	rectangularSelection,
	showTooltip,
	type Tooltip
} from '@codemirror/view'
import { editorTheme, highlighting } from './look'
import { snippets } from './snippets'
import { sqlcmdLook, sqlcmdMode } from './sqlcmd'

export { setUserSnippets } from './snippets'

export interface EditorOptions {
	doc: string
	dark: boolean
	/** Called (debounced by the caller if needed) whenever the text changes. */
	onChange?: (doc: string) => void
	/** F5 / Ctrl+E / Cmd+Enter — run the selection, or everything when nothing is selected. */
	onExecute?: () => void
	/** Rust lexical checks (ssmw-tsql): problems in `doc` (UTF-16 offsets). */
	lint?: (doc: string) => Diagnostic[]
	/** Rust completion engine (ssmw-tsql): suggestions at `pos` in `doc`, or null. */
	complete?: (doc: string, pos: number) => (CompletionResult & { more: boolean }) | null
	/** Rust signature help: the function call around `pos`, or null. */
	signature?: (doc: string, pos: number) => Signature | null
	/** Rust hover text for the word at `pos`, or null. */
	hover?: (doc: string, pos: number) => string | null
	/** The editor's own texts in the user's language, by their English. */
	phrases?: Record<string, string>
}

export interface Signature {
	name: string
	params: string[]
	/** Index of the parameter being typed. */
	active: number
	/** Text after the parentheses, e.g. ` OVER (…)`. */
	suffix: string
	/** `name(params)`; false for `EXEC procedure params`. */
	call: boolean
}

/** `NAME(a, **b**, c)` with the parameter being typed in bold. */
function signatureDom(help: Signature): HTMLElement {
	const dom = document.createElement('div')
	dom.className = 'cm-signature'
	dom.append(help.call ? `${help.name}(` : `${help.name} `)
	help.params.forEach((param, i) => {
		if (i > 0) dom.append(', ')
		const span = document.createElement('span')
		span.textContent = param
		if (i === help.active) span.className = 'cm-signature-active'
		dom.append(span)
	})
	dom.append(help.call ? `)${help.suffix}` : help.suffix)
	return dom
}

/** Shows the signature of the function call the cursor is in, above the cursor, while typing its arguments. */
function signatureHelp(signature: NonNullable<EditorOptions['signature']>): Extension {
	return StateField.define<Tooltip | null>({
		create: () => null,
		update(value, tr) {
			if (!tr.docChanged && !tr.selection) return value
			const range = tr.state.selection.main
			if (!range.empty) return null
			const help = signature(tr.state.doc.toString(), range.head)
			if (!help) return null
			return { pos: range.head, above: true, strictSide: true, create: () => ({ dom: signatureDom(help) }) }
		},
		provide: field => showTooltip.from(field)
	})
}

/** Hovering a function, table, view or column shows what it is. */
function hoverInfo(hover: NonNullable<EditorOptions['hover']>): Extension {
	return hoverTooltip((view, pos) => {
		const text = hover(view.state.doc.toString(), pos)
		if (!text) return null
		return {
			pos,
			create: () => {
				const dom = document.createElement('div')
				dom.className = 'cm-hover-info'
				dom.textContent = text
				return { dom }
			}
		}
	})
}

const theme = new Compartment()

// Bookmarks (SSMS: Ctrl+K Ctrl+K toggles, Ctrl+K Ctrl+N / Ctrl+K Ctrl+P move, Ctrl+K Ctrl+L clears). Ctrl+N belongs
// to the browser, so F2 / Shift+F2 move too. Kept per editor while the window is open, following edits.
class BookmarkMarker extends GutterMarker {
	/** `spacer`: the invisible one that only sizes the gutter. */
	constructor(readonly spacer: boolean) {
		super()
	}

	override eq(other: GutterMarker): boolean {
		return other instanceof BookmarkMarker && other.spacer === this.spacer
	}

	override toDOM(view: EditorView): Node {
		const mark = document.createElement('span')
		mark.className = this.spacer ? 'cm-bookmark-spacer' : 'cm-bookmark'
		if (!this.spacer) mark.title = view.state.phrase('Bookmark')
		mark.textContent = '■'
		return mark
	}
}
const bookmarkMarker = new BookmarkMarker(false)
/** Toggle the bookmark of the line starting at this position. */
const toggleBookmarkAt = StateEffect.define<number>({ map: (pos, mapping) => mapping.mapPos(pos) })
const clearBookmarksEffect = StateEffect.define<null>()

const bookmarks = StateField.define<RangeSet<GutterMarker>>({
	create: () => RangeSet.empty,
	update(set, tr) {
		let next = set.map(tr.changes)
		for (const effect of tr.effects) {
			if (effect.is(clearBookmarksEffect)) next = RangeSet.empty
			if (effect.is(toggleBookmarkAt)) {
				const line = tr.state.doc.lineAt(effect.value)
				let marked = false
				next.between(line.from, line.to, () => {
					marked = true
				})
				next = marked
					? next.update({ filter: from => from < line.from || from > line.to })
					: next.update({ add: [bookmarkMarker.range(line.from)] })
			}
		}
		return next
	}
})

/** Line starts of the bookmarks, top to bottom, one per line. */
function bookmarkLines(state: EditorState): number[] {
	const lines = new Set<number>()
	const iter = state.field(bookmarks).iter()
	while (iter.value) {
		lines.add(state.doc.lineAt(iter.from).from)
		iter.next()
	}
	return [...lines].sort((a, b) => a - b)
}

function toggleBookmark(view: EditorView): boolean {
	view.dispatch({ effects: toggleBookmarkAt.of(view.state.selection.main.head) })
	return true
}

function clearBookmarks(view: EditorView): boolean {
	view.dispatch({ effects: clearBookmarksEffect.of(null) })
	return true
}

/** Moves to the next (or previous) bookmark, wrapping around. */
function gotoBookmark(forward: boolean) {
	return (view: EditorView): boolean => {
		const lines = bookmarkLines(view.state)
		if (lines.length === 0) return true
		const here = view.state.doc.lineAt(view.state.selection.main.head).from
		const before = lines.filter(l => l < here)
		const target = forward ? (lines.find(l => l > here) ?? lines[0]) : (before.pop() ?? lines[lines.length - 1])
		if (target !== undefined) {
			view.dispatch({ selection: { anchor: target }, scrollIntoView: true })
		}
		return true
	}
}

const bookmarkGutter: Extension = [
	bookmarks,
	gutter({
		class: 'cm-bookmark-gutter',
		markers: view => view.state.field(bookmarks),
		initialSpacer: () => new BookmarkMarker(true)
	})
]

/** SSMS's Ctrl+Shift+U / Ctrl+Shift+L: upper- or lower-case the selection. */
function changeCase(upper: boolean) {
	return (view: EditorView): boolean => {
		const { state } = view
		if (state.selection.ranges.every(r => r.empty)) return false
		view.dispatch(
			state.changeByRange(range => {
				const text = state.sliceDoc(range.from, range.to)
				const insert = upper ? text.toUpperCase() : text.toLowerCase()
				return {
					changes: { from: range.from, to: range.to, insert },
					range: EditorSelection.range(range.from, range.to)
				}
			})
		)
		return true
	}
}

/** What the Edit menu and the palette can ask of an editor, by name. */
const commands: Record<string, (view: EditorView) => boolean> = {
	undo,
	redo,
	selectAll,
	find: openSearchPanel,
	goToLine: gotoLine,
	comment: lineComment,
	uncomment: lineUncomment,
	upperCase: changeCase(true),
	lowerCase: changeCase(false),
	bookmark: toggleBookmark,
	nextBookmark: gotoBookmark(true),
	complete: startCompletion
}

/**
 * Asks Rust for suggestions; only pops up on its own after a word character or a dot (Ctrl+Space always). Where Rust
 * offers keywords (a statement can start there), the snippets come too.
 */
function completionSource(complete: NonNullable<EditorOptions['complete']>) {
	const validFor = /^[\w$#@[\]]*$/
	return (ctx: CompletionContext): CompletionResult | null => {
		const doc = ctx.state.doc.toString()
		const result = complete(doc, ctx.pos)
		if (!result || result.options.length === 0) {
			// Nothing matches the word typed (`createta`): snippets still do where a statement can start.
			const word = ctx.matchBefore(/\w+/)
			if (!word || /[.@#$[]/.test(ctx.state.sliceDoc(word.from - 1, word.from))) return null
			const there = complete(doc, word.from)
			return there?.options.some(o => o.type === 'keyword') ? { from: word.from, options: snippets(), validFor } : null
		}
		const typedWord = result.from < ctx.pos
		const afterDot = ctx.state.sliceDoc(ctx.pos - 1, ctx.pos) === '.'
		if (!ctx.explicit && !typedWord && !afterDot) return null
		const statement = !afterDot && result.options.some(o => o.type === 'keyword')
		const options = statement ? [...result.options, ...snippets()] : result.options
		// Typing on narrows the list down here, unless it was cut: then Rust is asked again.
		const { from, more } = result
		return more ? { from, options } : { from, options, validFor }
	}
}

/** Marks transactions copied from the other pane of a split editor, so they aren't copied back. */
const fromOtherPane = Annotation.define<boolean>()

/** Styles of the split container (a constructable sheet: the CSP allows those, not inline styles). */
const splitSheet = (() => {
	const sheet = new CSSStyleSheet()
	sheet.replaceSync(`
		.ssmw-split { display: flex; flex-direction: column; height: 100%; }
		.ssmw-pane { flex: 1 1 0; min-height: 0; }
		.ssmw-pane[hidden] { display: none; }
		.ssmw-pane-top { border-bottom: 3px solid var(--line2, #c4c4cf); }
	`)
	return sheet
})()

export class EditorHandle {
	/** The window's editor; with the split on, the bottom pane. Owns the undo history of what is typed in it. */
	readonly #view: EditorView
	#gone = false
	/** The top pane while the editor is split (same text, its own scroll position and selection). */
	#other: EditorView | null = null
	/** The pane that had focus last: Execute, selection and go-to-line work on it. */
	#last: EditorView
	readonly #top: HTMLElement
	readonly #root: ShadowRoot
	readonly #extensions: (primary: boolean) => Extension[]
	/** Errors SQL Server reported for the last run (one-based line, message); cleared when the text changes. */
	#server: { line: number; message: string }[] = []
	/** SQLCMD mode: directive lines shaded, `$(variables)` marked. */
	#sqlcmd = false

	constructor(parent: HTMLElement, given: EditorOptions) {
		const options = this.#whileThere(given)
		const execute = () => {
			options.onExecute?.()
			return true
		}
		// The editor lives in a shadow root so CodeMirror's styles go into constructable stylesheets, which the strict
		// CSP (`style-src 'self'`) allows; in the document itself it would inject a blocked <style> element.
		const root = parent.shadowRoot ?? parent.attachShadow({ mode: 'open' })
		this.#root = root
		root.adoptedStyleSheets = [...root.adoptedStyleSheets, splitSheet]
		const split = document.createElement('div')
		split.className = 'ssmw-split'
		// Code runs from left to right in every language.
		split.dir = 'ltr'
		this.#top = document.createElement('div')
		this.#top.className = 'ssmw-pane ssmw-pane-top'
		this.#top.hidden = true
		const main = document.createElement('div')
		main.className = 'ssmw-pane'
		split.append(this.#top, main)
		root.append(split)

		this.#extensions = (primary: boolean) => [
			EditorState.phrases.of(options.phrases ?? {}),
			EditorView.theme({ '.cm-panels': { direction: document.dir || 'ltr' } }),
			EditorView.contentAttributes.of({ 'aria-label': options.phrases?.['SQL editor'] ?? 'SQL editor' }),
			bookmarkGutter,
			lineNumbers(),
			highlightActiveLineGutter(),
			foldGutter(),
			history(),
			drawSelection(),
			rectangularSelection(),
			indentOnInput(),
			bracketMatching(),
			closeBrackets(),
			options.complete
				? autocompletion({ override: [completionSource(options.complete)], maxRenderedOptions: 200 })
				: autocompletion(),
			options.signature ? signatureHelp(options.signature) : [],
			options.hover ? hoverInfo(options.hover) : [],
			highlightActiveLine(),
			highlightSelectionMatches(),
			search({ top: true }),
			syntaxHighlighting(highlighting),
			sql({ dialect: MSSQL, upperCaseKeywords: true }),
			theme.of(editorTheme(options.dark)),
			sqlcmdMode.of(sqlcmdLook(this.#sqlcmd)),
			keymap.of([
				{ key: 'F5', run: execute, preventDefault: true },
				{ key: 'Mod-e', run: execute, preventDefault: true },
				{ key: 'Mod-Enter', run: execute, preventDefault: true },
				// SSMS: Ctrl+K Ctrl+C comments the selected lines, Ctrl+K Ctrl+U uncomments them.
				{ key: 'Mod-k Mod-c', run: lineComment, preventDefault: true },
				{ key: 'Mod-k Mod-u', run: lineUncomment, preventDefault: true },
				{ key: 'Mod-Shift-u', run: changeCase(true), preventDefault: true },
				{ key: 'Mod-Shift-l', run: changeCase(false), preventDefault: true },
				// SSMS: Ctrl+G goes to a line, Ctrl+J lists members (Ctrl+Space too).
				{ key: 'Mod-g', run: gotoLine, preventDefault: true },
				{ key: 'Mod-j', run: startCompletion, preventDefault: true },
				// Ctrl+D is SSMS's Results to Grid (the query window handles it), not "select next occurrence".
				{ key: 'Mod-d', run: () => true, preventDefault: true },
				{ key: 'Mod-k Mod-k', run: toggleBookmark, preventDefault: true },
				{ key: 'Mod-k Mod-n', run: gotoBookmark(true), preventDefault: true },
				{ key: 'Mod-k Mod-p', run: gotoBookmark(false), preventDefault: true },
				{ key: 'Mod-k Mod-l', run: clearBookmarks, preventDefault: true },
				// Visual Studio's next error (F8 is Object Explorer).
				{ key: 'Mod-Shift-F12', run: nextDiagnostic, preventDefault: true },
				{ key: 'F2', run: gotoBookmark(true), preventDefault: true },
				{ key: 'Shift-F2', run: gotoBookmark(false), preventDefault: true },
				...closeBracketsKeymap,
				...defaultKeymap,
				...searchKeymap,
				...historyKeymap,
				...foldKeymap,
				...completionKeymap,
				indentWithTab
			]),
			EditorView.domEventHandlers({
				focus: (_event, view) => {
					this.#last = view
				}
			}),
			// Text changes are reported once, from the main pane (the other pane's edits arrive there too).
			primary
				? EditorView.updateListener.of(update => {
						if (update.docChanged) {
							this.#server = []
							options.onChange?.(update.state.doc.toString())
						}
					})
				: [],
			linter(
				view => {
					const doc = view.state.doc
					const found: Diagnostic[] = options.lint?.(doc.toString()) ?? []
					for (const { line, message } of this.#server) {
						if (line < 1 || line > doc.lines) continue
						const l = doc.line(line)
						found.push({ from: l.from, to: Math.max(l.to, l.from + 1), severity: 'error', message })
					}
					return found
				},
				{ delay: 300 }
			)
		]
		// The editor measures its lines again once fonts being loaded are in: ask for them now, not on the first keyword.
		// Otherwise line numbers keep the fallback font's height and drift away from their lines.
		const mono = getComputedStyle(document.documentElement).getPropertyValue('--font-mono')
		for (const weight of [400, 500]) document.fonts.load(`${weight} 14px ${mono}`).catch(() => {})
		this.#view = new EditorView({
			parent: main,
			root,
			state: EditorState.create({ doc: options.doc, extensions: this.#extensions(true) }),
			dispatchTransactions: (trs, view) => this.#dispatch(trs, view, () => this.#other)
		})
		this.#last = this.#view
		document.fonts.addEventListener('loadingdone', this.#measure)
	}

	/** Text in a font that arrives later (Arabic, say) changes its line's height. */
	readonly #measure = (): void => {
		this.#view.requestMeasure()
		this.#other?.requestMeasure()
	}

	/** Applies transactions to `view` and copies their text changes to the other pane, if any. */
	#dispatch(trs: readonly Transaction[], view: EditorView, other: () => EditorView | null): void {
		view.update(trs)
		const target = other()
		if (!target) return
		for (const tr of trs) {
			if (tr.changes.empty || tr.annotation(fromOtherPane)) continue
			const annotations: Annotation<unknown>[] = [fromOtherPane.of(true)]
			const userEvent = tr.annotation(Transaction.userEvent)
			if (userEvent) annotations.push(Transaction.userEvent.of(userEvent))
			target.dispatch({ changes: tr.changes, annotations })
		}
	}

	/** SSMS's Window › Split: a second pane above on the same text, scrolled on its own. */
	setSplit(on: boolean): void {
		if (on === (this.#other !== null)) return
		if (on) {
			const other = new EditorView({
				parent: this.#top,
				root: this.#root,
				state: EditorState.create({ doc: this.#view.state.doc, extensions: this.#extensions(false) }),
				dispatchTransactions: (trs, view) => this.#dispatch(trs, view, () => this.#view)
			})
			// Start where the main pane is.
			other.dispatch({
				effects: EditorView.scrollIntoView(this.#view.state.selection.main.head, { y: 'start' })
			})
			this.#other = other
			this.#top.hidden = false
		} else {
			this.#other?.destroy()
			this.#other = null
			this.#top.hidden = true
			this.#last = this.#view
			this.#view.focus()
		}
	}

	isSplit(): boolean {
		return this.#other !== null
	}

	/** Both panes. */
	#views(): EditorView[] {
		return this.#other ? [this.#view, this.#other] : [this.#view]
	}

	getText(): string {
		return this.#view.state.doc.toString()
	}

	setText(text: string): void {
		this.#view.dispatch({ changes: { from: 0, to: this.#view.state.doc.length, insert: text } })
	}

	/** Selected text, or the whole document when the selection is empty (SSMS "execute" semantics). */
	getExecutableText(): string {
		const { from, to } = this.#last.state.selection.main
		return from === to ? this.getText() : this.#last.state.sliceDoc(from, to)
	}

	/** The selected text ('' when nothing is selected). */
	getSelectedText(): string {
		const { from, to } = this.#last.state.selection.main
		return this.#last.state.sliceDoc(from, to)
	}

	/** Zero-based line where {@link getExecutableText}'s text starts (maps server line numbers back to the editor). */
	getExecutableLine(): number {
		const { from, to } = this.#last.state.selection.main
		return from === to ? 0 : this.#last.state.doc.lineAt(from).number - 1
	}

	/** Selects one-based `line` (clamped), scrolls it into view and focuses the editor (Messages tab error links). */
	goToLine(line: number): void {
		const view = this.#last
		const doc = view.state.doc
		const target = doc.line(Math.min(Math.max(1, Math.floor(line)), doc.lines))
		view.dispatch({
			selection: { anchor: target.from, head: target.to },
			effects: EditorView.scrollIntoView(target.from, { y: 'center' })
		})
		view.focus()
	}

	/** Underlines lines SQL Server reported errors on (after Execute / Parse). */
	setServerDiagnostics(lines: { line: number; message: string }[]): void {
		this.#server = lines
		for (const view of this.#views()) forceLinting(view)
	}

	setDark(dark: boolean): void {
		for (const view of this.#views()) view.dispatch({ effects: theme.reconfigure(editorTheme(dark)) })
	}

	/** SQLCMD mode's look on or off (the window's SQLCMD toggle). */
	setSqlcmd(on: boolean): void {
		this.#sqlcmd = on
		for (const view of this.#views()) view.dispatch({ effects: sqlcmdMode.reconfigure(sqlcmdLook(on)) })
	}

	focus(): void {
		this.#last.focus()
	}

	/** Runs one of {@link commands} on the pane that had focus last. */
	command(name: string): void {
		this.#last.focus()
		commands[name]?.(this.#last)
	}

	/**
	 * Opens the completion list at the cursor — for metadata that arrived after the user typed. Only where typing
	 * would have opened it (right after a word character or a dot), and only while the editor has focus.
	 */
	suggest(): void {
		const view = this.#last
		const pos = view.state.selection.main.head
		const before = view.state.sliceDoc(Math.max(0, pos - 1), pos)
		if (view.hasFocus && /[\w.$#@\]]/.test(before)) startCompletion(view)
	}

	/** Completion and hints ask a moment after the last key; by then the window that answers may be closed. */
	#whileThere(options: EditorOptions): EditorOptions {
		const ask =
			<A extends unknown[], R>(answer?: (...about: A) => R | null) =>
			(...about: A) =>
				this.#gone ? null : (answer?.(...about) ?? null)
		return {
			...options,
			...(options.complete && { complete: ask(options.complete) }),
			...(options.signature && { signature: ask(options.signature) }),
			...(options.hover && { hover: ask(options.hover) }),
			lint: text => ask(options.lint)(text) ?? []
		}
	}

	destroy(): void {
		this.#gone = true
		document.fonts.removeEventListener('loadingdone', this.#measure)
		this.#other?.destroy()
		this.#view.destroy()
	}
}

export function createEditor(parent: HTMLElement, options: EditorOptions): EditorHandle {
	return new EditorHandle(parent, options)
}

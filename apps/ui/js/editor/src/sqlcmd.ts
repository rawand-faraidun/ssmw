// SQLCMD mode's look: directive lines (`:setvar`, `:on error`, `!!` …) shaded like SSMS shades them, and `$(variable)`
// references marked. Only while the window is in SQLCMD mode.

import { Compartment, type Extension, RangeSetBuilder } from '@codemirror/state'
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate } from '@codemirror/view'

const directive = Decoration.line({ class: 'cm-sqlcmd-directive' })
const variable = Decoration.mark({ class: 'cm-sqlcmd-variable' })
const DIRECTIVE = /^\s*(?::[A-Za-z]|!!)/
const VARIABLE = /\$\([A-Za-z_][\w]*\)/g

/** The decorations of the lines on screen. */
function decorate(view: EditorView): DecorationSet {
	const builder = new RangeSetBuilder<Decoration>()
	let next = 0
	for (const { from, to } of view.visibleRanges) {
		let pos = Math.max(from, next)
		while (pos <= to) {
			const line = view.state.doc.lineAt(pos)
			if (DIRECTIVE.test(line.text)) builder.add(line.from, line.from, directive)
			for (const m of line.text.matchAll(VARIABLE)) {
				builder.add(line.from + m.index, line.from + m.index + m[0].length, variable)
			}
			pos = line.to + 1
			next = pos
		}
	}
	return builder.finish()
}

const shading = ViewPlugin.fromClass(
	class {
		decorations: DecorationSet
		constructor(view: EditorView) {
			this.decorations = decorate(view)
		}
		update(update: ViewUpdate) {
			if (update.docChanged || update.viewportChanged) this.decorations = decorate(update.view)
		}
	},
	{ decorations: plugin => plugin.decorations }
)

const look = EditorView.baseTheme({
	'.cm-sqlcmd-directive': { backgroundColor: 'var(--soft)' },
	'.cm-sqlcmd-variable': { fontWeight: '600', color: 'var(--code-function)' }
})

/** Holds the SQLCMD look of an editor: on or off. */
export const sqlcmdMode = new Compartment()

export function sqlcmdLook(on: boolean): Extension {
	return on ? [shading, look] : []
}

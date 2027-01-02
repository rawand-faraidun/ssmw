// How the editor looks: the page's design tokens (CSS variables reach into the shadow root), so light and dark need
// no second palette here.

import { HighlightStyle } from '@codemirror/language'
import type { Extension } from '@codemirror/state'
import { EditorView } from '@codemirror/view'
import { tags as t } from '@lezer/highlight'

export const highlighting = HighlightStyle.define([
	{ tag: [t.keyword, t.operatorKeyword, t.modifier], color: 'var(--code-keyword)', fontWeight: '500' },
	{ tag: [t.string, t.special(t.brace)], color: 'var(--code-string)' },
	{ tag: [t.number, t.bool, t.null], color: 'var(--code-number)' },
	{ tag: [t.comment, t.lineComment, t.blockComment], color: 'var(--code-comment)' },
	{ tag: [t.standard(t.name), t.special(t.name)], color: 'var(--code-function)' },
	{ tag: t.typeName, color: 'var(--code-number)' },
	{ tag: [t.operator, t.punctuation, t.paren, t.squareBracket, t.separator], color: 'var(--ink2)' },
	{ tag: [t.name, t.special(t.string)], color: 'var(--ink)' }
])

/** A completion kind's icon: the page's icon set, as a mask. */
const icon = (name: string) => ({ maskImage: `var(--icon-${name})` })

const panel = { background: 'var(--leaf)', color: 'var(--ink)', border: '1px solid var(--line2)' }
const button = {
	height: '0.28rem',
	margin: '0',
	padding: '0 0.12rem',
	border: '1px solid var(--line2)',
	borderRadius: '0',
	background: 'var(--leaf)',
	color: 'var(--ink)',
	font: '500 0.13rem var(--font-ui)',
	cursor: 'pointer'
}

export function editorTheme(dark: boolean): Extension {
	return EditorView.theme(
		{
			'&': { height: '100%', fontSize: 'var(--code-size, 0.135rem)', color: 'var(--ink)' },
			'&.cm-focused': { outline: 'none' },
			'.cm-scroller': { fontFamily: 'var(--font-mono)', lineHeight: '1.7' },
			'.cm-content': { padding: '0.1rem 0', caretColor: 'var(--ink)' },
			'.cm-line': { padding: '0 0.16rem' },
			'.cm-cursor': { borderLeft: '2px solid var(--ink)' },
			'.cm-gutters': { background: 'var(--leaf2)', color: 'var(--ink3)', border: 'none' },
			'.cm-lineNumbers .cm-gutterElement': { minWidth: '0.3rem', fontSize: '0.11rem', padding: '0 0.04rem 0 0.06rem' },
			'.cm-foldGutter .cm-gutterElement': { padding: '0 0.04rem' },
			'.cm-activeLine': { background: 'color-mix(in srgb, var(--hover) 75%, transparent)' },
			'.cm-activeLineGutter': { background: 'var(--hover)', color: 'var(--ink)' },
			'& > .cm-scroller > .cm-selectionLayer .cm-selectionBackground': { background: 'var(--soft2)' },
			'&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground': { background: 'var(--soft2)' },
			'.cm-selectionMatch': { background: 'var(--soft)' },
			'&.cm-focused .cm-matchingBracket': { background: 'var(--soft2)', outline: '1px solid var(--p4)' },
			'.cm-foldPlaceholder': {
				border: '1px solid var(--line2)',
				borderRadius: '0',
				background: 'var(--leaf2)',
				color: 'var(--ink2)'
			},
			'.cm-tooltip': { ...panel, borderRadius: '0', boxShadow: 'var(--shadow)' },
			'.cm-signature, .cm-hover-info': { padding: '0.06rem 0.11rem', font: '0.125rem/1.5 var(--font-mono)' },
			'.cm-signature-active': { color: 'var(--accent-text)', fontWeight: '600', textDecoration: 'underline' },
			'.cm-tooltip.cm-tooltip-autocomplete > ul': {
				minWidth: '3.4rem',
				maxHeight: '2.7rem',
				fontFamily: 'var(--font-mono)',
				fontSize: '0.135rem'
			},
			'.cm-tooltip.cm-tooltip-autocomplete > ul > li': {
				display: 'flex',
				alignItems: 'center',
				height: '0.28rem',
				padding: '0 0.12rem',
				color: 'var(--ink)'
			},
			'.cm-tooltip-autocomplete ul li[aria-selected]': { background: 'var(--accent)', color: 'var(--on-accent)' },
			'.cm-completionMatchedText': { textDecoration: 'none', fontWeight: '600' },
			'.cm-completionDetail': {
				marginLeft: 'auto',
				paddingLeft: '0.28rem',
				color: 'var(--ink3)',
				fontSize: '0.12rem',
				fontStyle: 'normal'
			},
			'li[aria-selected] .cm-completionDetail': { color: 'inherit' },
			'.cm-completionInfo': {
				...panel,
				background: 'var(--leaf2)',
				padding: '0.12rem 0.14rem',
				font: '0.13rem/1.5 var(--font-ui)'
			},
			'.cm-completionIcon': {
				boxSizing: 'border-box',
				width: '0.14rem',
				height: '0.14rem',
				marginRight: '0.11rem',
				padding: '0',
				background: 'currentcolor',
				opacity: '0.75',
				maskSize: 'contain',
				maskRepeat: 'no-repeat',
				...icon('text-cursor-input')
			},
			'.cm-completionIcon::after': { display: 'none' },
			'.cm-completionIcon-class': icon('table-2'),
			'.cm-completionIcon-property': icon('columns-3'),
			'.cm-completionIcon-function, .cm-completionIcon-method': icon('square-function'),
			'.cm-completionIcon-namespace': icon('database'),
			'.cm-completionIcon-keyword': icon('code-xml'),
			'.cm-completionIcon-variable': icon('variable'),
			'.cm-completionIcon-type': icon('tag'),
			'.cm-panels': { background: 'var(--leaf2)', color: 'var(--ink)' },
			'.cm-panels-top': { borderBottom: '1px solid var(--line2)' },
			'.cm-panels-bottom': { borderTop: '1px solid var(--line2)' },
			'.cm-panel.cm-search, .cm-panel.cm-gotoLine': {
				display: 'flex',
				flexWrap: 'wrap',
				alignItems: 'center',
				gap: '0.06rem',
				padding: '0.08rem 0.4rem 0.08rem 0.12rem',
				font: '0.13rem var(--font-ui)'
			},
			'.cm-panel.cm-search br': { flexBasis: '100%', height: '0', content: '""' },
			'.cm-panel.cm-search label': {
				display: 'inline-flex',
				alignItems: 'center',
				gap: '0.05rem',
				margin: '0 0.04rem'
			},
			'.cm-panel input[type=checkbox]': { accentColor: 'var(--accent)', margin: '0' },
			'.cm-textfield': {
				height: '0.28rem',
				margin: '0',
				padding: '0 0.1rem',
				border: '1px solid var(--line2)',
				borderRadius: '0',
				background: 'var(--leaf)',
				color: 'var(--ink)',
				font: '0.13rem var(--font-mono)'
			},
			'.cm-textfield:focus': { outline: '1px solid var(--accent)', borderColor: 'var(--accent)' },
			'.cm-button': { ...button, backgroundImage: 'none' },
			'.cm-button:hover': { background: 'var(--hover)' },
			'.cm-panel.cm-search [name=close]': {
				top: '0.08rem',
				right: '0.1rem',
				width: '0.28rem',
				height: '0.28rem',
				color: 'var(--ink2)',
				fontSize: '0.18rem',
				cursor: 'pointer'
			},
			'.cm-searchMatch': { background: 'var(--warn-soft)', outline: '1px solid var(--warn)' },
			'.cm-searchMatch-selected': { background: 'var(--soft2)', outline: '1px solid var(--accent)' },
			'.cm-diagnostic': { padding: '0.06rem 0.11rem', font: '0.13rem/1.5 var(--font-ui)' },
			'.cm-diagnostic-error': { borderLeft: '3px solid var(--bad)' },
			'.cm-bookmark, .cm-bookmark-spacer': { color: 'var(--accent)', fontSize: '0.09rem', padding: '0 2px' }
		},
		{ dark }
	)
}

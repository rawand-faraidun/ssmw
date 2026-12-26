// Snippets in the completion list: SSMW's own (with fields Tab moves between) and the user's (scripts in their
// Snippets folder, inserted as they are — Ctrl+Shift+M fills in their template parameters). Offered where a statement
// can start (the Rust engine offers keywords there).

import { type Completion, snippetCompletion } from '@codemirror/autocomplete'

/** `[label, what it writes, template]`: `#{name}` is a field, `#{}` where the cursor ends. */
const BUILT_IN: [string, string, string][] = [
	[
		'createtable',
		'CREATE TABLE with a key',
		'CREATE TABLE #{schema}.#{table} (\n\tId int IDENTITY(1, 1) NOT NULL,\n\t#{column} #{type} NOT NULL,\n\tCONSTRAINT PK_#{table} PRIMARY KEY CLUSTERED (Id)\n);\n#{}'
	],
	[
		'createproc',
		'CREATE OR ALTER PROCEDURE',
		'CREATE OR ALTER PROCEDURE #{schema}.#{name}\n\t@#{parameter} #{type}\nAS\nBEGIN\n\tSET NOCOUNT ON;\n\t#{}\nEND;\n'
	],
	[
		'createview',
		'CREATE OR ALTER VIEW',
		'CREATE OR ALTER VIEW #{schema}.#{name}\nAS\nSELECT #{columns}\nFROM #{table};\n#{}'
	],
	[
		'createfunc',
		'CREATE OR ALTER FUNCTION (inline table)',
		'CREATE OR ALTER FUNCTION #{schema}.#{name} (@#{parameter} #{type})\nRETURNS TABLE\nAS\nRETURN\n\tSELECT #{columns}\n\tFROM #{table}\n\tWHERE #{condition};\n#{}'
	],
	[
		'createindex',
		'CREATE INDEX',
		'CREATE NONCLUSTERED INDEX IX_#{table}_#{column}\n\tON #{schema}.#{table} (#{column});\n#{}'
	],
	['addcolumn', 'ALTER TABLE … ADD', 'ALTER TABLE #{schema}.#{table}\n\tADD #{column} #{type} NULL;\n#{}'],
	['dropifexists', 'DROP … IF EXISTS', 'DROP #{TABLE} IF EXISTS #{schema}.#{name};\n#{}'],
	[
		'ifexists',
		'IF EXISTS (…) BEGIN … END',
		'IF EXISTS (SELECT 1 FROM #{table} WHERE #{condition})\nBEGIN\n\t#{}\nEND;'
	],
	['trycatch', 'BEGIN TRY … BEGIN CATCH', 'BEGIN TRY\n\t#{}\nEND TRY\nBEGIN CATCH\n\tTHROW;\nEND CATCH;'],
	[
		'transaction',
		'A transaction that rolls back on error',
		'SET XACT_ABORT ON;\nBEGIN TRY\n\tBEGIN TRANSACTION;\n\t#{}\n\tCOMMIT TRANSACTION;\nEND TRY\nBEGIN CATCH\n\tIF @@TRANCOUNT > 0 ROLLBACK TRANSACTION;\n\tTHROW;\nEND CATCH;'
	],
	['whileloop', 'WHILE loop', 'DECLARE @i int = 0;\nWHILE @i < #{count}\nBEGIN\n\t#{}\n\tSET @i += 1;\nEND;'],
	[
		'cursorloop',
		'Cursor over a query',
		'DECLARE @#{value} #{type};\nDECLARE c CURSOR LOCAL FAST_FORWARD FOR\n\tSELECT #{column} FROM #{table};\nOPEN c;\nFETCH NEXT FROM c INTO @#{value};\nWHILE @@FETCH_STATUS = 0\nBEGIN\n\t#{}\n\tFETCH NEXT FROM c INTO @#{value};\nEND;\nCLOSE c;\nDEALLOCATE c;'
	],
	[
		'cte',
		'WITH … AS (…) SELECT',
		'WITH #{name} AS (\n\tSELECT #{columns}\n\tFROM #{table}\n)\nSELECT *\nFROM #{name};\n#{}'
	],
	[
		'merge',
		'MERGE (upsert)',
		'MERGE #{target} AS t\nUSING #{source} AS s\n\tON t.#{key} = s.#{key}\nWHEN MATCHED THEN\n\tUPDATE SET #{column} = s.#{column}\nWHEN NOT MATCHED BY TARGET THEN\n\tINSERT (#{key}, #{column}) VALUES (s.#{key}, s.#{column});\n#{}'
	],
	[
		'paging',
		'ORDER BY … OFFSET … FETCH',
		'SELECT #{columns}\nFROM #{table}\nORDER BY #{column}\nOFFSET #{skip} ROWS FETCH NEXT #{take} ROWS ONLY;\n#{}'
	],
	['rownumber', 'ROW_NUMBER() OVER (…)', 'ROW_NUMBER() OVER (PARTITION BY #{partition} ORDER BY #{order}) AS #{alias}']
]

const builtIn: Completion[] = BUILT_IN.map(([label, detail, template]) =>
	snippetCompletion(template, { label, detail, type: 'snippet', boost: -10 })
)

let mine: Completion[] = []

/** The user's snippets: `[name, text]` pairs (replaced as a whole). */
export function setUserSnippets(list: [string, string][]): void {
	mine = list.map(([label, text]) => ({ label, apply: text, detail: 'my snippet', type: 'snippet', boost: -5 }))
}

/** Every snippet the completion list offers. */
export function snippets(): Completion[] {
	return [...mine, ...builtIn]
}

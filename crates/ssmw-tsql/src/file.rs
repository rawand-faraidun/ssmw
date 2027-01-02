//! Scripts as files: SSMS writes them in several encodings and with CR LF. A file that is opened and saved again keeps
//! both, so nothing but the edited lines changes.

/// How a file is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FileForm {
	pub encoding: Encoding,
	/// Lines end with CR LF.
	pub crlf: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encoding {
	#[default]
	Utf8,
	Utf8Bom,
	Utf16Le,
	Utf16Be,
}

/// What a file says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileText {
	/// Lines end with LF only.
	pub text: String,
	pub form: FileForm,
	/// Neither UTF-8 nor UTF-16: read as Windows-1252, which may be wrong. It is saved as UTF-8.
	pub guessed: bool,
}

const UTF8: &[u8] = &[0xEF, 0xBB, 0xBF];
const UTF16_LE: &[u8] = &[0xFF, 0xFE];
const UTF16_BE: &[u8] = &[0xFE, 0xFF];

/// Windows-1252 from 0x80 to 0x9F; the rest is Latin-1. The five bytes it leaves open keep their number.
const WINDOWS_1252: [char; 32] = [
	'€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘', '’',
	'“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
	let (pairs, rest) = bytes.as_chunks::<2>();
	let mut text: String = char::decode_utf16(pairs.iter().map(|pair| unit(*pair)))
		.map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
		.collect();
	if !rest.is_empty() {
		text.push(char::REPLACEMENT_CHARACTER);
	}
	text
}

/// Reads a script file.
#[must_use]
pub fn read(bytes: &[u8]) -> FileText {
	let mut guessed = false;
	let (raw, encoding) = if let Some(rest) = bytes.strip_prefix(UTF8) {
		(String::from_utf8_lossy(rest).into_owned(), Encoding::Utf8Bom)
	} else if let Some(rest) = bytes.strip_prefix(UTF16_LE) {
		(utf16(rest, u16::from_le_bytes), Encoding::Utf16Le)
	} else if let Some(rest) = bytes.strip_prefix(UTF16_BE) {
		(utf16(rest, u16::from_be_bytes), Encoding::Utf16Be)
	} else if let Ok(text) = std::str::from_utf8(bytes) {
		(text.to_owned(), Encoding::Utf8)
	} else {
		guessed = true;
		let char = |byte: &u8| match byte {
			0x80..=0x9F => WINDOWS_1252[usize::from(byte - 0x80)],
			_ => char::from(*byte),
		};
		(bytes.iter().map(char).collect(), Encoding::Utf8Bom)
	};
	let breaks = raw.matches('\n').count();
	let crlf = raw.matches("\r\n").count();
	FileText {
		text: raw.replace("\r\n", "\n").replace('\r', "\n"),
		form: FileForm {
			encoding,
			crlf: crlf * 2 > breaks,
		},
		guessed,
	}
}

/// The bytes of a file that says `text`, whose lines end with LF.
#[must_use]
pub fn write(text: &str, form: FileForm) -> Vec<u8> {
	let with_cr;
	let text = if form.crlf {
		with_cr = text.replace('\n', "\r\n");
		&with_cr
	} else {
		text
	};
	let wide = |mark: &[u8], bytes: fn(u16) -> [u8; 2]| {
		let mut out = mark.to_vec();
		out.extend(text.encode_utf16().flat_map(bytes));
		out
	};
	match form.encoding {
		Encoding::Utf8 => text.as_bytes().to_vec(),
		Encoding::Utf8Bom => [UTF8, text.as_bytes()].concat(),
		Encoding::Utf16Le => wide(UTF16_LE, u16::to_le_bytes),
		Encoding::Utf16Be => wide(UTF16_BE, u16::to_be_bytes),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_file_is_written_as_it_was_read() {
		let script = "SELECT N'سڵاو 😀';\r\nGO\r\n";
		let wide = |unit: fn(u16) -> [u8; 2]| script.encode_utf16().flat_map(unit).collect::<Vec<_>>();
		let files = [
			(script.as_bytes().to_vec(), Encoding::Utf8),
			([UTF8, script.as_bytes()].concat(), Encoding::Utf8Bom),
			([UTF16_LE, &wide(u16::to_le_bytes)].concat(), Encoding::Utf16Le),
			([UTF16_BE, &wide(u16::to_be_bytes)].concat(), Encoding::Utf16Be),
		];
		for (bytes, encoding) in files {
			let file = read(&bytes);
			assert_eq!(file.text, "SELECT N'سڵاو 😀';\nGO\n");
			assert_eq!(file.form, FileForm { encoding, crlf: true });
			assert!(!file.guessed);
			assert_eq!(write(&file.text, file.form), bytes);
		}
	}

	#[test]
	fn lines_end_as_most_of_them_did() {
		assert!(!read(b"a\nb\r\nc\n").form.crlf);
		assert!(read(b"a\r\nb\r\nc\n").form.crlf);
		assert_eq!(read(b"a\rb").text, "a\nb");
		assert_eq!(read(b"").form, FileForm::default());
	}

	#[test]
	fn other_encodings_are_guessed_and_saved_as_utf8() {
		let file = read(b"SELECT '\x80 voil\xE0'");
		assert_eq!(file.text, "SELECT '€ voilà'");
		assert!(file.guessed);
		assert_eq!(read(&write(&file.text, file.form)).text, file.text);
		assert!(!read(&write(&file.text, file.form)).guessed);
	}

	#[test]
	fn half_a_character_is_shown_as_unknown() {
		assert_eq!(read(b"\xFF\xFEa\0b").text, "a\u{FFFD}");
		assert_eq!(read(b"\xFF\xFE\x00\xD8").text, "\u{FFFD}");
	}
}

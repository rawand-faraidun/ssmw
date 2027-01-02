//! Zip files, written without compression: there is no deflate code in the page.

/// One table step of CRC-32 (IEEE) for each byte.
const CRC: [u32; 256] = {
	let mut table = [0; 256];
	let mut i = 0;
	while i < 256 {
		#[allow(clippy::cast_possible_truncation, reason = "below 256")]
		let mut crc = i as u32;
		let mut bit = 0;
		while bit < 8 {
			crc = if crc & 1 == 1 {
				(crc >> 1) ^ 0xEDB8_8320
			} else {
				crc >> 1
			};
			bit += 1;
		}
		table[i] = crc;
		i += 1;
	}
	table
};

/// CRC-32 as zip wants it, over parts that come one after the other. Starts at `!0`, ends with `!`.
fn crc32(crc: u32, bytes: &[u8]) -> u32 {
	bytes
		.iter()
		.fold(crc, |crc, b| (crc >> 8) ^ CRC[usize::from(crc.to_le_bytes()[0] ^ b)])
}

/// The names and places of a zip's files: its end is written from it.
#[derive(Default)]
struct Directory {
	entries: Vec<u8>,
	count: u16,
	/// Bytes written so far.
	at: u32,
}

impl Directory {
	/// What goes before a file's bytes. `None`: past what a zip without its 64-bit extension holds.
	fn file(&mut self, name: &str, size: u32, crc: u32) -> Option<Vec<u8>> {
		let name_len = u16::try_from(name.len()).ok()?;
		// Names are UTF-8, stored, no time, CRC, the two sizes, the name.
		let mut about = vec![20, 0, 0, 8, 0, 0, 0, 0, 0x21, 0];
		about.extend_from_slice(&crc.to_le_bytes());
		about.extend_from_slice(&size.to_le_bytes());
		about.extend_from_slice(&size.to_le_bytes());
		about.extend_from_slice(&name_len.to_le_bytes());

		self.entries.extend_from_slice(b"PK\x01\x02\x14\x00");
		self.entries.extend_from_slice(&about);
		self.entries.extend_from_slice(&[0; 12]);
		self.entries.extend_from_slice(&self.at.to_le_bytes());
		self.entries.extend_from_slice(name.as_bytes());

		let mut head = b"PK\x03\x04".to_vec();
		head.extend_from_slice(&about);
		head.extend_from_slice(&[0; 2]);
		head.extend_from_slice(name.as_bytes());
		self.at = self
			.at
			.checked_add(u32::try_from(head.len()).ok()?)?
			.checked_add(size)?;
		self.count = self.count.checked_add(1)?;
		Some(head)
	}

	fn end(self) -> Option<Vec<u8>> {
		let len = u32::try_from(self.entries.len()).ok()?;
		self.at.checked_add(len)?;
		let mut out = self.entries;
		out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
		out.extend_from_slice(&self.count.to_le_bytes());
		out.extend_from_slice(&self.count.to_le_bytes());
		out.extend_from_slice(&len.to_le_bytes());
		out.extend_from_slice(&self.at.to_le_bytes());
		out.extend_from_slice(&[0; 2]);
		Some(out)
	}
}

/// A zip in one piece. `None` past the 4 GiB it can hold.
pub(crate) fn zip(files: &[(&str, &[u8])]) -> Option<Vec<u8>> {
	let mut directory = Directory::default();
	let mut out = Vec::new();
	for (name, data) in files {
		let crc = !crc32(!0, data);
		out.extend(directory.file(name, u32::try_from(data.len()).ok()?, crc)?);
		out.extend_from_slice(data);
	}
	out.extend(directory.end()?);
	Some(out)
}

/// A zip whose files are written bit by bit; the browser keeps them, as with [`crate::platform::save`].
pub(crate) struct ZipFile {
	parts: js_sys::Array,
	directory: Directory,
	/// Where the head of the file in work goes, once its size is known; its name, CRC and size so far.
	open: Option<(u32, String, u32, u64)>,
	/// It became too large.
	full: bool,
}

impl ZipFile {
	pub(crate) fn new() -> Self {
		Self {
			parts: js_sys::Array::new(),
			directory: Directory::default(),
			open: None,
			full: false,
		}
	}

	/// Starts the next file.
	pub(crate) fn file(&mut self, name: &str) {
		self.close();
		let place = self.parts.push(&wasm_bindgen::JsValue::NULL) - 1;
		self.open = Some((place, name.to_owned(), !0, 0));
	}

	/// More of the file in work.
	pub(crate) fn add(&mut self, bytes: &[u8]) {
		if let Some((_, _, crc, size)) = &mut self.open {
			*crc = crc32(*crc, bytes);
			*size += bytes.len() as u64;
			self.parts.push(&js_sys::Uint8Array::from(bytes));
		}
	}

	fn close(&mut self) {
		let Some((place, name, crc, size)) = self.open.take() else {
			return;
		};
		let head = u32::try_from(size)
			.ok()
			.and_then(|size| self.directory.file(&name, size, !crc));
		match head {
			Some(head) => self.parts.set(place, js_sys::Uint8Array::from(&head[..]).into()),
			None => self.full = true,
		}
	}

	/// The parts to save. `None` past 4 GiB or 65,535 files.
	pub(crate) fn finish(mut self) -> Option<js_sys::Array> {
		self.close();
		if self.full {
			return None;
		}
		let end = self.directory.end()?;
		self.parts.push(&js_sys::Uint8Array::from(&end[..]));
		Some(self.parts)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn crc_matches_the_standard_check_value() {
		assert_eq!(!crc32(!0, b"123456789"), 0xCBF4_3926);
		assert_eq!(!crc32(crc32(!0, b"1234"), b"56789"), 0xCBF4_3926);
	}

	#[test]
	fn the_end_says_where_everything_is() {
		let file = zip(&[("a.sql", b"SELECT 1"), ("گ.sql", b"")]).expect("small");
		assert_eq!(&file[..4], b"PK\x03\x04");
		assert_eq!(&file[30..43], b"a.sqlSELECT 1");
		let end = &file[file.len() - 22..];
		assert_eq!(&end[..4], b"PK\x05\x06");
		assert_eq!(u16::from_le_bytes([end[10], end[11]]), 2);
		let at = u32::from_le_bytes([end[16], end[17], end[18], end[19]]) as usize;
		let len = u32::from_le_bytes([end[12], end[13], end[14], end[15]]) as usize;
		assert_eq!(&file[at..at + 4], b"PK\x01\x02");
		assert_eq!(at + len + 22, file.len());
		// The second entry points at the second file.
		let second = at + 46 + 5;
		let place = u32::from_le_bytes(file[second + 42..second + 46].try_into().expect("four")) as usize;
		assert_eq!(&file[place..place + 4], b"PK\x03\x04");
		assert_eq!(&file[place + 30..place + 36], "گ.sql".as_bytes());
	}
}

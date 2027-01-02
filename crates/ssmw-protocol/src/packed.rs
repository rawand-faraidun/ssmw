//! A reply's value encoded on its own, inside the frame. The browser decodes it where the value is used — in the
//! page's `#[lazy]` wasm chunk — so the first-load wasm doesn't carry a decoder for every page's form.

use std::fmt;
use std::marker::PhantomData;

use serde::de::{DeserializeOwned, Deserializer, SeqAccess, Visitor};
use serde::{Deserialize, Serialize, Serializer};

/// `T`, postcard-encoded.
pub struct Packed<T> {
	bytes: Vec<u8>,
	kind: PhantomData<fn() -> T>,
}

impl<T: Serialize> Packed<T> {
	/// Encodes `value`. One that can't be encoded (none of SSMW's types) gives nothing, which [`Packed::open`] refuses:
	/// the page says the reply was unexpected.
	pub fn new(value: &T) -> Self {
		Self {
			bytes: postcard::to_allocvec(value).unwrap_or_default(),
			kind: PhantomData,
		}
	}
}

impl<T: DeserializeOwned> Packed<T> {
	/// Decodes the value.
	///
	/// # Errors
	/// The bytes aren't a `T` (a server of another build, or nothing was encoded).
	pub fn open(&self) -> Result<T, crate::CodecError> {
		Ok(postcard::from_bytes(&self.bytes)?)
	}
}

impl<T> Clone for Packed<T> {
	fn clone(&self) -> Self {
		Self {
			bytes: self.bytes.clone(),
			kind: PhantomData,
		}
	}
}

impl<T> PartialEq for Packed<T> {
	fn eq(&self, other: &Self) -> bool {
		self.bytes == other.bytes
	}
}

impl<T> Eq for Packed<T> {}

impl<T> fmt::Debug for Packed<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "Packed({} bytes)", self.bytes.len())
	}
}

impl<T> Serialize for Packed<T> {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.serialize_bytes(&self.bytes)
	}
}

struct Bytes;

impl<'de> Visitor<'de> for Bytes {
	type Value = Vec<u8>;

	fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("bytes")
	}

	fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> Result<Vec<u8>, E> {
		Ok(v.to_vec())
	}

	fn visit_byte_buf<E: serde::de::Error>(self, v: Vec<u8>) -> Result<Vec<u8>, E> {
		Ok(v)
	}

	// For formats that write bytes as a sequence (postcard doesn't).
	fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<u8>, A::Error> {
		let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(1 << 16));
		while let Some(b) = seq.next_element()? {
			out.push(b);
		}
		Ok(out)
	}
}

impl<'de, T> Deserialize<'de> for Packed<T> {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		// Empty bytes still decode here (the frame stays readable); `open` is where they fail.
		let bytes = deserializer.deserialize_byte_buf(Bytes)?;
		Ok(Self {
			bytes,
			kind: PhantomData,
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_value_comes_back_from_inside_a_frame() {
		let value = (7_i32, String::from("job"), vec![true, false]);
		let packed = Packed::new(&value);
		let frame = postcard::to_allocvec(&packed).expect("encode");
		let back: Packed<(i32, String, Vec<bool>)> = postcard::from_bytes(&frame).expect("decode");
		assert_eq!(back.open().expect("open"), value);
	}
}

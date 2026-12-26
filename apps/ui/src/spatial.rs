//! `geometry` / `geography` values as SQL Server sends them (its CLR serialization, documented as MS-SSCLRT), read
//! into points, lines and rings for the Spatial tab. Circular arcs (version 2) are drawn through their points as
//! straight segments; Z and M values are read past and not drawn.

/// What a figure is drawn as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
	Point,
	Line,
	/// A polygon ring (outer or hole): filled with even-odd so holes stay open.
	Ring,
}

/// One drawable figure in plane coordinates: `x` east, `y` north (geography: longitude, latitude).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Figure {
	pub(crate) part: Part,
	pub(crate) points: Vec<(f64, f64)>,
	/// Index of the shape it belongs to, so a polygon's rings are one SVG path.
	pub(crate) shape: usize,
}

/// A parsed value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shape {
	pub(crate) srid: i32,
	pub(crate) figures: Vec<Figure>,
}

/// Whether a column's SQL type is spatial.
pub(crate) fn is_spatial(type_name: &str) -> bool {
	type_name.eq_ignore_ascii_case("geometry") || type_name.eq_ignore_ascii_case("geography")
}

struct Reader<'a> {
	bytes: &'a [u8],
	at: usize,
}

impl Reader<'_> {
	fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
		let slice = self.bytes.get(self.at..self.at + N)?;
		self.at += N;
		slice.try_into().ok()
	}

	fn u8(&mut self) -> Option<u8> {
		self.take::<1>().map(|b| b[0])
	}

	fn i32(&mut self) -> Option<i32> {
		self.take().map(i32::from_le_bytes)
	}

	fn f64(&mut self) -> Option<f64> {
		self.take().map(f64::from_le_bytes)
	}

	/// A count that the rest of the value can hold (`each` bytes per item), so a damaged value can't ask for a huge
	/// allocation.
	fn count(&mut self, each: usize) -> Option<usize> {
		let n = usize::try_from(self.i32()?).ok()?;
		(n.checked_mul(each)? <= self.bytes.len() - self.at).then_some(n)
	}

	fn skip(&mut self, n: usize) -> Option<()> {
		(self.at + n <= self.bytes.len()).then(|| self.at += n)
	}
}

const HAS_Z: u8 = 0x01;
const HAS_M: u8 = 0x02;
const SINGLE_POINT: u8 = 0x08;
const SINGLE_LINE: u8 = 0x10;

/// Open GIS types of the shapes that hold figures themselves (the rest are collections).
fn part_of(shape_type: u8) -> Option<Part> {
	match shape_type {
		1 => Some(Part::Point),
		2 | 8 | 9 => Some(Part::Line),
		3 | 10 => Some(Part::Ring),
		_ => None,
	}
}

/// Reads one serialized value; `geography` stores latitude first. `None` when the bytes aren't a value this reader
/// knows (a different UDT, a damaged value).
pub(crate) fn parse(bytes: &[u8], geography: bool) -> Option<Shape> {
	let mut r = Reader { bytes, at: 0 };
	let srid = r.i32()?;
	let version = r.u8()?;
	if !(1..=2).contains(&version) {
		return None;
	}
	let flags = r.u8()?;
	let point = |r: &mut Reader<'_>| -> Option<(f64, f64)> {
		let (a, b) = (r.f64()?, r.f64()?);
		Some(if geography { (b, a) } else { (a, b) })
	};
	let extra = usize::from(flags & HAS_Z != 0) + usize::from(flags & HAS_M != 0);
	if flags & (SINGLE_POINT | SINGLE_LINE) != 0 {
		let (n, part) = if flags & SINGLE_POINT != 0 {
			(1, Part::Point)
		} else {
			(2, Part::Line)
		};
		let points = (0..n).map(|_| point(&mut r)).collect::<Option<Vec<_>>>()?;
		return Some(Shape {
			srid,
			figures: vec![Figure { part, points, shape: 0 }],
		});
	}
	let n_points = r.count(16)?;
	let points = (0..n_points).map(|_| point(&mut r)).collect::<Option<Vec<_>>>()?;
	r.skip(n_points * 8 * extra)?;
	let n_figures = r.count(5)?;
	let figure_starts = (0..n_figures)
		.map(|_| {
			r.u8()?;
			usize::try_from(r.i32()?).ok()
		})
		.collect::<Option<Vec<_>>>()?;
	let n_shapes = r.count(9)?;
	let shapes = (0..n_shapes)
		.map(|_| {
			r.i32()?;
			let figure = r.i32()?;
			Some((figure, r.u8()?))
		})
		.collect::<Option<Vec<_>>>()?;

	let mut figures = Vec::new();
	for (i, &(first, kind)) in shapes.iter().enumerate() {
		let (Some(part), Ok(first)) = (part_of(kind), usize::try_from(first)) else {
			continue;
		};
		// A leaf shape's figures run up to the next shape that starts further on.
		let end = shapes[i + 1..]
			.iter()
			.filter_map(|&(f, _)| usize::try_from(f).ok())
			.find(|&f| f > first)
			.unwrap_or(n_figures);
		for f in first..end.min(n_figures) {
			let from = figure_starts[f];
			let to = figure_starts.get(f + 1).copied().unwrap_or(n_points);
			let pts = points.get(from..to.min(n_points))?.to_vec();
			if !pts.is_empty() {
				figures.push(Figure {
					part,
					points: pts,
					shape: i,
				});
			}
		}
	}
	Some(Shape { srid, figures })
}

/// The box around every point: `(min_x, min_y, max_x, max_y)`.
pub(crate) fn bounds<'a>(shapes: impl IntoIterator<Item = &'a Shape>) -> Option<(f64, f64, f64, f64)> {
	shapes
		.into_iter()
		.flat_map(|s| s.figures.iter())
		.flat_map(|f| f.points.iter())
		.filter(|(x, y)| x.is_finite() && y.is_finite())
		.fold(None, |b, &(x, y)| {
			Some(b.map_or((x, y, x, y), |(a, c, d, e): (f64, f64, f64, f64)| {
				(a.min(x), c.min(y), d.max(x), e.max(y))
			}))
		})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn bytes(parts: &[&[u8]]) -> Vec<u8> {
		parts.concat()
	}

	fn d(v: f64) -> [u8; 8] {
		v.to_le_bytes()
	}

	#[test]
	fn single_point_geography_swaps_to_longitude_first() {
		// geography::Point(47.65, -122.35, 4326): SRID, version 1, flags valid + single point, lat, long.
		let value = bytes(&[&4326_i32.to_le_bytes(), &[1, 0x0C], &d(47.65), &d(-122.35)]);
		let shape = parse(&value, true).expect("parse");
		assert_eq!(shape.srid, 4326);
		assert_eq!(
			shape.figures,
			[Figure {
				part: Part::Point,
				points: vec![(-122.35, 47.65)],
				shape: 0
			}]
		);
	}

	#[test]
	fn polygon_with_a_hole_and_a_collection() {
		// GEOMETRYCOLLECTION(POLYGON((0 0, 4 0, 4 4, 0 0), (1 1, 2 1, 2 2, 1 1)), LINESTRING(5 5, 6 6))
		let pts: Vec<u8> = [
			0., 0., 4., 0., 4., 4., 0., 0., 1., 1., 2., 1., 2., 2., 1., 1., 5., 5., 6., 6.,
		]
		.iter()
		.flat_map(|v: &f64| v.to_le_bytes())
		.collect();
		let value = bytes(&[
			&0_i32.to_le_bytes(),
			&[1, 0x04],
			&10_i32.to_le_bytes(),
			&pts,
			&3_i32.to_le_bytes(),
			&[2],
			&0_i32.to_le_bytes(),
			&[0],
			&4_i32.to_le_bytes(),
			&[1],
			&8_i32.to_le_bytes(),
			&3_i32.to_le_bytes(),
			&(-1_i32).to_le_bytes(),
			&0_i32.to_le_bytes(),
			&[7],
			&0_i32.to_le_bytes(),
			&0_i32.to_le_bytes(),
			&[3],
			&0_i32.to_le_bytes(),
			&2_i32.to_le_bytes(),
			&[2],
		]);
		let shape = parse(&value, false).expect("parse");
		let parts: Vec<_> = shape
			.figures
			.iter()
			.map(|f| (f.part, f.points.len(), f.shape))
			.collect();
		assert_eq!(parts, [(Part::Ring, 4, 1), (Part::Ring, 4, 1), (Part::Line, 2, 2)]);
		assert_eq!(bounds([&shape]), Some((0.0, 0.0, 6.0, 6.0)));
	}

	#[test]
	fn damaged_or_foreign_values_are_refused() {
		assert_eq!(parse(&[1, 2, 3], false), None);
		// hierarchyid-like bytes: version byte out of range.
		assert_eq!(parse(&[0, 0, 0, 0, 9, 0], false), None);
		// A point count far beyond the bytes.
		let value = bytes(&[&0_i32.to_le_bytes(), &[1, 0x04], &i32::MAX.to_le_bytes()]);
		assert_eq!(parse(&value, false), None);
	}
}

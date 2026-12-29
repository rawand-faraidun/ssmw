//! The documents: links that lead somewhere, and the GitHub wiki, which is a copy of the user guide.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

const GUIDE: &str = "docs/guide";
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// Every link and picture of the documents leads to a file, and to a heading of it when it names one.
pub(crate) fn check(root: &Path) -> Result<()> {
	let mut files = Vec::new();
	for dir in ["", "docker", "docs", "docs/adr", GUIDE] {
		files.extend(documents(&root.join(dir))?);
	}
	let mut texts = HashMap::new();
	for file in files {
		texts.insert(file.canonicalize()?, std::fs::read_to_string(&file)?);
	}
	let mut wrong = Vec::new();
	for (file, text) in &texts {
		let name = file.strip_prefix(root.canonicalize()?).unwrap_or(file).display();
		for target in links(text) {
			if outside(target) {
				continue;
			}
			let (path, heading) = target.split_once('#').unwrap_or((target, ""));
			let to = if path.is_empty() {
				Ok(file.clone())
			} else {
				file.with_file_name("").join(path).canonicalize()
			};
			let fine = to
				.is_ok_and(|to| heading.is_empty() || texts.get(&to).is_some_and(|t| headings(t).iter().any(|h| h == heading)));
			if !fine {
				wrong.push(format!("{name}: {target}"));
			}
		}
	}
	let index = std::fs::read_to_string(root.join(GUIDE).join("README.md"))?;
	for page in documents(&root.join(GUIDE))? {
		let page = file_name(&page);
		if page != "README.md" && !links(&index).contains(&page.as_str()) {
			wrong.push(format!("{GUIDE}/README.md doesn't name {page}"));
		}
	}
	if wrong.is_empty() {
		return Ok(());
	}
	wrong.sort();
	bail!("links that lead nowhere:\n  {}", wrong.join("\n  "))
}

/// Writes the wiki's pages into `out`: the pages of the guide under their titles, and the list at the side.
pub(crate) fn wiki(root: &Path, out: Option<&String>) -> Result<()> {
	let out = PathBuf::from(out.context("cargo xtask wiki <dir>")?);
	let guide = documents(&root.join(GUIDE))?
		.into_iter()
		.map(|file| Ok((file_name(&file), std::fs::read_to_string(&file)?)))
		.collect::<Result<BTreeMap<_, _>>>()?;
	std::fs::create_dir_all(&out)?;
	let pages = pages(&guide)?;
	for (name, text) in &pages {
		std::fs::write(out.join(name), text)?;
	}
	println!("{} pages in {}", pages.len(), out.display());
	Ok(())
}

fn pages(guide: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>> {
	let mut names = HashMap::new();
	for (file, text) in guide {
		let title = title(text).with_context(|| format!("{file} has no title"))?;
		names.insert(file.as_str(), page_name(file, title));
	}
	let mut pages = BTreeMap::new();
	for (file, text) in guide {
		// The wiki writes the name of a page over it.
		let body = text.split_once('\n').map_or("", |(_, body)| body).trim_start();
		pages.insert(
			format!("{}.md", names[file.as_str()]),
			replace_links(body, |to| address(to, &names)),
		);
	}
	let mut side = format!("**[User guide]({REPOSITORY}/wiki)**\n");
	for line in guide.get("README.md").context("no README.md")?.lines() {
		if let Some(group) = line.strip_prefix("## ") {
			let _ = write!(side, "\n**{group}**\n\n");
		} else if let Some(end) = line.strip_prefix("- [").and_then(|_| line.find(')')) {
			let _ = writeln!(side, "{}", replace_links(&line[..=end], |to| address(to, &names)));
		}
	}
	pages.insert("_Sidebar.md".to_owned(), side);
	pages.insert(
		"_Footer.md".to_owned(),
		format!(
			"Made from [{GUIDE}]({REPOSITORY}/tree/main/{GUIDE}): changes belong there, what is changed here is written over.\n"
		),
	);
	Ok(pages)
}

fn page_name(file: &str, title: &str) -> String {
	if file == "README.md" {
		return "Home".to_owned();
	}
	let words: String = title
		.chars()
		.filter(|c| c.is_alphanumeric() || " -".contains(*c))
		.collect();
	words.replace(' ', "-")
}

/// Where a link of the guide leads from the wiki.
fn address(to: &str, names: &HashMap<&str, String>) -> String {
	if outside(to) || to.starts_with('#') {
		return to.to_owned();
	}
	let (path, heading) = to
		.split_once('#')
		.map_or((to, String::new()), |(p, h)| (p, format!("#{h}")));
	if let Some(page) = names.get(path) {
		return format!("{REPOSITORY}/wiki/{page}{heading}");
	}
	let mut parts: Vec<&str> = GUIDE.split('/').collect();
	for part in path.split('/') {
		if part == ".." {
			parts.pop();
		} else {
			parts.push(part);
		}
	}
	let path = parts.join("/");
	if path.starts_with("docs/images/") {
		return format!("{REPOSITORY}/raw/main/{path}");
	}
	format!("{REPOSITORY}/blob/main/{path}{heading}")
}

fn outside(to: &str) -> bool {
	to.contains("://") || to.starts_with("mailto:")
}

fn documents(dir: &Path) -> Result<Vec<PathBuf>> {
	let mut files = Vec::new();
	for entry in std::fs::read_dir(dir).with_context(|| dir.display().to_string())? {
		let path = entry?.path();
		if path.extension().is_some_and(|e| e == "md") {
			files.push(path);
		}
	}
	files.sort();
	Ok(files)
}

fn file_name(path: &Path) -> String {
	path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn title(text: &str) -> Option<&str> {
	text.lines().next()?.strip_prefix("# ")
}

/// The lines outside of code blocks.
fn prose(text: &str) -> impl Iterator<Item = &str> {
	let mut code = false;
	text.lines().filter(move |line| {
		let fence = line.trim_start().starts_with("```");
		code ^= fence;
		!code && !fence
	})
}

/// The names of the headings, as GitHub makes them.
fn headings(text: &str) -> Vec<String> {
	let mut names: Vec<String> = Vec::new();
	for line in prose(text) {
		let heading = line.trim_start_matches('#');
		if heading.len() == line.len() || !heading.starts_with(' ') {
			continue;
		}
		let name: String = heading
			.trim()
			.to_lowercase()
			.chars()
			.filter(|c| c.is_alphanumeric() || " -_".contains(*c))
			.map(|c| if c == ' ' { '-' } else { c })
			.collect();
		let same = names.iter().filter(|n| **n == name).count();
		names.push(if same == 0 { name } else { format!("{name}-{same}") });
	}
	names
}

/// What comes before an address in a document.
const BEFORE: [(&str, char); 4] = [("](", ')'), ("src=\"", '"'), ("srcset=\"", '"'), ("href=\"", '"')];

/// The next address in a line: where it starts and ends.
fn next_link(line: &str, from: usize) -> Option<(usize, usize)> {
	BEFORE
		.iter()
		.filter_map(|(before, end)| {
			let start = from + line[from..].find(before)? + before.len();
			Some((start, start + line[start..].find(*end)?))
		})
		.min()
}

fn links(text: &str) -> Vec<&str> {
	let mut found = Vec::new();
	for line in prose(text) {
		let mut from = 0;
		while let Some((start, end)) = next_link(line, from) {
			found.push(&line[start..end]);
			from = end;
		}
	}
	found
}

fn replace_links(text: &str, to: impl Fn(&str) -> String) -> String {
	let mut out = String::with_capacity(text.len());
	let mut code = false;
	for line in text.split_inclusive('\n') {
		code ^= line.trim_start().starts_with("```");
		let mut from = 0;
		while !code && let Some((start, end)) = next_link(line, from) {
			out.push_str(&line[from..start]);
			out.push_str(&to(&line[start..end]));
			from = end;
		}
		out.push_str(&line[from..]);
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn headings_are_named_as_github_does() {
		let text = "# A title\n## Where the data is, and a copy of it\n```sh\n# not one\n```\n### Again\n### Again\n#no";
		assert_eq!(
			headings(text),
			["a-title", "where-the-data-is-and-a-copy-of-it", "again", "again-1"]
		);
	}

	#[test]
	fn the_wiki_is_the_guide_with_addresses_that_work_there() {
		let guide = BTreeMap::from([
			(
				"README.md".to_owned(),
				"# User guide\n\nAll. [About](../../README.md)\n\n## Start\n\n- [Tables, and data](data.md): both\n".to_owned(),
			),
			(
				"data.md".to_owned(),
				"# Tables, and data\n\n<img src=\"../images/a.webp\">\n[one](#x) [two](README.md) [three](data.md#x)\n\
				 [four](https://example.com/) [five](../adr/0001.md)\n```sh\n[six](data.md)\n```\n## X\n"
					.to_owned(),
			),
		]);
		let pages = pages(&guide).expect("both have a title");
		assert_eq!(
			pages.keys().collect::<Vec<_>>(),
			["Home.md", "Tables-and-data.md", "_Footer.md", "_Sidebar.md"]
		);
		assert_eq!(
			pages["Tables-and-data.md"],
			format!(
				"<img src=\"{REPOSITORY}/raw/main/docs/images/a.webp\">\n[one](#x) [two]({REPOSITORY}/wiki/Home) \
				 [three]({REPOSITORY}/wiki/Tables-and-data#x)\n[four](https://example.com/) \
				 [five]({REPOSITORY}/blob/main/docs/adr/0001.md)\n```sh\n[six](data.md)\n```\n## X\n"
			)
		);
		assert_eq!(
			pages["_Sidebar.md"],
			format!(
				"**[User guide]({REPOSITORY}/wiki)**\n\n**Start**\n\n- [Tables, and data]({REPOSITORY}/wiki/Tables-and-data)\n"
			)
		);
	}
}

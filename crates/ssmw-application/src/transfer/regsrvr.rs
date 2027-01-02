//! SSMS "Registered Servers" export files (`.regsrvr`, SFC/SML XML). Only Database Engine servers and groups are
//! read; saved passwords are DPAPI-encrypted for the exporting Windows user and can't be imported.

use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};

use crate::{Error, Result};

/// A server or group from the file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Item {
	pub(crate) is_group: bool,
	pub(crate) name: String,
	pub(crate) server_name: String,
	pub(crate) description: String,
	pub(crate) connection_string: String,
	/// Folder path of the parent (`["Prod", "EU"]`), from the `Parent` reference URI.
	pub(crate) parent: Vec<String>,
}

fn percent_decode(text: &str) -> String {
	let bytes = text.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'%'
			&& i + 2 < bytes.len()
			&& let Ok(b) = u8::from_str_radix(&text[i + 1..i + 3], 16)
		{
			out.push(b);
			i += 3;
			continue;
		}
		out.push(bytes[i]);
		i += 1;
	}
	String::from_utf8_lossy(&out).into_owned()
}

/// `/RegisteredServersStore/ServerGroup/DatabaseEngineServerGroup/ServerGroup/Prod/ServerGroup/EU` → `["Prod", "EU"]`;
/// `None` for other server types (Analysis Services, …).
fn folder_path(uri: &str) -> Option<Vec<String>> {
	let rest = uri.split_once("DatabaseEngineServerGroup")?.1;
	let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
	Some(
		parts
			.chunks(2)
			.filter(|c| c.len() == 2 && c[0] == "ServerGroup")
			.map(|c| percent_decode(c[1]))
			.collect(),
	)
}

fn assign(item: &mut Item, engine: &mut bool, field: &str, text: String) {
	match field {
		"Name" => item.name = text,
		"ServerName" => item.server_name = text,
		"Description" => item.description = text,
		"ConnectionStringWithEncryptedPassword" => item.connection_string = text,
		"Uri" => match folder_path(&text) {
			Some(path) => item.parent = path,
			None => *engine = false,
		},
		_ => {}
	}
}

pub(crate) fn parse(xml: &str) -> Result<Vec<Item>> {
	let invalid = |e: &dyn std::fmt::Display| Error::Invalid(format!("not a valid .regsrvr file: {e}"));
	let mut reader = Reader::from_str(xml);
	let mut items = Vec::new();
	// (item, depth of the object element, Database Engine?)
	let mut current: Option<(Item, usize, bool)> = None;
	// (field name, depth, text so far)
	let mut field: Option<(String, usize, String)> = None;
	let mut depth = 0usize;
	loop {
		match reader.read_event().map_err(|e| invalid(&e))? {
			Event::Start(e) => {
				depth += 1;
				let local = e.local_name().as_ref().to_owned();
				match &current {
					None if local == "RegisteredServer" || local == "ServerGroup" => {
						current = Some((
							Item {
								is_group: local == "ServerGroup",
								..Item::default()
							},
							depth,
							true,
						));
					}
					Some((_, d, _)) if depth == d + 1 || local == "Uri" => field = Some((local, depth, String::new())),
					_ => {}
				}
			}
			Event::Text(t) => {
				if let Some((_, _, text)) = &mut field {
					text.push_str(&t.xml_content(XmlVersion::Implicit1_0));
				}
			}
			Event::GeneralRef(r) => {
				if let Some((_, _, text)) = &mut field {
					if r.is_char_ref() {
						if let Some(c) = r.resolve_char_ref().map_err(|e| invalid(&e))? {
							text.push(c);
						}
					} else if let Some(v) = resolve_predefined_entity(&r.xml_content(XmlVersion::Implicit1_0)) {
						text.push_str(v);
					}
				}
			}
			Event::End(_) => {
				if let Some((name, d, _)) = &field
					&& *d == depth
					&& let Some((item, _, engine)) = &mut current
				{
					let name = name.clone();
					let text = field.take().map(|(_, _, t)| t.trim().to_owned()).unwrap_or_default();
					assign(item, engine, &name, text);
				}
				if let Some((_, d, _)) = &current
					&& depth == *d
				{
					let (item, _, engine) = current.take().unwrap_or_default();
					// The built-in root group itself is not a folder.
					let root = item.is_group && item.name == "DatabaseEngineServerGroup";
					if engine && !root && !item.name.is_empty() {
						items.push(item);
					}
				}
				depth = depth.saturating_sub(1);
			}
			Event::Eof => break,
			_ => {}
		}
	}
	Ok(items)
}

#[cfg(test)]
mod tests {
	use super::*;

	const SAMPLE: &str = r#"<?xml version="1.0"?>
<model xmlns="http://schemas.serviceml.org/smlif/2007/02">
  <definitions><document><data>
    <RegisteredServers:ServerGroup xmlns:RegisteredServers="http://schemas.microsoft.com/sqlserver/RegisteredServers/2007/08" xmlns:sfc="http://schemas.microsoft.com/sqlserver/sfc/serialization/2007/08" xmlns:sml="http://schemas.serviceml.org/sml/2007/02">
      <RegisteredServers:Parent><sfc:Reference sml:ref="true"><sml:Uri>/RegisteredServersStore/ServerGroup/DatabaseEngineServerGroup</sml:Uri></sfc:Reference></RegisteredServers:Parent>
      <RegisteredServers:Name type="string">Prod &amp; DR</RegisteredServers:Name>
      <RegisteredServers:Description type="string">Production</RegisteredServers:Description>
    </RegisteredServers:ServerGroup>
    <RegisteredServers:RegisteredServer xmlns:RegisteredServers="http://schemas.microsoft.com/sqlserver/RegisteredServers/2007/08" xmlns:sfc="http://schemas.microsoft.com/sqlserver/sfc/serialization/2007/08" xmlns:sml="http://schemas.serviceml.org/sml/2007/02">
      <RegisteredServers:Parent><sfc:Reference sml:ref="true"><sml:Uri>/RegisteredServersStore/ServerGroup/DatabaseEngineServerGroup/ServerGroup/Prod%20%26%20DR</sml:Uri></sfc:Reference></RegisteredServers:Parent>
      <RegisteredServers:Name type="string">Orders</RegisteredServers:Name>
      <RegisteredServers:ServerName type="string">sql01.corp,1433</RegisteredServers:ServerName>
      <RegisteredServers:ConnectionStringWithEncryptedPassword type="string">data source=sql01.corp,1433;user id=app;initial catalog=Orders;encrypt=True</RegisteredServers:ConnectionStringWithEncryptedPassword>
    </RegisteredServers:RegisteredServer>
    <RegisteredServers:RegisteredServer xmlns:RegisteredServers="http://schemas.microsoft.com/sqlserver/RegisteredServers/2007/08" xmlns:sml="http://schemas.serviceml.org/sml/2007/02">
      <RegisteredServers:Parent><sml:Uri>/RegisteredServersStore/ServerGroup/AnalysisServicesServerGroup</sml:Uri></RegisteredServers:Parent>
      <RegisteredServers:Name type="string">cube</RegisteredServers:Name>
    </RegisteredServers:RegisteredServer>
  </data></document></definitions>
</model>"#;

	#[test]
	fn reads_engine_groups_and_servers_only() {
		let items = parse(SAMPLE).expect("parse");
		assert_eq!(items.len(), 2, "{items:?}");
		assert!(items[0].is_group);
		assert_eq!(items[0].name, "Prod & DR");
		assert_eq!(items[0].parent, Vec::<String>::new());
		assert_eq!(items[1].name, "Orders");
		assert_eq!(items[1].server_name, "sql01.corp,1433");
		assert_eq!(items[1].parent, ["Prod & DR"]);
		assert!(items[1].connection_string.contains("user id=app"));
	}

	#[test]
	fn rejects_broken_xml() {
		assert!(parse("<a><b></a>").is_err());
	}
}

//! Metadata context: the Object Explorer tree.
//!
//! The tree mirrors SSMS: real objects (databases, tables, columns, …) are grouped under folder nodes
//! ("Tables", "Keys", "Programmability", …). Folders are pure layout — [`ObjectKind::folder_children`] defines
//! them; the SQL Server adapter only lists real objects for a folder.

use serde::{Deserialize, Serialize};

/// Every node type in Object Explorer. Variants ending in `Folder` are layout-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ObjectKind {
	Server,
	// server level
	DatabasesFolder,
	SystemDatabasesFolder,
	DatabaseSnapshotsFolder,
	Database,
	ServerSecurityFolder,
	LoginsFolder,
	Login,
	ServerRolesFolder,
	ServerRole,
	CredentialsFolder,
	Credential,
	ServerObjectsFolder,
	LinkedServersFolder,
	LinkedServer,
	EndpointsFolder,
	Endpoint,
	ServerTriggersFolder,
	ServerTrigger,
	BackupDevicesFolder,
	BackupDevice,
	ManagementFolder,
	ErrorLogsFolder,
	ErrorLog,
	ExtendedEventsFolder,
	XeSession,
	AgentFolder,
	JobsFolder,
	Job,
	AlertsFolder,
	Alert,
	OperatorsFolder,
	Operator,
	// database level
	TablesFolder,
	SystemTablesFolder,
	Table,
	ViewsFolder,
	View,
	SynonymsFolder,
	Synonym,
	ProgrammabilityFolder,
	StoredProceduresFolder,
	StoredProcedure,
	FunctionsFolder,
	TableValuedFunctionsFolder,
	ScalarFunctionsFolder,
	AggregateFunctionsFolder,
	Function,
	DatabaseTriggersFolder,
	DatabaseTrigger,
	TypesFolder,
	UserDefinedDataTypesFolder,
	UserDefinedTableTypesFolder,
	Type,
	SequencesFolder,
	Sequence,
	AssembliesFolder,
	Assembly,
	DatabaseSecurityFolder,
	UsersFolder,
	User,
	DatabaseRolesFolder,
	DatabaseRole,
	SchemasFolder,
	Schema,
	// object children
	ColumnsFolder,
	Column,
	KeysFolder,
	Key,
	ConstraintsFolder,
	Constraint,
	TriggersFolder,
	Trigger,
	IndexesFolder,
	Index,
	StatisticsFolder,
	Statistic,
	ParametersFolder,
	Parameter,
	// added later (kept at the end: the wire format numbers variants)
	ReplicationFolder,
	PublicationsFolder,
	Publication,
	AlwaysOnFolder,
	AvailabilityGroupsFolder,
	AvailabilityGroup,
	ServiceBrokerFolder,
	MessageTypesFolder,
	MessageType,
	ContractsFolder,
	Contract,
	QueuesFolder,
	Queue,
	BrokerServicesFolder,
	BrokerService,
	StorageFolder,
	FilegroupsFolder,
	Filegroup,
	PartitionFunctionsFolder,
	PartitionFunction,
	PartitionSchemesFolder,
	PartitionScheme,
	FullTextCatalogsFolder,
	FullTextCatalog,
	AsymmetricKeysFolder,
	AsymmetricKey,
	CertificatesFolder,
	Certificate,
	SymmetricKeysFolder,
	SymmetricKey,
	ScopedCredentialsFolder,
	ScopedCredential,
	ProxiesFolder,
	Proxy,
	/// A page, not a folder: Management › Database Mail.
	DatabaseMail,
	/// A page, not a folder: Management › Resource Governor.
	ResourceGovernor,
}

impl ObjectKind {
	/// Folder nodes shown under a node of this kind, in display order. Empty for leaves and for folders that list
	/// real objects.
	pub const fn folder_children(self) -> &'static [Self] {
		use ObjectKind as K;
		match self {
			K::Server => &[
				K::DatabasesFolder,
				K::ServerSecurityFolder,
				K::ServerObjectsFolder,
				K::ReplicationFolder,
				K::AlwaysOnFolder,
				K::ManagementFolder,
				K::AgentFolder,
			],
			K::ReplicationFolder => &[K::PublicationsFolder],
			K::AlwaysOnFolder => &[K::AvailabilityGroupsFolder],
			K::ServiceBrokerFolder => &[
				K::MessageTypesFolder,
				K::ContractsFolder,
				K::QueuesFolder,
				K::BrokerServicesFolder,
			],
			K::StorageFolder => &[
				K::FilegroupsFolder,
				K::PartitionFunctionsFolder,
				K::PartitionSchemesFolder,
				K::FullTextCatalogsFolder,
			],
			K::DatabasesFolder => &[K::SystemDatabasesFolder, K::DatabaseSnapshotsFolder],
			K::ServerSecurityFolder => &[K::LoginsFolder, K::ServerRolesFolder, K::CredentialsFolder],
			K::ServerObjectsFolder => &[
				K::BackupDevicesFolder,
				K::EndpointsFolder,
				K::LinkedServersFolder,
				K::ServerTriggersFolder,
			],
			K::ManagementFolder => &[
				K::ResourceGovernor,
				K::ExtendedEventsFolder,
				K::ErrorLogsFolder,
				K::DatabaseMail,
			],
			K::AgentFolder => &[K::JobsFolder, K::AlertsFolder, K::OperatorsFolder, K::ProxiesFolder],
			K::Database => &[
				K::TablesFolder,
				K::ViewsFolder,
				K::SynonymsFolder,
				K::ProgrammabilityFolder,
				K::ServiceBrokerFolder,
				K::StorageFolder,
				K::DatabaseSecurityFolder,
			],
			K::TablesFolder => &[K::SystemTablesFolder],
			K::ProgrammabilityFolder => &[
				K::StoredProceduresFolder,
				K::FunctionsFolder,
				K::DatabaseTriggersFolder,
				K::AssembliesFolder,
				K::TypesFolder,
				K::SequencesFolder,
			],
			K::FunctionsFolder => &[
				K::TableValuedFunctionsFolder,
				K::ScalarFunctionsFolder,
				K::AggregateFunctionsFolder,
			],
			K::TypesFolder => &[K::UserDefinedDataTypesFolder, K::UserDefinedTableTypesFolder],
			K::DatabaseSecurityFolder => &[
				K::UsersFolder,
				K::DatabaseRolesFolder,
				K::SchemasFolder,
				K::AsymmetricKeysFolder,
				K::CertificatesFolder,
				K::SymmetricKeysFolder,
				K::ScopedCredentialsFolder,
			],
			K::Table => &[
				K::ColumnsFolder,
				K::KeysFolder,
				K::ConstraintsFolder,
				K::TriggersFolder,
				K::IndexesFolder,
				K::StatisticsFolder,
			],
			K::View => &[
				K::ColumnsFolder,
				K::TriggersFolder,
				K::IndexesFolder,
				K::StatisticsFolder,
			],
			K::StoredProcedure | K::Function => &[K::ParametersFolder],
			_ => &[],
		}
	}

	/// Whether this is a layout-only folder.
	pub const fn is_folder(self) -> bool {
		use ObjectKind as K;
		matches!(
			self,
			K::DatabasesFolder
				| K::SystemDatabasesFolder
				| K::DatabaseSnapshotsFolder
				| K::ServerSecurityFolder
				| K::LoginsFolder
				| K::ServerRolesFolder
				| K::CredentialsFolder
				| K::ServerObjectsFolder
				| K::LinkedServersFolder
				| K::EndpointsFolder
				| K::ServerTriggersFolder
				| K::BackupDevicesFolder
				| K::ManagementFolder
				| K::ErrorLogsFolder
				| K::ExtendedEventsFolder
				| K::AgentFolder
				| K::JobsFolder
				| K::AlertsFolder
				| K::OperatorsFolder
				| K::TablesFolder
				| K::SystemTablesFolder
				| K::ViewsFolder
				| K::SynonymsFolder
				| K::ProgrammabilityFolder
				| K::StoredProceduresFolder
				| K::FunctionsFolder
				| K::TableValuedFunctionsFolder
				| K::ScalarFunctionsFolder
				| K::AggregateFunctionsFolder
				| K::DatabaseTriggersFolder
				| K::TypesFolder
				| K::UserDefinedDataTypesFolder
				| K::UserDefinedTableTypesFolder
				| K::SequencesFolder
				| K::AssembliesFolder
				| K::DatabaseSecurityFolder
				| K::UsersFolder
				| K::DatabaseRolesFolder
				| K::SchemasFolder
				| K::ColumnsFolder
				| K::KeysFolder
				| K::ConstraintsFolder
				| K::TriggersFolder
				| K::IndexesFolder
				| K::StatisticsFolder
				| K::ParametersFolder
				| K::ReplicationFolder
				| K::PublicationsFolder
				| K::AlwaysOnFolder
				| K::AvailabilityGroupsFolder
				| K::ServiceBrokerFolder
				| K::MessageTypesFolder
				| K::ContractsFolder
				| K::QueuesFolder
				| K::BrokerServicesFolder
				| K::StorageFolder
				| K::FilegroupsFolder
				| K::PartitionFunctionsFolder
				| K::PartitionSchemesFolder
				| K::FullTextCatalogsFolder
				| K::AsymmetricKeysFolder
				| K::CertificatesFolder
				| K::SymmetricKeysFolder
				| K::ScopedCredentialsFolder
				| K::ProxiesFolder
		)
	}

	/// The kind of a `sys.objects.type` code that Find object returns.
	pub fn from_object_type(code: &str) -> Option<Self> {
		Some(match code.trim() {
			"U" => Self::Table,
			"V" => Self::View,
			"P" | "PC" => Self::StoredProcedure,
			"FN" | "IF" | "TF" | "FS" | "FT" => Self::Function,
			"SN" => Self::Synonym,
			"SO" => Self::Sequence,
			_ => return None,
		})
	}

	/// Whether nodes of this kind can be expanded at all.
	pub const fn expandable(self) -> bool {
		use ObjectKind as K;
		self.is_folder()
			|| matches!(
				self,
				K::Server | K::Database | K::Table | K::View | K::StoredProcedure | K::Function
			)
	}

	/// Folder label as shown in the tree.
	/// What the node is, in words (the Properties pane's "Kind"): the folder's label, or the object's kind.
	pub const fn kind_label(self) -> &'static str {
		use ObjectKind as K;
		if let Some(folder) = self.folder_label() {
			return folder;
		}
		match self {
			K::Server => "Server",
			K::Database => "Database",
			K::Login => "Login",
			K::ServerRole => "Server role",
			K::Credential => "Credential",
			K::LinkedServer => "Linked server",
			K::Endpoint => "Endpoint",
			K::ServerTrigger => "Server trigger",
			K::BackupDevice => "Backup device",
			K::ErrorLog => "Error log",
			K::XeSession => "Extended Events session",
			K::Job => "Job",
			K::Alert => "Alert",
			K::Operator => "Operator",
			K::Table => "Table",
			K::View => "View",
			K::Synonym => "Synonym",
			K::StoredProcedure => "Stored procedure",
			K::Function => "Function",
			K::DatabaseTrigger => "Database trigger",
			K::Type => "Type",
			K::Sequence => "Sequence",
			K::Assembly => "Assembly",
			K::User => "User",
			K::DatabaseRole => "Database role",
			K::Schema => "Schema",
			K::Column => "Column",
			K::Key => "Key",
			K::Constraint => "Constraint",
			K::Trigger => "Trigger",
			K::Index => "Index",
			K::Statistic => "Statistic",
			K::Parameter => "Parameter",
			K::Publication => "Publication",
			K::AvailabilityGroup => "Availability group",
			K::MessageType => "Message type",
			K::Contract => "Contract",
			K::Queue => "Queue",
			K::BrokerService => "Service",
			K::Filegroup => "Filegroup",
			K::PartitionFunction => "Partition function",
			K::PartitionScheme => "Partition scheme",
			K::FullTextCatalog => "Full-text catalog",
			K::AsymmetricKey => "Asymmetric key",
			K::Certificate => "Certificate",
			K::SymmetricKey => "Symmetric key",
			K::ScopedCredential => "Database scoped credential",
			K::Proxy => "Proxy",
			_ => "Folder",
		}
	}

	pub const fn folder_label(self) -> Option<&'static str> {
		use ObjectKind as K;
		Some(match self {
			K::DatabasesFolder => "Databases",
			K::SystemDatabasesFolder => "System Databases",
			K::DatabaseSnapshotsFolder => "Database Snapshots",
			K::ServerSecurityFolder | K::DatabaseSecurityFolder => "Security",
			K::LoginsFolder => "Logins",
			K::ServerRolesFolder => "Server Roles",
			K::CredentialsFolder => "Credentials",
			K::ServerObjectsFolder => "Server Objects",
			K::LinkedServersFolder => "Linked Servers",
			K::EndpointsFolder => "Endpoints",
			K::BackupDevicesFolder => "Backup Devices",
			K::ManagementFolder => "Management",
			K::ErrorLogsFolder => "SQL Server Logs",
			K::ExtendedEventsFolder => "Extended Events",
			K::DatabaseMail => "Database Mail",
			K::ResourceGovernor => "Resource Governor",
			K::AgentFolder => "SQL Server Agent",
			K::JobsFolder => "Jobs",
			K::AlertsFolder => "Alerts",
			K::OperatorsFolder => "Operators",
			K::TablesFolder => "Tables",
			K::SystemTablesFolder => "System Tables",
			K::ViewsFolder => "Views",
			K::SynonymsFolder => "Synonyms",
			K::ProgrammabilityFolder => "Programmability",
			K::StoredProceduresFolder => "Stored Procedures",
			K::FunctionsFolder => "Functions",
			K::TableValuedFunctionsFolder => "Table-valued Functions",
			K::ScalarFunctionsFolder => "Scalar-valued Functions",
			K::AggregateFunctionsFolder => "Aggregate Functions",
			K::DatabaseTriggersFolder => "Database Triggers",
			K::TypesFolder => "Types",
			K::UserDefinedDataTypesFolder => "User-Defined Data Types",
			K::UserDefinedTableTypesFolder => "User-Defined Table Types",
			K::SequencesFolder => "Sequences",
			K::AssembliesFolder => "Assemblies",
			K::UsersFolder => "Users",
			K::DatabaseRolesFolder => "Roles",
			K::SchemasFolder => "Schemas",
			K::ColumnsFolder => "Columns",
			K::KeysFolder => "Keys",
			K::ConstraintsFolder => "Constraints",
			K::TriggersFolder | K::ServerTriggersFolder => "Triggers",
			K::IndexesFolder => "Indexes",
			K::StatisticsFolder => "Statistics",
			K::ParametersFolder => "Parameters",
			K::ReplicationFolder => "Replication",
			K::PublicationsFolder => "Local Publications",
			K::AlwaysOnFolder => "Always On High Availability",
			K::AvailabilityGroupsFolder => "Availability Groups",
			K::ServiceBrokerFolder => "Service Broker",
			K::MessageTypesFolder => "Message Types",
			K::ContractsFolder => "Contracts",
			K::QueuesFolder => "Queues",
			K::BrokerServicesFolder => "Services",
			K::StorageFolder => "Storage",
			K::FilegroupsFolder => "Filegroups",
			K::PartitionFunctionsFolder => "Partition Functions",
			K::PartitionSchemesFolder => "Partition Schemes",
			K::FullTextCatalogsFolder => "Full Text Catalogs",
			K::AsymmetricKeysFolder => "Asymmetric Keys",
			K::CertificatesFolder => "Certificates",
			K::SymmetricKeysFolder => "Symmetric Keys",
			K::ScopedCredentialsFolder => "Database Scoped Credentials",
			K::ProxiesFolder => "Proxies",
			_ => return None,
		})
	}
}

/// Where the catalog query for a listing folder runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
	/// Server level (`master` context).
	Server,
	/// Inside the node's database.
	Database,
	/// Inside the node's database, for the parent object (`object_id`).
	Object,
}

impl ObjectKind {
	/// For folders that list real objects: the kind of the listed objects and where the query runs.
	pub const fn listing(self) -> Option<(Self, Scope)> {
		use ObjectKind as K;
		use Scope::{Database as D, Object as O, Server as S};
		Some(match self {
			K::DatabasesFolder | K::SystemDatabasesFolder | K::DatabaseSnapshotsFolder => (K::Database, S),
			K::LoginsFolder => (K::Login, S),
			K::ServerRolesFolder => (K::ServerRole, S),
			K::CredentialsFolder => (K::Credential, S),
			K::LinkedServersFolder => (K::LinkedServer, S),
			K::EndpointsFolder => (K::Endpoint, S),
			K::ServerTriggersFolder => (K::ServerTrigger, S),
			K::BackupDevicesFolder => (K::BackupDevice, S),
			K::ExtendedEventsFolder => (K::XeSession, S),
			K::ErrorLogsFolder => (K::ErrorLog, S),
			K::JobsFolder => (K::Job, S),
			K::AlertsFolder => (K::Alert, S),
			K::OperatorsFolder => (K::Operator, S),
			K::TablesFolder | K::SystemTablesFolder => (K::Table, D),
			K::ViewsFolder => (K::View, D),
			K::SynonymsFolder => (K::Synonym, D),
			K::StoredProceduresFolder => (K::StoredProcedure, D),
			K::TableValuedFunctionsFolder | K::ScalarFunctionsFolder | K::AggregateFunctionsFolder => (K::Function, D),
			K::DatabaseTriggersFolder => (K::DatabaseTrigger, D),
			K::UserDefinedDataTypesFolder | K::UserDefinedTableTypesFolder => (K::Type, D),
			K::SequencesFolder => (K::Sequence, D),
			K::AssembliesFolder => (K::Assembly, D),
			K::UsersFolder => (K::User, D),
			K::DatabaseRolesFolder => (K::DatabaseRole, D),
			K::SchemasFolder => (K::Schema, D),
			K::ColumnsFolder => (K::Column, O),
			K::KeysFolder => (K::Key, O),
			K::ConstraintsFolder => (K::Constraint, O),
			K::TriggersFolder => (K::Trigger, O),
			K::IndexesFolder => (K::Index, O),
			K::StatisticsFolder => (K::Statistic, O),
			K::ParametersFolder => (K::Parameter, O),
			K::PublicationsFolder => (K::Publication, S),
			K::AvailabilityGroupsFolder => (K::AvailabilityGroup, S),
			K::MessageTypesFolder => (K::MessageType, D),
			K::ContractsFolder => (K::Contract, D),
			K::QueuesFolder => (K::Queue, D),
			K::BrokerServicesFolder => (K::BrokerService, D),
			K::FilegroupsFolder => (K::Filegroup, D),
			K::PartitionFunctionsFolder => (K::PartitionFunction, D),
			K::PartitionSchemesFolder => (K::PartitionScheme, D),
			K::FullTextCatalogsFolder => (K::FullTextCatalog, D),
			K::AsymmetricKeysFolder => (K::AsymmetricKey, D),
			K::CertificatesFolder => (K::Certificate, D),
			K::SymmetricKeysFolder => (K::SymmetricKey, D),
			K::ScopedCredentialsFolder => (K::ScopedCredential, D),
			K::ProxiesFolder => (K::Proxy, S),
			_ => return None,
		})
	}
}

/// Addresses one node within a connected server. Fields are filled as deep as the node sits in the tree.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ObjectRef {
	pub kind: ObjectKind,
	pub database: Option<String>,
	pub schema: Option<String>,
	/// Object name (table, procedure, login, job, …).
	pub name: Option<String>,
	/// Child name (column, index, key, trigger, parameter, statistic, constraint).
	pub child: Option<String>,
	/// `sys.objects.object_id` (or principal/job id) when known; speeds up catalog lookups.
	pub object_id: Option<i64>,
}

impl ObjectRef {
	/// The server root.
	pub const fn server() -> Self {
		Self {
			kind: ObjectKind::Server,
			database: None,
			schema: None,
			name: None,
			child: None,
			object_id: None,
		}
	}

	/// Same location, different kind — used to address a folder under this node.
	#[must_use]
	pub fn with_kind(&self, kind: ObjectKind) -> Self {
		Self { kind, ..self.clone() }
	}

	/// Folder nodes under this node (see [`ObjectKind::folder_children`]).
	pub fn folders(&self) -> Vec<ObjectNode> {
		self
			.kind
			.folder_children()
			.iter()
			.map(|&kind| ObjectNode {
				reference: self.with_kind(kind),
				label: kind.folder_label().unwrap_or_default().to_owned(),
				detail: None,
				measure: None,
				// Database Mail and Resource Governor open a page instead.
				expandable: kind.expandable(),
				state: NodeState::Normal,
			})
			.collect()
	}
}

/// Visual state of a node (disabled triggers, offline databases, …).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum NodeState {
	#[default]
	Normal,
	Disabled,
	Offline,
	Restoring,
	ReadOnly,
	SingleUser,
}

/// The size of an object, said beside its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Measure {
	/// Space of a database's files.
	Kilobytes(u64),
	/// Rows, as the metadata counts them.
	Rows(u64),
}

impl Measure {
	/// The bare number, to sort by.
	#[must_use]
	pub const fn amount(self) -> u64 {
		match self {
			Self::Kilobytes(n) | Self::Rows(n) => n,
		}
	}
}

/// One row in the Object Explorer tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectNode {
	pub reference: ObjectRef,
	/// Text shown in the tree (e.g. `sales.Customer`).
	pub label: String,
	/// Secondary text, e.g. a column's `(PK, int, not null)`.
	pub detail: Option<String>,
	/// How big it is.
	pub measure: Option<Measure>,
	pub expandable: bool,
	pub state: NodeState,
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn table_has_ssms_folders_in_order() {
		let r = ObjectRef {
			kind: ObjectKind::Table,
			database: Some("db".into()),
			..ObjectRef::server()
		};
		let labels: Vec<_> = r.folders().into_iter().map(|n| n.label).collect();
		assert_eq!(
			labels,
			["Columns", "Keys", "Constraints", "Triggers", "Indexes", "Statistics"]
		);
		assert!(
			r.folders()
				.iter()
				.all(|n| n.reference.database.as_deref() == Some("db"))
		);
	}

	#[test]
	fn every_folder_has_a_label_and_is_expandable() {
		let roots = [
			ObjectKind::Server,
			ObjectKind::Database,
			ObjectKind::Table,
			ObjectKind::View,
			ObjectKind::StoredProcedure,
		];
		let mut stack: Vec<ObjectKind> = roots.to_vec();
		let mut seen = 0;
		while let Some(kind) = stack.pop() {
			for &child in kind.folder_children() {
				assert!(child.folder_label().is_some(), "{child:?} needs a label");
				if matches!(child, ObjectKind::DatabaseMail | ObjectKind::ResourceGovernor) {
					assert!(!child.expandable(), "{child:?} opens a page");
					continue;
				}
				assert!(child.is_folder(), "{child:?} must be a folder");
				assert!(child.expandable());
				stack.push(child);
				seen += 1;
			}
		}
		assert!(seen > 30);
	}

	#[test]
	fn every_folder_either_lists_objects_or_only_holds_folders() {
		let mut stack = vec![
			ObjectKind::Server,
			ObjectKind::Database,
			ObjectKind::Table,
			ObjectKind::View,
			ObjectKind::Function,
		];
		while let Some(kind) = stack.pop() {
			for &child in kind.folder_children().iter().filter(|c| c.expandable()) {
				let lists = child.listing().is_some();
				let nests = !child.folder_children().is_empty();
				assert!(lists || nests, "{child:?} would always be empty");
				stack.push(child);
			}
		}
		assert_eq!(
			ObjectKind::ColumnsFolder.listing(),
			Some((ObjectKind::Column, Scope::Object))
		);
	}

	#[test]
	fn leaves_are_not_expandable() {
		assert!(!ObjectKind::Column.expandable());
		assert!(!ObjectKind::Login.expandable());
		assert!(ObjectKind::Table.expandable());
		assert!(ObjectKind::Column.folder_label().is_none());
	}
}

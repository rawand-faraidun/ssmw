use ssmw_domain::{Id, Timestamp};

/// Current time. Injected so use cases are deterministic in tests.
pub trait Clock: Send + Sync {
	fn now(&self) -> Timestamp;
}

/// Random identifiers.
pub trait IdGenerator: Send + Sync {
	fn new_id(&self) -> Id;
}

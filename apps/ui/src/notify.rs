//! Long runs say when they finish: in the corner of the page, and as a notification of the system while the user looks at
//! something else. Permission is asked when the user starts such a run.

use crate::notices::Kind;
use crate::platform;

/// Runs shorter than this finish without a notification.
const LONG_MS: f64 = 10_000.0;

/// Asks for permission to notify, once (call from a click that starts a long run).
pub(crate) fn ask() {
	platform::may_notify();
}

/// Tells the user `title` finished (`body`: how) when it took a while.
pub(crate) fn finished(title: &str, body: &str, kind: Kind, elapsed_ms: f64) {
	if elapsed_ms < LONG_MS {
		return;
	}
	crate::notices::tell(kind, title, body);
	platform::notify(title, body);
}

//! Long runs say when they finish: in the corner of the page, and as a browser notification while the page is in the
//! background. Permission is asked when the user starts such a run (browsers only ask from a click).

use crate::notices::Kind;
use web_sys::{Notification, NotificationOptions, NotificationPermission};

/// Runs shorter than this finish without a notification.
const LONG_MS: f64 = 10_000.0;

/// Asks for permission to notify, once (call from a click that starts a long run).
pub(crate) fn ask() {
	if Notification::permission() == NotificationPermission::Default {
		let _ = Notification::request_permission();
	}
}

/// Tells the user `title` finished (`body`: how) when it took a while.
pub(crate) fn finished(title: &str, body: &str, kind: Kind, elapsed_ms: f64) {
	if elapsed_ms < LONG_MS {
		return;
	}
	crate::notices::tell(kind, title, body);
	let away = web_sys::window().and_then(|w| w.document()).is_some_and(|d| d.hidden());
	if !away || Notification::permission() != NotificationPermission::Granted {
		return;
	}
	let options = NotificationOptions::new();
	options.set_body(body);
	options.set_tag("ssmw-finished");
	let _ = Notification::new_with_options(title, &options);
}

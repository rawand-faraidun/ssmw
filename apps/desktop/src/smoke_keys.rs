//! Presses keys as the keyboard would, in this app only: no permission of the system is needed for that.

use tauri::WebviewWindow;

/// `Cmd+Shift+U`: the modifiers, then the key.
#[cfg(target_os = "macos")]
pub(crate) async fn press(window: &WebviewWindow, keys: &str) -> Result<(), String> {
	let keys = keys.to_owned();
	let (told, wait) = tokio::sync::oneshot::channel();
	window
		.run_on_main_thread(move || {
			let _ = told.send(macos::press(&keys));
		})
		.map_err(|e| e.to_string())?;
	wait.await.map_err(|e| e.to_string())?
}

#[cfg(target_os = "macos")]
mod macos {
	use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
	use objc2_foundation::{MainThreadMarker, NSPoint, NSString};

	/// The place of a key on the keyboard, what it types, and what it types with Control.
	fn key(name: &str) -> Option<(u16, &'static str)> {
		Some(match name {
			"A" => (0, "a"),
			"K" => (40, "k"),
			"M" => (46, "m"),
			"N" => (45, "n"),
			"P" => (35, "p"),
			"T" => (17, "t"),
			"W" => (13, "w"),
			"Z" => (6, "z"),
			"1" => (18, "1"),
			"2" => (19, "2"),
			"," => (43, ","),
			"Tab" => (48, "\t"),
			"F1" => (122, "\u{F704}"),
			"F5" => (96, "\u{F708}"),
			_ => return None,
		})
	}

	pub(super) fn press(keys: &str) -> Result<(), String> {
		let main = MainThreadMarker::new().ok_or("not on the main thread")?;
		let app = NSApplication::sharedApplication(main);
		let window = app.windows().iter().find(|w| w.isVisible()).ok_or("no window")?;
		let mut flags = NSEventModifierFlags::empty();
		let mut typed = None;
		for part in keys.split('+') {
			match part {
				"Cmd" => flags |= NSEventModifierFlags::Command,
				"Ctrl" => flags |= NSEventModifierFlags::Control,
				"Alt" => flags |= NSEventModifierFlags::Option,
				"Shift" => flags |= NSEventModifierFlags::Shift,
				name => typed = Some(key(name).ok_or_else(|| format!("which key is {name}?"))?),
			}
		}
		let (code, text) = typed.ok_or("no key")?;
		let text = NSString::from_str(text);
		for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
			let event =
				NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
					kind,
					NSPoint::ZERO,
					flags,
					0.0,
					window.windowNumber(),
					None,
					&text,
					&text,
					false,
					code,
				)
				.ok_or("no event")?;
			app.postEvent_atStart(&event, false);
		}
		Ok(())
	}
}

#[cfg(target_os = "linux")]
pub(crate) async fn press(_window: &WebviewWindow, keys: &str) -> Result<(), String> {
	let keys = keys
		.replace("Cmd", "ctrl")
		.replace("Ctrl", "ctrl")
		.replace("Shift", "shift")
		.replace("Alt", "alt");
	let (before, key) = keys.rsplit_once('+').map_or(("", keys.as_str()), |(b, k)| (b, k));
	let key = if key.len() == 1 {
		key.to_lowercase()
	} else {
		key.to_owned()
	};
	let keys = if before.is_empty() {
		key
	} else {
		format!("{before}+{key}")
	};
	let run = move || {
		std::process::Command::new("xdotool")
			.args([
				"search",
				"--onlyvisible",
				"--name",
				"^SSMW$",
				"windowfocus",
				"--sync",
				"key",
				&keys,
			])
			.output()
	};
	let done = tauri::async_runtime::spawn_blocking(run)
		.await
		.map_err(|e| e.to_string())?
		.map_err(|e| format!("xdotool: {e}"))?;
	if done.status.success() {
		Ok(())
	} else {
		Err(format!("xdotool: {}", String::from_utf8_lossy(&done.stderr)))
	}
}

/// As `SendKeys` writes them: `^` Ctrl, `+` Shift, `%` Alt.
#[cfg(windows)]
pub(crate) async fn press(window: &WebviewWindow, keys: &str) -> Result<(), String> {
	window.set_focus().map_err(|e| e.to_string())?;
	let keys: String = keys
		.split('+')
		.map(|part| match part {
			"Cmd" | "Ctrl" => "^".to_owned(),
			"Shift" => "+".to_owned(),
			"Alt" => "%".to_owned(),
			key if key.len() == 1 => key.to_lowercase(),
			key => format!("{{{}}}", key.to_uppercase()),
		})
		.collect();
	let script =
		format!("Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait('{keys}')");
	let run = move || {
		std::process::Command::new("powershell")
			.args(["-NoProfile", "-Command", &script])
			.status()
	};
	let done = tauri::async_runtime::spawn_blocking(run)
		.await
		.map_err(|e| e.to_string())?
		.map_err(|e| format!("powershell: {e}"))?;
	if done.success() {
		Ok(())
	} else {
		Err(format!("powershell: {done}"))
	}
}

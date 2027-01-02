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
			"C" => (8, "c"),
			"D" => (2, "d"),
			"E" => (14, "e"),
			"F" => (3, "f"),
			"G" => (5, "g"),
			"K" => (40, "k"),
			"L" => (37, "l"),
			"M" => (46, "m"),
			"N" => (45, "n"),
			"P" => (35, "p"),
			"R" => (15, "r"),
			"S" => (1, "s"),
			"T" => (17, "t"),
			"U" => (32, "u"),
			"V" => (9, "v"),
			"W" => (13, "w"),
			"Z" => (6, "z"),
			"1" => (18, "1"),
			"2" => (19, "2"),
			"0" => (29, "0"),
			"-" => (27, "-"),
			"," => (43, ","),
			"Space" => (49, " "),
			"Enter" => (36, "\r"),
			"Escape" => (53, "\u{1b}"),
			"Backspace" => (51, "\u{7f}"),
			"ArrowUp" => (126, "\u{F700}"),
			"ArrowDown" => (125, "\u{F701}"),
			"ArrowLeft" => (123, "\u{F702}"),
			"ArrowRight" => (124, "\u{F703}"),
			"Home" => (115, "\u{F729}"),
			"End" => (119, "\u{F72B}"),
			"Tab" => (48, "\t"),
			"F1" => (122, "\u{F704}"),
			"F2" => (120, "\u{F705}"),
			"F4" => (118, "\u{F707}"),
			"F5" => (96, "\u{F708}"),
			"F7" => (98, "\u{F70A}"),
			"F8" => (100, "\u{F70B}"),
			"F10" => (109, "\u{F70D}"),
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
pub(crate) async fn press(window: &WebviewWindow, keys: &str) -> Result<(), String> {
	let has_it = || window.is_focused().map_err(|e| e.to_string());
	if !has_it()? {
		let find = ["search", "--onlyvisible", "--name", "^SSMW$", "windowfocus", "--sync"];
		xdotool(find.map(str::to_owned).to_vec()).await?;
		// The window hears later than the display that it has the keyboard, and drops what comes before.
		let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
		while !has_it()? {
			if std::time::Instant::now() > end {
				return Err("the window doesn't get the keyboard".to_owned());
			}
			tokio::time::sleep(std::time::Duration::from_millis(5)).await;
		}
	}
	let keys = keys
		.replace("Cmd", "ctrl")
		.replace("Ctrl", "ctrl")
		.replace("Shift", "shift")
		.replace("Alt", "alt");
	let (before, key) = keys.rsplit_once('+').map_or(("", keys.as_str()), |(b, k)| (b, k));
	let key = match key {
		"Enter" => "Return".to_owned(),
		"Backspace" => "BackSpace".to_owned(),
		"Space" => "space".to_owned(),
		"-" => "minus".to_owned(),
		key if key.len() == 1 => key.to_lowercase(),
		// By their numbers: for the names the tool of Ubuntu 26.04 holds Alt down as well.
		key => match key.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
			Some(n @ 1..=10) => (66 + n).to_string(),
			Some(n @ 11..=12) => (84 + n).to_string(),
			_ => key.trim_start_matches("Arrow").to_owned(),
		},
	};
	let keys = if before.is_empty() {
		key
	} else {
		format!("{before}+{key}")
	};
	// Without a window of its own the command presses the keys on the display, as a keyboard does.
	xdotool(vec!["key".to_owned(), keys]).await
}

#[cfg(target_os = "linux")]
async fn xdotool(command: Vec<String>) -> Result<(), String> {
	let run = move || std::process::Command::new("xdotool").args(command).output();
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
			"Space" => " ".to_owned(),
			"Escape" => "{ESC}".to_owned(),
			key if key.len() == 1 => key.to_lowercase(),
			key => format!("{{{}}}", key.trim_start_matches("Arrow").to_uppercase()),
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

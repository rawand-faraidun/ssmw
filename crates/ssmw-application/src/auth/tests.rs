use std::sync::Arc;

use super::accounts::display_name as accounts_display_name;
use super::*;
use crate::testing::{MemSessions, MemTokens, MemUsers, PlainHasher, SeqIds, TestClock};

pub(super) struct Harness {
	pub(super) auth: Auth,
	pub(super) clock: Arc<TestClock>,
	pub(super) sessions: Arc<MemSessions>,
	pub(super) users: Arc<MemUsers>,
}

pub(super) fn harness(mode: AuthMode) -> Harness {
	let clock = Arc::new(TestClock::default());
	clock.advance(1_000_000);
	let sessions = Arc::new(MemSessions::default());
	let users = Arc::new(MemUsers::default());
	let auth = Auth::new(
		mode,
		SessionPolicy {
			idle_ms: 60 * 60_000,
			absolute_ms: 24 * 60 * 60_000,
		},
		AuthDeps {
			users: users.clone(),
			sessions: sessions.clone(),
			tokens: Arc::new(MemTokens::default()),
			hasher: Arc::new(PlainHasher),
			clock: clock.clone(),
			ids: Arc::new(SeqIds::default()),
		},
	);
	Harness {
		auth,
		clock,
		sessions,
		users,
	}
}

#[tokio::test]
async fn first_run_setup_with_token() {
	let h = harness(AuthMode::Local);
	let Bootstrap::SetupToken(token) = h.auth.bootstrap(None).await.expect("bootstrap") else {
		panic!("token")
	};
	assert_eq!(token.len(), 64);
	assert!(h.auth.status().await.expect("status").setup_required);
	assert!(matches!(
		h.auth.setup("wrong", "admin", "long enough pw").await,
		Err(Error::Unauthorized)
	));
	assert!(matches!(
		h.auth.setup(&token, "admin", "short").await,
		Err(Error::Invalid(_))
	));
	let issued = h.auth.setup(&token, "admin", "long enough pw").await.expect("setup");
	assert_eq!(issued.user.role, Role::Admin);
	assert!(!h.auth.status().await.expect("status").setup_required);
	assert!(matches!(
		h.auth.setup(&token, "second", "long enough pw").await,
		Err(Error::Conflict(_))
	));
	assert_eq!(
		h.auth
			.authenticate(Some(&issued.token))
			.await
			.expect("auth")
			.map(|u| u.id),
		Some(issued.user.id)
	);
}

#[tokio::test]
async fn bootstrap_admin_from_environment() {
	let h = harness(AuthMode::Local);
	let b = h
		.auth
		.bootstrap(Some(("Root", "long enough pw")))
		.await
		.expect("bootstrap");
	assert_eq!(b, Bootstrap::AdminCreated(Username::new("root").expect("u")));
	assert_eq!(
		h.auth
			.bootstrap(Some(("other", "long enough pw")))
			.await
			.expect("again"),
		Bootstrap::Ready
	);
	assert_eq!(h.users.count().await.expect("count"), 1);
}

#[tokio::test]
async fn login_logout_and_session_expiry() {
	let h = harness(AuthMode::Local);
	h.auth
		.bootstrap(Some(("alice", "correct horse")))
		.await
		.expect("bootstrap");
	assert!(matches!(
		h.auth.login("alice", "nope", "1.1.1.1").await,
		Err(Error::Unauthorized)
	));
	assert!(matches!(
		h.auth.login("ghost", "correct horse", "1.1.1.1").await,
		Err(Error::Unauthorized)
	));
	let s = h.auth.login("ALICE", "correct horse", "1.1.1.1").await.expect("login");
	assert!(h.auth.authenticate(Some(&s.token)).await.expect("auth").is_some());
	assert!(h.auth.authenticate(Some("forged")).await.expect("auth").is_none());
	assert!(h.auth.authenticate(None).await.expect("auth").is_none());

	// Idle expiry: active use keeps it alive, an hour of silence ends it.
	h.clock.advance(50 * 60_000);
	assert!(h.auth.authenticate(Some(&s.token)).await.expect("auth").is_some());
	h.clock.advance(61 * 60_000);
	assert!(h.auth.authenticate(Some(&s.token)).await.expect("auth").is_none());
	assert!(h.sessions.0.lock().expect("lock").is_empty(), "expired session removed");

	let s = h.auth.login("alice", "correct horse", "1.1.1.1").await.expect("login");
	h.auth.logout(&s.token).await.expect("logout");
	assert!(h.auth.authenticate(Some(&s.token)).await.expect("auth").is_none());
}

#[tokio::test]
async fn an_idle_open_connection_does_not_keep_a_session_alive() {
	let h = harness(AuthMode::Local);
	h.auth
		.bootstrap(Some(("alice", "correct horse")))
		.await
		.expect("bootstrap");
	// Re-checks without activity confirm the session but don't push the idle timeout back.
	let s = h.auth.login("alice", "correct horse", "c").await.expect("login");
	h.clock.advance(50 * 60_000);
	assert!(
		h.auth
			.recheck(s.user.id, Some(&s.token), false)
			.await
			.expect("recheck")
			.is_some()
	);
	h.clock.advance(11 * 60_000);
	assert!(
		h.auth
			.recheck(s.user.id, Some(&s.token), false)
			.await
			.expect("recheck")
			.is_none(),
		"61 idle minutes"
	);
	// With activity they do.
	let s = h.auth.login("alice", "correct horse", "c").await.expect("login");
	h.clock.advance(50 * 60_000);
	assert!(
		h.auth
			.recheck(s.user.id, Some(&s.token), true)
			.await
			.expect("recheck")
			.is_some()
	);
	h.clock.advance(50 * 60_000);
	assert!(
		h.auth
			.recheck(s.user.id, Some(&s.token), true)
			.await
			.expect("recheck")
			.is_some()
	);
}

#[tokio::test]
async fn absolute_expiry_and_disabled_users() {
	let h = harness(AuthMode::Local);
	h.auth
		.bootstrap(Some(("alice", "correct horse")))
		.await
		.expect("bootstrap");
	let s = h.auth.login("alice", "correct horse", "c").await.expect("login");
	for _ in 0..25 {
		h.clock.advance(59 * 60_000);
		let _ = h.auth.authenticate(Some(&s.token)).await.expect("auth");
	}
	assert!(
		h.auth.authenticate(Some(&s.token)).await.expect("auth").is_none(),
		"24 h absolute limit"
	);

	let s = h.auth.login("alice", "correct horse", "c").await.expect("login");
	let mut user = h.users.list().await.expect("list").remove(0);
	user.disabled = true;
	h.users.update(&user).await.expect("update");
	assert!(h.auth.authenticate(Some(&s.token)).await.expect("auth").is_none());
	assert!(matches!(
		h.auth.login("alice", "correct horse", "c").await,
		Err(Error::Unauthorized)
	));
}

#[tokio::test]
async fn brute_force_is_throttled() {
	let h = harness(AuthMode::Local);
	h.auth
		.bootstrap(Some(("alice", "correct horse")))
		.await
		.expect("bootstrap");
	for _ in 0..5 {
		let _ = h.auth.login("alice", "bad", "9.9.9.9").await;
	}
	let err = h
		.auth
		.login("alice", "correct horse", "9.9.9.9")
		.await
		.expect_err("locked");
	assert!(err.to_string().contains("too many attempts"), "{err}");
	h.clock.advance(31_000);
	assert!(h.auth.login("alice", "correct horse", "9.9.9.9").await.is_ok());
}

#[tokio::test]
async fn none_mode_is_always_the_local_admin() {
	let h = harness(AuthMode::None);
	assert_eq!(h.auth.bootstrap(None).await.expect("bootstrap"), Bootstrap::Ready);
	let user = h.auth.authenticate(None).await.expect("auth").expect("local");
	assert_eq!(user.id, LOCAL_USER_ID);
	assert_eq!(user.role, Role::Admin);
	assert!(h.auth.login("local", "!", "c").await.is_err(), "no password sign-in");
	assert!(!h.auth.status().await.expect("status").setup_required);
}

#[tokio::test]
async fn turning_sign_in_on_keeps_the_built_in_users_data() {
	let users = Arc::new(MemUsers::default());
	let sessions = Arc::new(MemSessions::default());
	let deps = || AuthDeps {
		users: users.clone(),
		sessions: sessions.clone(),
		tokens: Arc::new(MemTokens::default()),
		hasher: Arc::new(PlainHasher),
		clock: Arc::new(TestClock::default()),
		ids: Arc::new(SeqIds::default()),
	};
	// Run without sign-in first.
	Auth::new(AuthMode::None, SessionPolicy::default(), deps())
		.bootstrap(None)
		.await
		.expect("none");
	// Then turn it on: setup is required, and the admin is the former built-in user (same id → same servers).
	let auth = Auth::new(AuthMode::Local, SessionPolicy::default(), deps());
	let Bootstrap::SetupToken(token) = auth.bootstrap(None).await.expect("local") else {
		panic!("setup expected")
	};
	assert!(auth.status().await.expect("status").setup_required);
	let issued = auth.setup(&token, "root", "long enough pw").await.expect("setup");
	assert_eq!(issued.user.id, LOCAL_USER_ID);
	assert_eq!(issued.user.username.as_str(), "root");
	assert_eq!(users.count().await.expect("count"), 1);
	assert!(!auth.status().await.expect("status").setup_required);
	assert!(auth.login("root", "long enough pw", "c").await.is_ok());
}

pub(super) async fn admin(h: &Harness) -> IssuedSession {
	h.auth
		.bootstrap(Some(("admin", "long enough pw")))
		.await
		.expect("bootstrap");
	h.auth.login("admin", "long enough pw", "c").await.expect("login")
}

#[tokio::test]
async fn admins_manage_accounts_and_sessions_end_with_access() {
	let h = harness(AuthMode::Local);
	let me = admin(&h).await.user;
	let ana = h
		.auth
		.create_user(&me, "ana", "  Ana B  ", Role::Operator, "ana's password")
		.await
		.expect("create");
	assert_eq!(ana.display_name, "Ana B");
	assert!(matches!(
		h.auth
			.create_user(&me, "ana", "", Role::Reader, "another password")
			.await,
		Err(Error::Conflict(_))
	));
	assert!(matches!(
		h.auth.create_user(&me, "bo", "", Role::Reader, "short").await,
		Err(Error::Invalid(_))
	));
	// Not an administrator: nothing.
	assert!(matches!(h.auth.users(&ana).await, Err(Error::Forbidden)));
	assert!(matches!(
		h.auth.create_user(&ana, "bo", "", Role::Admin, "long enough pw").await,
		Err(Error::Forbidden)
	));
	assert_eq!(h.auth.users(&me).await.expect("users").len(), 2);

	// A role change and disabling end the user's sessions; renaming doesn't.
	let s = h.auth.login("ana", "ana's password", "c").await.expect("login");
	let renamed = h.auth.rename_user(&me, ana.id, "ana.b").await.expect("rename");
	assert_eq!(renamed.username.as_str(), "ana.b");
	assert!(h.auth.authenticate(Some(&s.token)).await.expect("auth").is_some());
	let change = |role, disabled| UserChange {
		display_name: "Ana B".into(),
		role,
		disabled,
	};
	h.auth
		.change_user(&me, ana.id, change(Role::Reader, false))
		.await
		.expect("demote");
	assert!(h.auth.authenticate(Some(&s.token)).await.expect("auth").is_none());
	let s = h.auth.login("ana.b", "ana's password", "c").await.expect("login");
	h.auth
		.change_user(&me, ana.id, change(Role::Reader, true))
		.await
		.expect("disable");
	assert!(h.auth.authenticate(Some(&s.token)).await.expect("auth").is_none());
	assert!(h.auth.login("ana.b", "ana's password", "c").await.is_err());

	// A reset sets the password and ends sessions.
	h.auth
		.change_user(&me, ana.id, change(Role::Reader, false))
		.await
		.expect("enable");
	let s = h.auth.login("ana.b", "ana's password", "c").await.expect("login");
	h.auth
		.reset_password(&me, ana.id, "a brand new one")
		.await
		.expect("reset");
	assert!(h.auth.authenticate(Some(&s.token)).await.expect("auth").is_none());
	h.auth
		.login("ana.b", "a brand new one", "c")
		.await
		.expect("new password");
	assert!(matches!(
		h.auth.reset_password(&me, me.id, "a brand new one").await,
		Err(Error::Invalid(_))
	));

	h.auth.delete_user(&me, ana.id).await.expect("delete");
	assert!(matches!(h.auth.delete_user(&me, ana.id).await, Err(Error::NotFound)));
	assert_eq!(h.users.0.lock().expect("lock").len(), 1);
}

#[tokio::test]
async fn there_is_always_an_enabled_administrator() {
	let h = harness(AuthMode::Local);
	let me = admin(&h).await.user;
	let keep = |role, disabled| UserChange {
		display_name: "admin".into(),
		role,
		disabled,
	};
	assert!(matches!(
		h.auth.change_user(&me, me.id, keep(Role::Operator, false)).await,
		Err(Error::Invalid(_))
	));
	assert!(matches!(
		h.auth.change_user(&me, me.id, keep(Role::Admin, true)).await,
		Err(Error::Invalid(_))
	));
	assert!(matches!(h.auth.delete_user(&me, me.id).await, Err(Error::Invalid(_))));
	let other = h
		.auth
		.create_user(&me, "root", "", Role::Admin, "long enough pw")
		.await
		.expect("second admin");
	// The other one can go while this one stays; then this one is the last.
	h.auth
		.change_user(&me, other.id, keep(Role::Admin, true))
		.await
		.expect("disable the other");
	let disabled = h.auth.users(&me).await.expect("users");
	assert!(disabled.iter().any(|u| u.id == other.id && u.disabled));
	h.auth.delete_user(&me, other.id).await.expect("delete the other");
	// Display name only: fine for yourself.
	let renamed = h
		.auth
		.change_user(
			&me,
			me.id,
			UserChange {
				display_name: "The Admin".into(),
				role: Role::Admin,
				disabled: false,
			},
		)
		.await
		.expect("own display name");
	assert_eq!(renamed.display_name, "The Admin");
}

#[tokio::test]
async fn own_password_change_ends_other_sessions() {
	let h = harness(AuthMode::Local);
	let first = admin(&h).await;
	let second = h.auth.login("admin", "long enough pw", "c").await.expect("second");
	assert!(matches!(
		h.auth
			.change_password(&first.user, &first.token, "wrong one!!", "a new password")
			.await,
		Err(Error::Invalid(_))
	));
	assert!(matches!(
		h.auth
			.change_password(&first.user, &first.token, "long enough pw", "long enough pw")
			.await,
		Err(Error::Invalid(_))
	));
	assert!(matches!(
		h.auth
			.change_password(&first.user, &first.token, "long enough pw", "short")
			.await,
		Err(Error::Invalid(_))
	));
	h.auth
		.change_password(&first.user, &first.token, "long enough pw", "a new password")
		.await
		.expect("change");
	assert!(h.auth.authenticate(Some(&second.token)).await.expect("auth").is_none());
	assert!(h.auth.authenticate(Some(&first.token)).await.expect("auth").is_some());
	h.auth
		.login("admin", "a new password", "c")
		.await
		.expect("new password works");
	assert_eq!(h.sessions.0.lock().expect("lock").len(), 2);
}

#[tokio::test]
async fn wrong_current_passwords_are_throttled() {
	let h = harness(AuthMode::Local);
	let me = admin(&h).await.user;
	let mut throttled = false;
	for _ in 0..12 {
		if let Err(Error::Invalid(m)) = h
			.auth
			.change_password(&me, "t", "not it at all", "a new password")
			.await
			&& m.starts_with("too many")
		{
			throttled = true;
			break;
		}
	}
	assert!(throttled);
	let _ = &h.clock;
}

#[tokio::test]
async fn accounts_need_sign_in() {
	let h = harness(AuthMode::None);
	h.auth.bootstrap(None).await.expect("bootstrap");
	let local = h.auth.authenticate(None).await.expect("auth").expect("local");
	assert!(matches!(h.auth.users(&local).await, Err(Error::Invalid(_))));
	assert!(matches!(
		h.auth.change_password(&local, "t", "x", "a new password").await,
		Err(Error::Invalid(_))
	));
}

#[tokio::test]
async fn a_demoted_admin_cannot_use_the_role_their_socket_still_holds() {
	let h = harness(AuthMode::Local);
	let me = admin(&h).await.user;
	let bo = h
		.auth
		.create_user(&me, "bo", "", Role::Admin, "long enough pw")
		.await
		.expect("second admin");
	let back = |disabled| UserChange {
		display_name: "bo".into(),
		role: Role::Admin,
		disabled,
	};
	h.auth
		.change_user(
			&me,
			bo.id,
			UserChange {
				role: Role::Reader,
				..back(false)
			},
		)
		.await
		.expect("demote");
	// `bo` is the value an open socket took when it connected: still Admin.
	assert!(matches!(
		h.auth.change_user(&bo, bo.id, back(false)).await,
		Err(Error::Forbidden)
	));
	assert!(matches!(
		h.auth.create_user(&bo, "eve", "", Role::Admin, "long enough pw").await,
		Err(Error::Forbidden)
	));
	assert!(matches!(
		h.auth.reset_password(&bo, me.id, "long enough pw").await,
		Err(Error::Forbidden)
	));
	assert!(matches!(h.auth.delete_user(&bo, me.id).await, Err(Error::Forbidden)));
	// Disabled is the same.
	h.auth
		.change_user(&me, bo.id, back(true))
		.await
		.expect("re-promote, disabled");
	assert!(matches!(h.auth.users(&bo).await, Err(Error::Forbidden)));
}

#[test]
fn display_names_refuse_invisible_direction_marks() {
	let name = Username::new("ana").expect("name");
	assert!(accounts_display_name("Ana\u{202e}nimda", &name).is_err());
	assert!(accounts_display_name("Ana\u{200b}", &name).is_err());
	assert_eq!(accounts_display_name("ئانا", &name).expect("Kurdish"), "ئانا");
}

#[tokio::test]
async fn the_command_line_creates_users_and_resets_passwords() {
	let h = harness(AuthMode::Local);
	let me = admin(&h).await.user;
	let ana = h
		.auth
		.console_create_user("Ana", "", Role::Reader, "first password")
		.await
		.expect("create");
	assert_eq!((ana.username.as_str(), ana.role), ("ana", Role::Reader));
	assert!(matches!(
		h.auth
			.console_create_user("ana", "", Role::Reader, "first password")
			.await,
		Err(Error::Conflict(_))
	));
	let s = h.auth.login("ana", "first password", "c").await.expect("login");
	h.auth
		.change_user(
			&me,
			ana.id,
			UserChange {
				display_name: String::new(),
				role: Role::Reader,
				disabled: true,
			},
		)
		.await
		.expect("disable");
	// Without --enable the account stays disabled.
	h.auth
		.console_reset_password("ana", "second password", false)
		.await
		.expect("reset");
	assert!(h.auth.login("ana", "second password", "c").await.is_err());
	let back = h
		.auth
		.console_reset_password("ANA", "third password", true)
		.await
		.expect("reset and enable");
	assert!(!back.disabled);
	assert!(h.auth.authenticate(Some(&s.token)).await.expect("auth").is_none());
	h.auth.login("ana", "third password", "c").await.expect("login");
	assert!(matches!(
		h.auth.console_reset_password("nobody", "long enough pw", false).await,
		Err(Error::NotFound)
	));
	assert!(matches!(
		h.auth.console_reset_password("ana", "short", false).await,
		Err(Error::Invalid(_))
	));
}

#[tokio::test]
async fn the_command_line_leaves_setup_and_the_built_in_user_alone() {
	let h = harness(AuthMode::Local);
	assert!(matches!(
		h.auth
			.console_create_user("ana", "", Role::Admin, "long enough pw")
			.await,
		Err(Error::Invalid(_))
	));
	let none = harness(AuthMode::None);
	none.auth.bootstrap(None).await.expect("bootstrap");
	assert!(matches!(
		none.auth.console_reset_password("local", "long enough pw", true).await,
		Err(Error::Invalid(_))
	));
}

#[tokio::test]
async fn behind_a_proxy_the_header_names_the_account() {
	let h = harness(AuthMode::Proxy);
	// The first administrator is named, not whoever comes first.
	assert!(matches!(h.auth.bootstrap(None).await, Err(Error::Invalid(_))));
	assert_eq!(
		h.auth
			.bootstrap(Some(("Boss@Example.com", "")))
			.await
			.expect("bootstrap"),
		Bootstrap::AdminCreated(Username::new("boss@example.com").expect("u"))
	);
	assert!(!h.auth.status().await.expect("status").setup_required);
	let boss = h
		.auth
		.authenticate_proxy(Some("boss@example.com"))
		.await
		.expect("auth")
		.expect("known");
	assert_eq!(boss.role, Role::Admin);
	// No passwords: neither a sign-in nor a session token counts.
	assert!(matches!(
		h.auth.login("boss@example.com", "", "c").await,
		Err(Error::Invalid(_))
	));
	assert_eq!(h.auth.authenticate(Some("anything")).await.expect("auth"), None);
	// Unknown people are refused unless new users are let in.
	assert_eq!(h.auth.authenticate_proxy(Some("ana")).await.expect("auth"), None);
	assert_eq!(h.auth.authenticate_proxy(None).await.expect("auth"), None);
	assert_eq!(h.auth.authenticate_proxy(Some("not a name")).await.expect("auth"), None);
	assert_eq!(h.users.count().await.expect("count"), 1);
	// The re-check of an open socket reads the account as stored now.
	assert_eq!(
		h.auth.recheck(boss.id, None, false).await.expect("recheck"),
		Some(boss.clone())
	);
}

#[tokio::test]
async fn behind_a_proxy_new_people_get_the_configured_role() {
	let h = harness(AuthMode::Proxy);
	let auth = h.auth.with_new_proxy_users(Some(Role::Reader));
	auth.bootstrap(Some(("boss", ""))).await.expect("bootstrap");
	let ana = auth
		.authenticate_proxy(Some("Ana"))
		.await
		.expect("auth")
		.expect("created");
	assert_eq!((ana.username.as_str(), ana.role), ("ana", Role::Reader));
	assert_eq!(
		auth.authenticate_proxy(Some("ana")).await.expect("auth"),
		Some(ana.clone())
	);
	assert_eq!(h.users.count().await.expect("count"), 2);
	// An administrator manages them (no password needed), but can't give them one.
	let boss = auth
		.authenticate_proxy(Some("boss"))
		.await
		.expect("auth")
		.expect("boss");
	let bea = auth
		.create_user(&boss, "bea", "", Role::Operator, "")
		.await
		.expect("created without a password");
	assert!(matches!(
		auth.reset_password(&boss, bea.id, "long enough pw").await,
		Err(Error::Invalid(_))
	));
	// Renaming yourself would make you someone else at the next request.
	assert!(matches!(
		auth.rename_user(&boss, boss.id, "chief").await,
		Err(Error::Invalid(_))
	));
	assert_eq!(
		auth
			.rename_user(&boss, bea.id, "bea@example.com")
			.await
			.expect("others can be renamed")
			.username
			.as_str(),
		"bea@example.com"
	);
	let off = auth
		.change_user(
			&boss,
			ana.id,
			UserChange {
				display_name: "Ana".into(),
				role: Role::Reader,
				disabled: true,
			},
		)
		.await
		.expect("disabled");
	assert!(off.disabled);
	assert_eq!(auth.authenticate_proxy(Some("ana")).await.expect("auth"), None);
	assert_eq!(auth.recheck(ana.id, None, true).await.expect("recheck"), None);
}

#[tokio::test]
async fn behind_a_proxy_the_builtin_user_is_nobody() {
	let h = harness(AuthMode::None);
	h.auth.bootstrap(None).await.expect("bootstrap");
	let proxy = Auth::new(
		AuthMode::Proxy,
		SessionPolicy::default(),
		AuthDeps {
			users: h.users.clone(),
			sessions: h.sessions.clone(),
			tokens: Arc::new(MemTokens::default()),
			hasher: Arc::new(PlainHasher),
			clock: h.clock.clone(),
			ids: Arc::new(SeqIds::default()),
		},
	)
	.with_new_proxy_users(Some(Role::Reader));
	assert_eq!(proxy.authenticate_proxy(Some("local")).await.expect("auth"), None);
	// The first administrator takes the built-in user over, with the servers it saved.
	proxy.bootstrap(Some(("boss", ""))).await.expect("bootstrap");
	let boss = proxy
		.authenticate_proxy(Some("boss"))
		.await
		.expect("auth")
		.expect("boss");
	assert_eq!(boss.id, LOCAL_USER_ID);
	// They are a real administrator now: the last one can't step down.
	let step_down = UserChange {
		display_name: "boss".into(),
		role: Role::Reader,
		disabled: false,
	};
	assert!(proxy.change_user(&boss, boss.id, step_down).await.is_err());
	let ana = proxy.authenticate_proxy(Some("ana")).await.expect("auth").expect("ana");
	let promoted = UserChange {
		display_name: "ana".into(),
		role: Role::Admin,
		disabled: false,
	};
	proxy.change_user(&boss, ana.id, promoted).await.expect("promoted");
	// With them counted, another administrator can be demoted again.
	let demoted = UserChange {
		display_name: "ana".into(),
		role: Role::Reader,
		disabled: false,
	};
	proxy.change_user(&boss, ana.id, demoted).await.expect("demoted");
}

#[tokio::test]
async fn read_only_makes_everyone_a_reader_for_now() {
	let h = harness(AuthMode::Local);
	let auth = h.auth.with_read_only(true);
	auth
		.bootstrap(Some(("root", "long enough pw")))
		.await
		.expect("bootstrap");
	assert!(auth.status().await.expect("status").read_only);
	let issued = auth.login("root", "long enough pw", "c").await.expect("login");
	assert_eq!(issued.user.role, Role::Reader);
	let me = auth.authenticate(Some(&issued.token)).await.expect("auth").expect("me");
	assert_eq!(me.role, Role::Reader);
	// Nobody manages accounts meanwhile; the stored role stays for when read-only ends.
	assert!(matches!(auth.users(&me).await, Err(Error::Forbidden)));
	let stored = h
		.users
		.find_by_username(&Username::new("root").expect("u"))
		.await
		.expect("find")
		.expect("root");
	assert_eq!(stored.user.role, Role::Admin);
}

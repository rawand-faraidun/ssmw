//! Server Roles (Login page) and Membership (User page): a check box per role. The change keeps only the roles
//! ticked or cleared, so saving doesn't undo someone else's change to the others.

use leptos::prelude::*;
use ssmw_domain::roles::{RoleMembership, toggle};

/// The card. `pinned`: a role it never leaves (sa's sysadmin), ticked and greyed out.
#[component]
pub(crate) fn RoleChecks(
	legend: &'static str,
	listed: Vec<RoleMembership>,
	changes: Signal<Vec<RoleMembership>>,
	set: Callback<Vec<RoleMembership>>,
	frozen: bool,
	pinned: Option<&'static str>,
	edited: Callback<()>,
) -> impl IntoView {
	let empty = listed.is_empty();
	let listed = StoredValue::new(listed);
	let boxes = move || {
		listed.with_value(|all| {
			all
				.iter()
				.map(|m| {
					let role = m.role.clone();
					let loaded = m.member;
					let fixed = loaded && pinned.is_some_and(|p| p.eq_ignore_ascii_case(&role));
					let name = role.clone();
					let checked = move || changes.with(|c| c.iter().find(|c| c.role == name).map_or(loaded, |c| c.member));
					view! {
						<label class="check">
							<input
								type="checkbox"
								disabled=fixed
								prop:checked=checked
								on:change=move |ev| {
									let on = event_target_checked(&ev);
									let mut next = changes.get_untracked();
									listed.with_value(|all| toggle(&mut next, all, &role, on));
									set.run(next);
									edited.run(());
								}
							/>
							<bdi dir="ltr">{m.role.clone()}</bdi>
							{fixed.then(|| view! { <span class="hint">{t!("(always)")}</span> })}
						</label>
					}
				})
				.collect_view()
		})
	};
	view! {
		<fieldset class="card" disabled=frozen>
			<legend>{legend}</legend>
			{if empty {
				view! { <p class="empty">{t!("No roles to show.")}</p> }.into_any()
			} else {
				view! {
					<p class="hint">{t!("Everyone is in public too.")}</p>
					<div class="checks role-checks">{boxes()}</div>
				}
					.into_any()
			}}
		</fieldset>
	}
}

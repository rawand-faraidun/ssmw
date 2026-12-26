//! Replies in the order the questions were asked.
//!
//! A screen reloads something whenever an input changes (the Properties pane on every selection, a query window's
//! completion metadata on every database switch) and shows each reply as it arrives. The server answers reads in
//! parallel, so an older, slower read can come back last and overwrite the newer answer. Here a screen's replies to
//! the same kind of read are held back until the earlier ones are in: the last thing asked is the last thing shown.
//! Other screens, and other kinds of reads on the same screen, don't wait for each other.

use std::collections::{HashMap, VecDeque};

use ssmw_protocol::CallId;

/// A screen and a kind of call ([`ssmw_protocol::Call::kind`]).
type Lane = (u32, u16);

pub(crate) struct InOrder<T> {
	lane_of: HashMap<CallId, Lane>,
	/// Calls in flight per lane, oldest first.
	lanes: HashMap<Lane, VecDeque<CallId>>,
	/// Replies that arrived before an older call of their lane.
	held: HashMap<CallId, T>,
}

impl<T> Default for InOrder<T> {
	fn default() -> Self {
		Self {
			lane_of: HashMap::new(),
			lanes: HashMap::new(),
			held: HashMap::new(),
		}
	}
}

impl<T> InOrder<T> {
	/// A read was sent.
	pub(crate) fn track(&mut self, id: CallId, screen: u32, kind: u16) {
		let lane = (screen, kind);
		self.lane_of.insert(id, lane);
		self.lanes.entry(lane).or_default().push_back(id);
	}

	/// A reply arrived. Returns what can be handed over now, oldest first: nothing while an older read of its lane
	/// is still out, several when it was the one others waited for. Calls that aren't tracked pass straight through.
	pub(crate) fn arrived(&mut self, id: CallId, reply: T) -> Vec<(CallId, T)> {
		let Some(lane) = self.lane_of.get(&id).copied() else {
			return vec![(id, reply)];
		};
		self.held.insert(id, reply);
		let mut ready = Vec::new();
		if let Some(queue) = self.lanes.get_mut(&lane) {
			while let Some(front) = queue.front().copied() {
				let Some(reply) = self.held.remove(&front) else {
					break;
				};
				queue.pop_front();
				self.lane_of.remove(&front);
				ready.push((front, reply));
			}
			if queue.is_empty() {
				self.lanes.remove(&lane);
			}
		}
		ready
	}

	/// The screen is gone: forgets its reads and returns those still in flight (to cancel them on the server).
	pub(crate) fn forget_screen(&mut self, screen: u32) -> Vec<CallId> {
		let ids: Vec<CallId> = self
			.lane_of
			.iter()
			.filter(|(_, lane)| lane.0 == screen)
			.map(|(id, _)| *id)
			.collect();
		for id in &ids {
			self.lane_of.remove(id);
			self.held.remove(id);
		}
		self.lanes.retain(|lane, _| lane.0 != screen);
		ids
	}

	pub(crate) fn clear(&mut self) {
		self.lane_of.clear();
		self.lanes.clear();
		self.held.clear();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const METADATA: u16 = 1;
	const PROPERTIES: u16 = 2;

	fn ids(ready: &[(CallId, &str)]) -> Vec<CallId> {
		ready.iter().map(|(id, _)| *id).collect()
	}

	#[test]
	fn a_newer_reply_waits_for_the_older_read_of_its_kind() {
		let mut order = InOrder::default();
		// A query window switches database twice in a row: three metadata reads, answered out of order.
		order.track(1, 7, METADATA);
		order.track(2, 7, METADATA);
		order.track(3, 7, METADATA);
		assert_eq!(ids(&order.arrived(3, "third")), Vec::<CallId>::new());
		assert_eq!(ids(&order.arrived(2, "second")), Vec::<CallId>::new());
		let ready = order.arrived(1, "first");
		assert_eq!(ready, vec![(1, "first"), (2, "second"), (3, "third")]);
		assert!(order.lanes.is_empty() && order.held.is_empty() && order.lane_of.is_empty());
	}

	#[test]
	fn other_kinds_and_other_screens_do_not_wait() {
		let mut order = InOrder::default();
		order.track(1, 7, METADATA);
		order.track(2, 7, PROPERTIES);
		order.track(3, 8, METADATA);
		assert_eq!(ids(&order.arrived(2, "properties")), vec![2]);
		assert_eq!(ids(&order.arrived(3, "another screen")), vec![3]);
		assert_eq!(ids(&order.arrived(1, "slow")), vec![1]);
		// Calls nobody tracked (actions, the shell's own) pass straight through.
		assert_eq!(ids(&order.arrived(99, "action")), vec![99]);
	}

	#[test]
	fn a_closed_screen_is_forgotten_with_its_held_replies() {
		let mut order = InOrder::default();
		order.track(1, 7, METADATA);
		order.track(2, 7, METADATA);
		order.track(3, 8, METADATA);
		assert_eq!(ids(&order.arrived(2, "held")), Vec::<CallId>::new());
		let mut gone = order.forget_screen(7);
		gone.sort_unstable();
		assert_eq!(gone, vec![1, 2]);
		// A late reply for a forgotten read is harmless, and the other screen is untouched.
		assert_eq!(ids(&order.arrived(1, "late")), vec![1]);
		assert_eq!(ids(&order.arrived(3, "other")), vec![3]);
		assert!(order.held.is_empty());
	}
}

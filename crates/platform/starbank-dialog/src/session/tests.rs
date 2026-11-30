use std::{cell::RefCell, rc::Rc, sync::mpsc, thread};

use super::{OwnedDialog, Session, prompt_choice};
use crate::{PromptChoice, PromptKind};

struct ObservedDialog {
	owner: thread::ThreadId,
	events: Rc<RefCell<Vec<&'static str>>>,
}

impl OwnedDialog for ObservedDialog {
	fn dispose(self) {
		assert_eq!(thread::current().id(), self.owner);
		self.events.borrow_mut().push("dispose");
	}
}

impl Drop for ObservedDialog {
	fn drop(&mut self) {
		assert_eq!(thread::current().id(), self.owner);
		self.events.borrow_mut().push("drop");
	}
}

#[test]
fn completion_runs_after_owner_disposal_and_without_pending_state_borrow() {
	let events = Rc::new(RefCell::new(Vec::new()));
	let observed = Rc::clone(&events);
	let session = Session::pending(
		ObservedDialog {
			owner: thread::current().id(),
			events: Rc::clone(&events),
		},
		None,
		Box::new(move |result| {
			assert_eq!(result, Some("selection"));
			assert_eq!(*observed.borrow(), ["dispose", "drop"]);
			observed.borrow_mut().push("complete");
		}),
	);
	let response = session
		.borrow_mut()
		.take()
		.expect("first response owns session");
	assert!(session.borrow_mut().take().is_none());
	response.finish(Some("selection"));
	assert_eq!(*events.borrow(), ["dispose", "drop", "complete"]);
}

#[test]
fn a_receiver_dropped_on_another_thread_cannot_dispose_the_owner_session() {
	let events = Rc::new(RefCell::new(Vec::new()));
	let observed = Rc::clone(&events);
	let (sender, receiver) = mpsc::sync_channel::<Option<()>>(1);
	let pending = Session::pending(
		ObservedDialog {
			owner: thread::current().id(),
			events: Rc::clone(&events),
		},
		None,
		Box::new(move |result| {
			assert_eq!(*observed.borrow(), ["dispose", "drop"]);
			assert!(sender.try_send(result).is_err());
		}),
	);
	thread::spawn(move || drop(receiver))
		.join()
		.expect("receiver thread");
	assert!(events.borrow().is_empty());
	let session = pending
		.borrow_mut()
		.take()
		.expect("owner response retains session");
	session.finish(None);
	assert_eq!(*events.borrow(), ["dispose", "drop"]);
}

#[test]
fn unknown_and_window_close_responses_never_authorize_an_operation() {
	use gtk::ResponseType;
	for kind in [
		PromptKind::ConfirmWarning,
		PromptKind::Unsaved { offer_save: true },
		PromptKind::Unsaved { offer_save: false },
	] {
		for response in [
			ResponseType::None,
			ResponseType::Cancel,
			ResponseType::DeleteEvent,
			ResponseType::Other(1),
		] {
			assert_eq!(prompt_choice(kind, response), PromptChoice::Cancel);
		}
	}
	assert_eq!(
		prompt_choice(PromptKind::ConfirmWarning, ResponseType::Ok),
		PromptChoice::Accept
	);
	assert_eq!(
		prompt_choice(PromptKind::Unsaved { offer_save: false }, ResponseType::Ok),
		PromptChoice::Discard
	);
	assert_eq!(
		prompt_choice(PromptKind::Unsaved { offer_save: true }, ResponseType::Yes),
		PromptChoice::Save
	);
	assert_eq!(
		prompt_choice(PromptKind::Unsaved { offer_save: true }, ResponseType::No),
		PromptChoice::Discard
	);
	assert_eq!(
		prompt_choice(PromptKind::Unsaved { offer_save: true }, ResponseType::Ok),
		PromptChoice::Cancel
	);
}

#[cfg(test)]
mod native;

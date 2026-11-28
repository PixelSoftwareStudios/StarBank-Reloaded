use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Weak;
use std::task::Wake;
use std::thread::{self, ThreadId};

use super::*;

#[derive(Debug, PartialEq, Eq)]
struct SetupRefused;

type Outcome = Result<Option<u8>, SetupRefused>;

struct MockDialog {
	events: Rc<RefCell<Vec<&'static str>>>,
	dropped: Arc<AtomicBool>,
	owner: ThreadId,
}

impl AsGtkDialog for MockDialog {
	fn gtk_dialog_ptr(&self) -> *mut GtkDialog {
		std::ptr::null_mut()
	}

	unsafe fn show(&self) {
		self.events.borrow_mut().push("show");
	}
}

impl Drop for MockDialog {
	fn drop(&mut self) {
		assert_eq!(
			thread::current().id(),
			self.owner,
			"GTK owner drops the dialog"
		);
		self.events.borrow_mut().push("drop");
		self.dropped.store(true, Ordering::Relaxed);
	}
}

struct ReentrantWake {
	state: Weak<Mutex<FutureState<Outcome, MockDialog>>>,
	expected_drop: Option<Arc<AtomicBool>>,
	calls: AtomicUsize,
}

impl Wake for ReentrantWake {
	fn wake(self: Arc<Self>) {
		let state = self.state.upgrade().expect("the response state is alive");
		let state = state.try_lock().expect("wake can reenter the future state");
		assert!(state.data.is_some(), "the result is visible at wake");
		assert!(state.dialog.is_none(), "the dialog is no longer in state");
		if let Some(dropped) = &self.expected_drop {
			assert!(
				dropped.load(Ordering::Relaxed),
				"the dialog dropped before wake"
			);
		}
		self.calls.fetch_add(1, Ordering::Relaxed);
	}
}

fn waiting_future(
	expected_drop: Option<Arc<AtomicBool>>,
) -> (GtkDialogFuture<Outcome, MockDialog>, Arc<ReentrantWake>) {
	let state = Arc::new(Mutex::new(FutureState {
		waker: None,
		data: None,
		dialog: None,
	}));
	let wake = Arc::new(ReentrantWake {
		state: Arc::downgrade(&state),
		expected_drop,
		calls: AtomicUsize::new(0),
	});
	let waker = Waker::from(Arc::clone(&wake));
	let mut future = GtkDialogFuture { state };
	assert_eq!(
		Pin::new(&mut future).poll(&mut Context::from_waker(&waker)),
		Poll::Pending
	);
	(future, wake)
}

#[test]
fn gtk_future_setup_error_completes_without_showing_or_connecting_a_dialog() {
	let (mut future, wake) = waiting_future(None);
	setup_dialog(&future.state, Err(Err(SetupRefused)), |_| {
		panic!("setup error must not install a native response handler");
	});

	assert_eq!(wake.calls.load(Ordering::Relaxed), 1);
	assert_eq!(
		Pin::new(&mut future).poll(&mut Context::from_waker(Waker::noop())),
		Poll::Ready(Err(SetupRefused))
	);
}

#[test]
fn gtk_future_response_completes_selection_or_cancellation_after_dialog_drop() {
	for (response_id, selection) in [
		(gtk_sys::GTK_RESPONSE_ACCEPT, Some(7)),
		(gtk_sys::GTK_RESPONSE_CANCEL, None),
	] {
		let events = Rc::new(RefCell::new(Vec::new()));
		let dropped = Arc::new(AtomicBool::new(false));
		let (mut future, wake) = waiting_future(Some(Arc::clone(&dropped)));
		let dialog = MockDialog {
			events: Rc::clone(&events),
			dropped,
			owner: thread::current().id(),
		};
		setup_dialog(&future.state, Ok(dialog), |ptr| {
			assert!(ptr.is_null(), "only the fake registrar sees this pointer");
			assert_eq!(events.borrow().as_slice(), ["show"]);
			events.borrow_mut().push("connect");
		});
		assert_eq!(wake.calls.load(Ordering::Relaxed), 0);

		handle_response(&future.state, response_id, |dialog, response| {
			assert_eq!(response, response_id);
			assert!(Rc::ptr_eq(&dialog.events, &events));
			events.borrow_mut().push("response");
			Ok(selection)
		});
		handle_response(&future.state, response_id, |_, _| {
			panic!("one dialog can complete only once");
		});

		assert_eq!(
			events.borrow().as_slice(),
			["show", "connect", "response", "drop"]
		);
		assert_eq!(wake.calls.load(Ordering::Relaxed), 1);
		assert_eq!(
			Pin::new(&mut future).poll(&mut Context::from_waker(Waker::noop())),
			Poll::Ready(Ok(selection))
		);
	}
}

#[test]
fn gtk_future_executor_drop_preserves_owner_thread_dialog() {
	let owner = thread::current().id();
	let events = Rc::new(RefCell::new(Vec::new()));
	let dropped = Arc::new(AtomicBool::new(false));
	let (future, wake) = waiting_future(Some(Arc::clone(&dropped)));
	let dialog = MockDialog {
		events: Rc::clone(&events),
		dropped: Arc::clone(&dropped),
		owner,
	};

	let mut response = None;
	setup_dialog(&future.state, Ok(dialog), |_| {
		let state = Arc::clone(&future.state);
		response = Some(move || {
			handle_response(&state, gtk_sys::GTK_RESPONSE_CANCEL, |_, id| {
				assert_eq!(id, gtk_sys::GTK_RESPONSE_CANCEL);
				assert_eq!(thread::current().id(), owner);
				Ok(None)
			});
			assert_eq!(state.lock().unwrap().data.as_ref(), Some(&Ok(None)));
		});
	});

	thread::spawn(move || {
		assert_ne!(thread::current().id(), owner);
		drop(future);
	})
	.join()
	.expect("executor drops only its pending future");
	assert!(!dropped.load(Ordering::Relaxed));
	assert_eq!(events.borrow().as_slice(), ["show"]);
	assert_eq!(wake.calls.load(Ordering::Relaxed), 0);

	response.expect("the GTK handler retains the pending state")();
	assert!(dropped.load(Ordering::Relaxed));
	assert_eq!(events.borrow().as_slice(), ["show", "drop"]);
	assert_eq!(wake.calls.load(Ordering::Relaxed), 1);
}

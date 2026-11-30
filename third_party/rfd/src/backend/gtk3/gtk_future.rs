use super::utils::GtkGlobalThread;

use std::pin::Pin;
use std::sync::{Arc, Mutex};

use std::task::{Context, Poll, Waker};

use super::AsGtkDialog;

struct FutureState<R, D> {
	waker: Option<Waker>,
	data: Option<R>,
	dialog: Option<D>,
}

// SAFETY: The GTK idle callback creates and shows the dialog, and the GTK
// response callback takes and drops it. The signal callback retains shared
// state while the dialog exists. The executor only accesses the result and
// waker under the mutex.
unsafe impl<R: Send, D> Send for FutureState<R, D> {}

pub(super) struct GtkDialogFuture<R, D> {
	state: Arc<Mutex<FutureState<R, D>>>,
}

impl<R: Send + 'static, D: AsGtkDialog + 'static> GtkDialogFuture<R, D> {
	pub fn new<B, F>(build: B, cb: F) -> Self
	where
		B: FnOnce() -> D + Send + 'static,
		F: Fn(&mut D, i32) -> R + Send + 'static,
	{
		Self::from_builder(move || Ok(build()), cb)
	}

	fn from_builder<B, F>(build: B, cb: F) -> Self
	where
		B: FnOnce() -> Result<D, R> + Send + 'static,
		F: Fn(&mut D, i32) -> R + Send + 'static,
	{
		let state = Arc::new(Mutex::new(FutureState {
			waker: None,
			data: None,
			dialog: None,
		}));
		let gtk_state = Arc::clone(&state);
		GtkGlobalThread::instance().run(move || {
			setup_dialog(&gtk_state, build(), |ptr| {
				let response_state = Arc::clone(&gtk_state);
				// SAFETY: The GTK thread owns the shown dialog. Its response
				// signal uses this pointer while the dialog remains in state.
				unsafe {
					connect_response(ptr, move |id| handle_response(&response_state, id, &cb));
				}
			});
		});

		Self { state }
	}
}

impl<R: Send + 'static, E: Send + 'static, D: AsGtkDialog + 'static>
	GtkDialogFuture<Result<R, E>, D>
{
	pub fn try_new<B, F>(build: B, cb: F) -> Self
	where
		B: FnOnce() -> Result<D, E> + Send + 'static,
		F: Fn(&mut D, i32) -> R + Send + 'static,
	{
		Self::from_builder(
			move || build().map_err(Err),
			move |dialog, response| Ok(cb(dialog, response)),
		)
	}
}

fn setup_dialog<R, D: AsGtkDialog>(
	state: &Mutex<FutureState<R, D>>,
	built: Result<D, R>,
	connect: impl FnOnce(*mut GtkDialog),
) {
	let dialog = match built {
		Ok(dialog) => dialog,
		Err(result) => {
			complete(state, result);
			return;
		}
	};
	// SAFETY: The caller is running on the GTK thread after construction.
	// Connect after showing to preserve the native setup order.
	unsafe { dialog.show() };
	let ptr = dialog.gtk_dialog_ptr();
	state.lock().unwrap().dialog = Some(dialog);
	connect(ptr);
}

fn handle_response<R, D>(
	state: &Mutex<FutureState<R, D>>,
	response: i32,
	cb: impl FnOnce(&mut D, i32) -> R,
) {
	let dialog = state.lock().unwrap().dialog.take();
	if let Some(mut dialog) = dialog {
		let result = cb(&mut dialog, response);
		drop(dialog);
		complete(state, result);
	}
}

fn complete<R, D>(state: &Mutex<FutureState<R, D>>, result: R) {
	let waker = {
		let mut state = state.lock().unwrap();
		state.data = Some(result);
		state.waker.take()
	};
	if let Some(waker) = waker {
		waker.wake();
	}
}

impl<R, D> std::future::Future for GtkDialogFuture<R, D> {
	type Output = R;

	fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
		let mut state = self.state.lock().unwrap();

		if state.data.is_some() {
			Poll::Ready(state.data.take().unwrap())
		} else {
			state.waker = Some(cx.waker().clone());
			Poll::Pending
		}
	}
}

use gobject_sys::GCallback;
use gtk_sys::{GtkDialog, GtkResponseType};
use std::ffi::c_void;
use std::os::raw::c_char;

unsafe fn connect_raw<F>(
	receiver: *mut gobject_sys::GObject,
	signal_name: *const c_char,
	trampoline: GCallback,
	closure: *mut F,
) {
	use std::mem;

	use glib_sys::gpointer;

	unsafe extern "C" fn destroy_closure<F>(ptr: *mut c_void, _: *mut gobject_sys::GClosure) {
		// destroy
		let _ = Box::<F>::from_raw(ptr as *mut _);
	}
	assert_eq!(mem::size_of::<*mut F>(), mem::size_of::<gpointer>());
	assert!(trampoline.is_some());
	let handle = gobject_sys::g_signal_connect_data(
		receiver,
		signal_name,
		trampoline,
		closure as *mut _,
		Some(destroy_closure::<F>),
		0,
	);
	assert!(handle > 0);
}

unsafe fn connect_response<F: Fn(GtkResponseType) + 'static>(dialog: *mut GtkDialog, f: F) {
	use std::mem::transmute;

	unsafe extern "C" fn response_trampoline<F: Fn(GtkResponseType) + 'static>(
		_this: *mut gtk_sys::GtkDialog,
		res: GtkResponseType,
		f: glib_sys::gpointer,
	) {
		let f: &F = &*(f as *const F);

		f(res);
	}
	let f: Box<F> = Box::new(f);
	connect_raw(
		dialog as *mut _,
		b"response\0".as_ptr() as *const _,
		Some(transmute::<_, unsafe extern "C" fn()>(
			response_trampoline::<F> as *const (),
		)),
		Box::into_raw(f),
	);
}

#[cfg(test)]
#[path = "../../../../verification/rfd/future.rs"]
mod tests;

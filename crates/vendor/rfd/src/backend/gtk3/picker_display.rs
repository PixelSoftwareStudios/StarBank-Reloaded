//! X11 chooser animation isolation without changing the application's GTK settings.
//!
//! GDK owns one additional display connection until process termination. The cached
//! outcome intentionally retains its object graph for that same lifetime: explicit
//! display close after a chooser currently fails the pinned GTK lifecycle probe.
//! Only the hidden parent is created and destroyed for each dialog.
//!
//! The GTK dispatcher must invoke this module on GTK's initialized thread. GLib
//! context ownership guards dispatch; it is not a GTK initialization-thread query.
//! The recorded owner prevents a later callback from initializing another cache.

use std::{
	cell::{Cell, RefCell},
	ffi::{c_char, CStr},
	ptr::{self, NonNull},
	sync::OnceLock,
	thread::{self, ThreadId},
};

use crate::{gtk_picker_error::GtkPickerErrorKind as Kind, GtkPickerError};

const ENABLE_ANIMATIONS: &CStr = c"gtk-enable-animations";
static OWNER: OnceLock<ThreadId> = OnceLock::new();
thread_local! {
	static DISPLAY: RefCell<Cache<Outcome>> = const { RefCell::new(Cache::Empty) };
}

enum Cache<T: 'static> {
	Empty,
	Initializing,
	Ready(&'static T),
}

enum Outcome {
	Ready(Context),
	Failed {
		error: GtkPickerError,
		_roots: Attempt,
	},
}

/// An independent, owner-thread GObject reference; never closes a GDK connection.
struct Object<T>(NonNull<T>);

impl<T> Object<T> {
	/// # Safety
	/// `pointer` must identify a live GObject-derived instance on its GTK owner thread.
	unsafe fn retain(pointer: NonNull<T>) -> Self {
		// SAFETY: The caller supplies a live GObject; this creates this wrapper's reference.
		unsafe { gobject_sys::g_object_ref(pointer.as_ptr().cast()) };
		Self(pointer)
	}

	fn pointer(&self) -> *mut T {
		self.0.as_ptr()
	}
}

impl<T> Drop for Object<T> {
	fn drop(&mut self) {
		// SAFETY: This non-Send wrapper owns a reference, released on its GTK owner thread.
		unsafe { gobject_sys::g_object_unref(self.pointer().cast()) };
	}
}

struct Original {
	display: Object<gdk_sys::GdkDisplay>,
	screen: Object<gdk_sys::GdkScreen>,
	settings: Object<gtk_sys::GtkSettings>,
	animations: bool,
}

impl Original {
	fn unchanged(&self) -> bool {
		// SAFETY: These retained objects are accessed exclusively on the checked GTK thread.
		unsafe {
			gdk_sys::gdk_display_get_default() == self.display.pointer()
				&& gdk_sys::gdk_display_is_closed(self.display.pointer()) == glib_sys::GFALSE
				&& gdk_sys::gdk_display_get_default_screen(self.display.pointer())
					== self.screen.pointer()
				&& gtk_sys::gtk_settings_get_default() == self.settings.pointer()
				&& animations(&self.settings) == self.animations
		}
	}
}

struct Attempt {
	original: Original,
	display: Option<Object<gdk_sys::GdkDisplay>>,
	screen: Option<Object<gdk_sys::GdkScreen>>,
	settings: Option<Object<gtk_sys::GtkSettings>>,
}

impl Attempt {
	fn initialize(&mut self) -> Result<(), GtkPickerError> {
		// SAFETY: The original display is retained and all setup runs on its GTK owner thread.
		let display = unsafe {
			let name = gdk_sys::gdk_display_get_name(self.original.display.pointer());
			NonNull::new(gdk_sys::gdk_display_open(name))
		}
		.ok_or(GtkPickerError::new(Kind::DisplayOpenFailed))?;
		// SAFETY: GDK returned a live, manager-owned display; retain our independent reference.
		self.display = Some(unsafe { Object::retain(display) });
		if display.as_ptr() == self.original.display.pointer() || !is_x11(display) {
			return Err(GtkPickerError::new(Kind::AliasedDisplay));
		}
		// SAFETY: The newly opened display remains strongly retained by this attempt.
		let screen =
			NonNull::new(unsafe { gdk_sys::gdk_display_get_default_screen(display.as_ptr()) })
				.ok_or(GtkPickerError::new(Kind::ScreenUnavailable))?;
		// SAFETY: GDK returned its live screen; retain our own reference.
		self.screen = Some(unsafe { Object::retain(screen) });
		if screen.as_ptr() == self.original.screen.pointer() {
			return Err(GtkPickerError::new(Kind::AliasedScreen));
		}
		// SAFETY: The screen is live and retained, and GTK is initialized on this thread.
		let settings =
			NonNull::new(unsafe { gtk_sys::gtk_settings_get_for_screen(screen.as_ptr()) })
				.ok_or(GtkPickerError::new(Kind::SettingsUnavailable))?;
		// SAFETY: GTK returned the screen's settings; retain our own reference.
		self.settings = Some(unsafe { Object::retain(settings) });
		if settings.as_ptr() == self.original.settings.pointer() {
			return Err(GtkPickerError::new(Kind::AliasedSettings));
		}
		if !self.original.unchanged() {
			return Err(GtkPickerError::new(Kind::DefaultDisplayChanged));
		}
		// SAFETY: Only this distinct settings object is changed. The property is gboolean;
		// C's promoted integer value and terminating property-name pointer match that ABI.
		unsafe {
			gobject_sys::g_object_set(
				settings.as_ptr().cast(),
				ENABLE_ANIMATIONS.as_ptr(),
				glib_sys::GFALSE,
				ptr::null::<c_char>(),
			);
		}
		if !self.original.unchanged() {
			return Err(GtkPickerError::new(Kind::DefaultDisplayChanged));
		}
		// SAFETY: This attempt retains these settings throughout the readback.
		if unsafe { read_animations(settings) } {
			return Err(GtkPickerError::new(Kind::AnimationIsolationFailed));
		}
		Ok(())
	}

	fn complete(mut self) -> Outcome {
		if let Err(error) = self.initialize() {
			return Outcome::Failed {
				error,
				_roots: self,
			};
		}
		match self {
			Self {
				original,
				display: Some(display),
				screen: Some(screen),
				settings: Some(settings),
			} => Outcome::Ready(Context {
				original,
				display,
				screen,
				settings,
				active: Cell::new(Use::Idle),
			}),
			incomplete => Outcome::Failed {
				error: GtkPickerError::new(Kind::DisplayUnavailable),
				_roots: incomplete,
			},
		}
	}
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Use {
	Idle,
	Active,
}

struct Context {
	original: Original,
	display: Object<gdk_sys::GdkDisplay>,
	screen: Object<gdk_sys::GdkScreen>,
	settings: Object<gtk_sys::GtkSettings>,
	active: Cell<Use>,
}

impl Context {
	fn validate(&self, original: &Original) -> Result<(), GtkPickerError> {
		if !original.unchanged()
			|| original.display.pointer() != self.original.display.pointer()
			|| original.screen.pointer() != self.original.screen.pointer()
			|| original.settings.pointer() != self.original.settings.pointer()
		{
			return Err(GtkPickerError::new(Kind::DefaultDisplayChanged));
		}
		// SAFETY: The cache retains the display, screen and settings for process lifetime.
		if unsafe { gdk_sys::gdk_display_is_closed(self.display.pointer()) } != glib_sys::GFALSE {
			return Err(GtkPickerError::new(Kind::DisplayUnavailable));
		}
		if animations(&self.settings) {
			return Err(GtkPickerError::new(Kind::AnimationIsolationFailed));
		}
		Ok(())
	}
}

struct Lease {
	context: &'static Context,
}

impl Drop for Lease {
	fn drop(&mut self) {
		self.context.active.set(Use::Idle);
	}
}

/// A hidden, unrealized GTK parent destroyed before releasing its picker lease.
///
/// This type is not Send or Sync. It must remain in GTK-owner-thread dialog state.
pub(super) struct PickerParent {
	window: NonNull<gtk_sys::GtkWidget>,
	_lease: Lease,
}

impl PickerParent {
	/// Returns no parent for non-X11 backends or an already animation-free default display.
	///
	/// # Errors
	/// Returns a typed failure when GTK ownership, cached setup or hidden-parent checks fail.
	pub(super) fn isolated_x11() -> Result<Option<Self>, GtkPickerError> {
		check_owner()?;
		check_cached_state()?;
		let Some(snapshot) = original()? else {
			return Ok(None);
		};
		let owner = OWNER.get_or_init(|| thread::current().id());
		if *owner != thread::current().id() {
			return Err(GtkPickerError::new(Kind::WrongThread));
		}
		let outcome = DISPLAY.with(|cache| {
			cached(cache, || {
				Attempt {
					original: snapshot,
					display: None,
					screen: None,
					settings: None,
				}
				.complete()
			})
		})?;
		let context = match outcome {
			Outcome::Ready(context) => context,
			Outcome::Failed { error, .. } => return Err(*error),
		};
		// Re-read the actual default after setup; it must still match the retained context.
		let Some(current) = original()? else {
			return Ok(None);
		};
		context.validate(&current)?;
		if context.active.replace(Use::Active) != Use::Idle {
			return Err(GtkPickerError::new(Kind::PickerBusy));
		}
		let lease = Lease { context };
		// SAFETY: GTK is initialized on the checked owner thread. GTK owns the initial
		// top-level reference; PickerParent additionally retains one for its own lifetime.
		let window = NonNull::new(unsafe { gtk_sys::gtk_window_new(gtk_sys::GTK_WINDOW_TOPLEVEL) })
			.ok_or(GtkPickerError::new(Kind::ProxyUnavailable))?;
		// SAFETY: GTK returned a live top-level widget; this is our independent reference.
		unsafe { gobject_sys::g_object_ref(window.as_ptr().cast()) };
		let parent = Self {
			window,
			_lease: lease,
		};
		// SAFETY: This is a GtkWindow created above; the retained isolated screen is live.
		unsafe { gtk_sys::gtk_window_set_screen(parent.as_window(), context.screen.pointer()) };
		// SAFETY: The unique parent reference keeps this GTK widget alive during validation.
		let valid = unsafe {
			gtk_sys::gtk_widget_get_visible(window.as_ptr()) == glib_sys::GFALSE
				&& gtk_sys::gtk_widget_get_realized(window.as_ptr()) == glib_sys::GFALSE
				&& gtk_sys::gtk_widget_get_display(window.as_ptr()) == context.display.pointer()
				&& gtk_sys::gtk_widget_get_screen(window.as_ptr()) == context.screen.pointer()
				&& gtk_sys::gtk_widget_get_settings(window.as_ptr()) == context.settings.pointer()
		};
		if !valid || !current.unchanged() {
			return Err(GtkPickerError::new(Kind::ProxyStateChanged));
		}
		Ok(Some(parent))
	}

	pub(super) fn as_window(&self) -> *mut gtk_sys::GtkWindow {
		self.window.as_ptr().cast()
	}
}

impl Drop for PickerParent {
	fn drop(&mut self) {
		// SAFETY: The non-Send parent is confined to its GTK owner thread. Destroy releases
		// GTK's top-level reference; unref releases ours before the lease becomes idle.
		unsafe {
			gtk_sys::gtk_widget_destroy(self.window.as_ptr());
			gobject_sys::g_object_unref(self.window.as_ptr().cast());
		}
	}
}

fn check_owner() -> Result<(), GtkPickerError> {
	// SAFETY: GLib's default context accessor and ownership query are thread-safe.
	let owns_context = unsafe {
		glib_sys::g_main_context_is_owner(glib_sys::g_main_context_default()) != glib_sys::GFALSE
	};
	if !owns_context
		|| OWNER
			.get()
			.is_some_and(|owner| *owner != thread::current().id())
	{
		return Err(GtkPickerError::new(Kind::WrongThread));
	}
	Ok(())
}

fn check_cached_state() -> Result<(), GtkPickerError> {
	DISPLAY.with(|cache| {
		let state = cache
			.try_borrow()
			.map_err(|_| GtkPickerError::new(Kind::ContextBusy))?;
		match &*state {
			Cache::Initializing => Err(GtkPickerError::new(Kind::ContextBusy)),
			Cache::Ready(outcome) => match *outcome {
				Outcome::Failed { error, .. } => Err(*error),
				Outcome::Ready(context) if context.active.get() == Use::Active => {
					Err(GtkPickerError::new(Kind::PickerBusy))
				}
				Outcome::Ready(_) => Ok(()),
			},
			Cache::Empty => Ok(()),
		}
	})
}

fn original() -> Result<Option<Original>, GtkPickerError> {
	// SAFETY: This function is called only after checking GTK context/thread ownership.
	unsafe {
		let display = NonNull::new(gdk_sys::gdk_display_get_default())
			.ok_or(GtkPickerError::new(Kind::GtkUnavailable))?;
		if gdk_sys::gdk_display_is_closed(display.as_ptr()) != glib_sys::GFALSE {
			return Err(GtkPickerError::new(Kind::GtkUnavailable));
		}
		if !is_x11(display) {
			return Ok(None);
		}
		let screen = NonNull::new(gdk_sys::gdk_display_get_default_screen(display.as_ptr()))
			.ok_or(GtkPickerError::new(Kind::ScreenUnavailable))?;
		let settings = NonNull::new(gtk_sys::gtk_settings_get_for_screen(screen.as_ptr()))
			.ok_or(GtkPickerError::new(Kind::SettingsUnavailable))?;
		let animations = read_animations(settings);
		if !animations {
			return Ok(None);
		}
		Ok(Some(Original {
			display: Object::retain(display),
			screen: Object::retain(screen),
			settings: Object::retain(settings),
			animations,
		}))
	}
}

fn cached<T: 'static>(
	cache: &RefCell<Cache<T>>,
	initialize: impl FnOnce() -> T,
) -> Result<&'static T, GtkPickerError> {
	{
		let mut state = cache
			.try_borrow_mut()
			.map_err(|_| GtkPickerError::new(Kind::ContextBusy))?;
		match &*state {
			Cache::Ready(outcome) => return Ok(*outcome),
			Cache::Initializing => return Err(GtkPickerError::new(Kind::ContextBusy)),
			Cache::Empty => *state = Cache::Initializing,
		}
	}
	// One allocation and one setup attempt for this owner. GDK connections and GTK's
	// associated caches are intentionally process-scoped; no per-dialog close is attempted.
	let outcome: &'static T = Box::leak(Box::new(initialize()));
	let mut state = cache
		.try_borrow_mut()
		.map_err(|_| GtkPickerError::new(Kind::ContextBusy))?;
	*state = Cache::Ready(outcome);
	Ok(outcome)
}

fn is_x11(display: NonNull<gdk_sys::GdkDisplay>) -> bool {
	// SAFETY: The supplied retained/manager-owned GDK display is a live GObject instance.
	unsafe {
		gobject_sys::g_type_check_instance_is_a(
			display.as_ptr().cast(),
			gdk_x11_sys::gdk_x11_display_get_type(),
		) != glib_sys::GFALSE
	}
}

fn animations(settings: &Object<gtk_sys::GtkSettings>) -> bool {
	// SAFETY: Object owns a reference to a live GtkSettings instance on the GTK owner thread.
	unsafe { read_animations(settings.0) }
}

/// # Safety
/// `settings` must identify a live GtkSettings instance on its GTK owner thread.
unsafe fn read_animations(settings: NonNull<gtk_sys::GtkSettings>) -> bool {
	let mut enabled = glib_sys::GFALSE;
	// SAFETY: The valid gboolean property writes exactly one gboolean; the final null
	// property name terminates GLib's variadic property list.
	unsafe {
		gobject_sys::g_object_get(
			settings.as_ptr().cast(),
			ENABLE_ANIMATIONS.as_ptr(),
			&mut enabled,
			ptr::null::<c_char>(),
		);
	}
	enabled != glib_sys::GFALSE
}

#[cfg(test)]
mod tests {
	use super::{cached, Cache, Kind};
	use crate::GtkPickerError;
	use std::cell::{Cell, RefCell};

	#[test]
	fn cached_failure_is_not_retried() {
		let cache = RefCell::new(Cache::Empty);
		let attempts = Cell::new(0);
		let first = cached(&cache, || {
			attempts.set(attempts.get() + 1);
			Err::<(), _>(GtkPickerError::new(Kind::DisplayOpenFailed))
		})
		.expect("empty cache admits its first initialization");
		let second = cached(&cache, || {
			attempts.set(attempts.get() + 1);
			Ok(())
		})
		.expect("cached result can be retrieved");
		assert!(
			std::ptr::eq(first, second),
			"cache must retain its first outcome"
		);
		assert_eq!(*second, Err(GtkPickerError::new(Kind::DisplayOpenFailed)));
		assert_eq!(
			attempts.get(),
			1,
			"failure must not open another connection"
		);
	}

	#[test]
	fn initialization_reentry_refuses_without_borrowing_panics() {
		let cache = RefCell::new(Cache::Empty);
		let nested_attempts = Cell::new(0);
		let result = cached(&cache, || {
			let nested = cached(&cache, || {
				nested_attempts.set(nested_attempts.get() + 1);
				0
			});
			assert_eq!(nested, Err(GtkPickerError::new(Kind::ContextBusy)));
			7
		})
		.expect("outer initialization may finish after refusing reentry");
		assert_eq!(*result, 7);
		assert_eq!(nested_attempts.get(), 0);
		assert_eq!(
			*cached(&cache, || 9).expect("finished cache is reusable"),
			7
		);
	}
}

//! One process-lifetime X11 screen with chooser-only animation settings.

use std::cell::{Cell, RefCell};

use gtk::{Settings, Window, WindowType, gdk, prelude::*};

use crate::{DialogError, widget_lifecycle::destroy_owned};

mod cache;
use cache::{Cache, get_or_initialize};

const X11_DISPLAY_TYPE: &str = "GdkX11Display";

thread_local! {
	static CONTEXT: RefCell<Cache<Outcome>> = const { RefCell::new(Cache::Cold) };
}

pub(crate) fn ensure_owner() -> Result<(), DialogError> {
	if gtk::is_initialized_main_thread() && gtk::glib::MainContext::default().is_owner() {
		Ok(())
	} else {
		Err(DialogError::WrongThread)
	}
}

struct Defaults {
	display: gdk::Display,
	screen: gdk::Screen,
	settings: Settings,
	animations: bool,
}

impl Defaults {
	fn capture() -> Result<Option<Self>, DialogError> {
		let display = gdk::Display::default().ok_or(DialogError::InitUnavailable)?;
		if display.is_closed() {
			return Err(DialogError::InitUnavailable);
		}
		if !is_x11(&display) {
			return Ok(None);
		}
		let screen = display.default_screen();
		let settings = Settings::for_screen(&screen).ok_or(DialogError::ContextUnavailable)?;
		let animations = settings.is_gtk_enable_animations();
		Ok(animations.then_some(Self {
			display,
			screen,
			settings,
			animations,
		}))
	}

	fn unchanged(&self) -> bool {
		gdk::Display::default().as_ref() == Some(&self.display)
			&& !self.display.is_closed()
			&& self.display.default_screen() == self.screen
			&& Settings::default().as_ref() == Some(&self.settings)
			&& self.settings.is_gtk_enable_animations() == self.animations
	}
}

struct Attempt {
	defaults: Defaults,
	display: Option<gdk::Display>,
	screen: Option<gdk::Screen>,
	settings: Option<Settings>,
}

impl Attempt {
	fn initialize(&mut self) -> Result<(), DialogError> {
		let display = gdk::Display::open(&self.defaults.display.name())
			.ok_or(DialogError::ContextUnavailable)?;
		self.display = Some(display.clone());
		if display == self.defaults.display || !is_x11(&display) {
			return Err(DialogError::ContextChanged);
		}
		let screen = display.default_screen();
		self.screen = Some(screen.clone());
		if screen == self.defaults.screen {
			return Err(DialogError::ContextChanged);
		}
		let settings = Settings::for_screen(&screen).ok_or(DialogError::ContextUnavailable)?;
		self.settings = Some(settings.clone());
		if settings == self.defaults.settings || !self.defaults.unchanged() {
			return Err(DialogError::ContextChanged);
		}
		settings.set_gtk_enable_animations(false);
		if settings.is_gtk_enable_animations() || !self.defaults.unchanged() {
			return Err(DialogError::ContextChanged);
		}
		Ok(())
	}

	fn complete(mut self) -> Outcome {
		if let Err(error) = self.initialize() {
			return Outcome::Failed {
				error,
				_attempt: self,
			};
		}
		match self {
			Self {
				defaults,
				display: Some(display),
				screen: Some(screen),
				settings: Some(settings),
			} => Outcome::Ready(Context {
				defaults,
				display,
				screen,
				settings,
				active: Cell::new(Use::Idle),
			}),
			incomplete => Outcome::Failed {
				error: DialogError::ContextUnavailable,
				_attempt: incomplete,
			},
		}
	}
}

enum Outcome {
	Ready(Context),
	Failed {
		error: DialogError,
		_attempt: Attempt,
	},
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
	Idle,
	Active,
}

struct Context {
	defaults: Defaults,
	display: gdk::Display,
	screen: gdk::Screen,
	settings: Settings,
	active: Cell<Use>,
}

impl Context {
	fn validate(&self) -> Result<(), DialogError> {
		if !self.defaults.unchanged()
			|| self.display.is_closed()
			|| self.settings.is_gtk_enable_animations()
		{
			return Err(DialogError::ContextChanged);
		}
		Ok(())
	}
}

struct Lease(&'static Context);

impl Drop for Lease {
	fn drop(&mut self) {
		self.0.active.set(Use::Idle);
	}
}

/// Owner-local proxy: destroyed before its context becomes available again.
pub(crate) struct PickerParent {
	window: Option<Window>,
	_lease: Lease,
}

impl PickerParent {
	pub(crate) fn acquire() -> Result<Option<Self>, DialogError> {
		ensure_owner()?;
		CONTEXT.with(|cache| {
			let slot = cache.try_borrow().map_err(|_| DialogError::Busy)?;
			match &*slot {
				Cache::Building => Err(DialogError::Busy),
				Cache::Ready(Outcome::Failed { error, .. }) => Err(*error),
				Cache::Ready(Outcome::Ready(context)) => {
					if context.active.get() == Use::Active {
						return Err(DialogError::Busy);
					}
					Ok(())
				}
				Cache::Cold => Ok(()),
			}
		})?;
		let Some(defaults) = Defaults::capture()? else {
			return Ok(None);
		};
		let outcome = CONTEXT.with(|cache| {
			get_or_initialize(cache, || {
				Attempt {
					defaults,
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
		context.validate()?;
		if context.active.replace(Use::Active) != Use::Idle {
			return Err(DialogError::Busy);
		}
		let parent = Self {
			window: Some(Window::new(WindowType::Toplevel)),
			_lease: Lease(context),
		};
		let window = parent.window();
		window.set_screen(&context.screen);
		if window.is_visible()
			|| window.is_realized()
			|| window.display() != context.display
			|| WidgetExt::screen(window).as_ref() != Some(&context.screen)
			|| window.settings().as_ref() != Some(&context.settings)
			|| !context.defaults.unchanged()
		{
			return Err(DialogError::ParentUnavailable);
		}
		Ok(Some(parent))
	}

	pub(crate) fn window(&self) -> &Window {
		// Only Drop removes the window, while holding exclusive access.
		self.window
			.as_ref()
			.expect("live picker parent owns its window")
	}
}

impl Drop for PickerParent {
	fn drop(&mut self) {
		if let Some(window) = self.window.take() {
			destroy_owned(window.upcast());
		}
	}
}

fn is_x11(display: &gdk::Display) -> bool {
	gtk::glib::Type::from_name(X11_DISPLAY_TYPE).is_some_and(|kind| display.type_().is_a(kind))
}

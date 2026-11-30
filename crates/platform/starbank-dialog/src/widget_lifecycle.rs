//! Consuming owner-thread destruction for GTK widgets with a top-level reference.
#![allow(
	unsafe_code,
	reason = "GTK3 widget destruction requires an audited unsafe call"
)]

use gtk::{Widget, prelude::WidgetExtManual as _};

/// Disposes an owned widget and immediately releases its wrapper reference.
///
/// Owner-thread cleanup first removes the widget from session state and performs
/// all observations. Signal callback references are used only to return afterward.
pub(crate) fn destroy_owned(widget: Widget) {
	// SAFETY: Callers own GTK-thread-local widgets, remove them from session state
	// before this call, and never query them afterward. Consuming the wrapper
	// prevents further access through it; only its reference is dropped below.
	unsafe { widget.destroy() };
	drop(widget);
}

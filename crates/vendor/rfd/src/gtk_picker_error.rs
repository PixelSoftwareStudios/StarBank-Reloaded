//! Errors from the opt-in GTK picker display setup.

use std::{error::Error, fmt};

/// Failure to prepare the opt-in GTK native picker.
///
/// Cancellation remains a successful result containing `None`. This error contains
/// only a setup stage, never a selected path or a display address.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GtkPickerError {
	kind: GtkPickerErrorKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GtkPickerErrorKind {
	InvalidTitle,
	GtkUnavailable,
	WrongThread,
	ContextBusy,
	DisplayOpenFailed,
	DisplayUnavailable,
	ScreenUnavailable,
	SettingsUnavailable,
	AliasedDisplay,
	AliasedScreen,
	AliasedSettings,
	DefaultDisplayChanged,
	AnimationIsolationFailed,
	ProxyUnavailable,
	ProxyStateChanged,
	PickerBusy,
}

impl GtkPickerError {
	pub(crate) const fn new(kind: GtkPickerErrorKind) -> Self {
		Self { kind }
	}

	pub(crate) const fn invalid_title() -> Self {
		Self::new(GtkPickerErrorKind::InvalidTitle)
	}
}

impl fmt::Display for GtkPickerError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		let message = match self.kind {
			GtkPickerErrorKind::InvalidTitle => "gtk picker title contains a nul byte",
			GtkPickerErrorKind::GtkUnavailable => "gtk picker has no initialized display",
			GtkPickerErrorKind::WrongThread => "gtk picker is not on its gtk owner thread",
			GtkPickerErrorKind::ContextBusy => "gtk picker display setup is already in progress",
			GtkPickerErrorKind::DisplayOpenFailed => {
				"gtk picker could not open its isolated display"
			}
			GtkPickerErrorKind::DisplayUnavailable => "gtk picker isolated display is unavailable",
			GtkPickerErrorKind::ScreenUnavailable => "gtk picker display has no screen",
			GtkPickerErrorKind::SettingsUnavailable => "gtk picker screen has no settings",
			GtkPickerErrorKind::AliasedDisplay => "gtk picker display is not isolated",
			GtkPickerErrorKind::AliasedScreen => "gtk picker screen is not isolated",
			GtkPickerErrorKind::AliasedSettings => "gtk picker settings are not isolated",
			GtkPickerErrorKind::DefaultDisplayChanged => {
				"gtk picker default display changed during setup"
			}
			GtkPickerErrorKind::AnimationIsolationFailed => {
				"gtk picker animation isolation is unavailable"
			}
			GtkPickerErrorKind::ProxyUnavailable => "gtk picker could not create its hidden parent",
			GtkPickerErrorKind::ProxyStateChanged => "gtk picker hidden parent is not isolated",
			GtkPickerErrorKind::PickerBusy => "another isolated gtk picker is already active",
		};
		formatter.write_str(message)
	}
}

impl Error for GtkPickerError {}

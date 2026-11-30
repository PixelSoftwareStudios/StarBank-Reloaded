//! Closed failures from native dialog setup and dispatch.

/// A dialog could not be safely prepared or completed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DialogError {
	/// GTK has not initialized the required default objects.
	InitUnavailable,
	/// The operation was requested outside the initialized GTK owner thread.
	WrongThread,
	/// The isolated picker context already has an active chooser.
	Busy,
	/// A request string contains an embedded NUL.
	InvalidRequest,
	/// A required native display, screen, or settings object could not be obtained.
	ContextUnavailable,
	/// An established native context no longer matches its recorded settings.
	ContextChanged,
	/// The invisible owner-side parent could not be safely prepared.
	ParentUnavailable,
	/// The application could not dispatch setup onto its native UI thread.
	DispatchUnavailable,
	/// The application response channel closed without a native result.
	ResponseUnavailable,
}

impl std::fmt::Display for DialogError {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let message = match self {
			Self::InitUnavailable => "GTK initialization is unavailable",
			Self::WrongThread => "native dialog requires the GTK owner thread",
			Self::Busy => "a native dialog is already active",
			Self::InvalidRequest => "native dialog options contain an invalid string",
			Self::ContextUnavailable => "native dialog context is unavailable",
			Self::ContextChanged => "native dialog context changed",
			Self::ParentUnavailable => "native dialog parent is unavailable",
			Self::DispatchUnavailable => "native dialog dispatch is unavailable",
			Self::ResponseUnavailable => "native dialog response is unavailable",
		};
		formatter.write_str(message)
	}
}

impl std::error::Error for DialogError {}

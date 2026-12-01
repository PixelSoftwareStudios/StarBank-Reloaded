//! Explicit admission state for metadata-only Windows default history observations.

use std::path::Path;

/// Host-resolved location admission; disabled and failed resolution are never absence.
#[derive(Clone, Copy, Debug)]
pub(crate) enum DefaultBackupStatus<'a> {
	Disabled,
	Unavailable,
	Resolved(&'a Path),
}

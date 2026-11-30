//! Platform-neutral requests and owned native-dialog results.

use std::path::PathBuf;

use crate::DialogError;

/// One of the three single-selection file chooser actions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileAction {
	/// Select an existing file.
	Open,
	/// Choose an output filename, retaining native overwrite confirmation.
	Save,
	/// Select one existing directory.
	Folder,
}

/// Shell glob patterns are explicit, so the caller owns extension policy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileFilter {
	/// Localized display name of the filter.
	pub name: String,
	/// Complete GTK shell globs, including any `*.` prefix.
	pub patterns: Vec<String>,
}

/// Owned chooser options; no GTK object or path authority crosses this model.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileRequest {
	/// Single-selection mode.
	pub action: FileAction,
	/// Literal window title, without markup or format expansion.
	pub title: String,
	/// File type filters in display order.
	pub filters: Vec<FileFilter>,
	/// Optional suggested filename.
	pub file_name: Option<String>,
	/// Optional initial folder; unavailable folders do not prevent opening.
	pub directory: Option<PathBuf>,
}

impl FileRequest {
	/// Reject embedded NUL before any GTK string conversion or constructor.
	pub fn validate(&self) -> Result<(), DialogError> {
		valid_string(&self.title)?;
		if let Some(name) = &self.file_name {
			valid_string(name)?;
		}
		for filter in &self.filters {
			valid_string(&filter.name)?;
			for pattern in &filter.patterns {
				valid_string(pattern)?;
			}
		}
		if self
			.directory
			.as_ref()
			.is_some_and(|path| path.as_os_str().as_encoded_bytes().contains(&0))
		{
			return Err(DialogError::InvalidRequest);
		}
		Ok(())
	}
}

/// Supported warning prompt layouts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PromptKind {
	/// Native localized OK/Cancel confirmation.
	ConfirmWarning,
	/// Unsaved changes, with Save/Discard/Cancel only when saving is available.
	Unsaved {
		/// Whether the caller can offer Save in this prompt.
		offer_save: bool,
	},
}

/// Closed semantic response; unknown native responses become Cancel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PromptChoice {
	/// The warning confirmation was accepted.
	Accept,
	/// Save was explicitly chosen from the three-button unsaved prompt.
	Save,
	/// Explicitly discard the pending unsaved changes.
	Discard,
	/// Cancel, close, or an unrecognized response.
	Cancel,
}

/// Literal-text warning prompt options.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PromptRequest {
	/// Literal window title, without markup or format expansion.
	pub title: String,
	/// Literal explanatory text; percent signs have no formatting meaning.
	pub description: String,
	/// Exact button layout and semantic response policy.
	pub kind: PromptKind,
}

impl PromptRequest {
	/// Reject embedded NUL before GTK string conversion.
	pub fn validate(&self) -> Result<(), DialogError> {
		valid_string(&self.title)?;
		valid_string(&self.description)
	}
}

fn valid_string(value: &str) -> Result<(), DialogError> {
	if value.contains('\0') {
		Err(DialogError::InvalidRequest)
	} else {
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn rejects_each_gtk_string_before_construction() {
		let request = FileRequest {
			action: FileAction::Save,
			title: "Save Bank As".into(),
			filters: vec![FileFilter {
				name: "Bank".into(),
				patterns: vec!["*.sc2bank".into()],
			}],
			file_name: Some("Bank.SC2Bank".into()),
			directory: Some(PathBuf::from("/synthetic")),
		};
		assert_eq!(request.validate(), Ok(()));
		for field in 0..5 {
			let mut invalid = request.clone();
			match field {
				0 => invalid.title.push('\0'),
				1 => invalid.file_name.as_mut().expect("name").push('\0'),
				2 => invalid.filters[0].name.push('\0'),
				3 => invalid.filters[0].patterns[0].push('\0'),
				_ => invalid.directory = Some(PathBuf::from("bad\0directory")),
			}
			assert_eq!(invalid.validate(), Err(DialogError::InvalidRequest));
		}
	}

	#[test]
	fn prompt_text_is_literal_and_nul_is_rejected() {
		let mut request = PromptRequest {
			title: "100% literal".into(),
			description: "%s is text".into(),
			kind: PromptKind::ConfirmWarning,
		};
		assert_eq!(request.validate(), Ok(()));
		request.description.push('\0');
		assert_eq!(request.validate(), Err(DialogError::InvalidRequest));
		request.description.clear();
		request.title.push('\0');
		assert_eq!(request.validate(), Err(DialogError::InvalidRequest));
	}
}

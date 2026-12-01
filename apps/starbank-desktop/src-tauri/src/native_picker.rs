//! Small platform adapter for the native dialogs used by the desktop app.

use std::path::{Path, PathBuf};

use starbank_dialog::{
	FileAction, FileFilter, FileRequest, PromptChoice, PromptKind, PromptRequest,
};
use tauri::WebviewWindow;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "macos", windows))]
mod registry;

pub(crate) type PickerError = starbank_dialog::DialogError;

/// The selected path is owned; no platform dialog handle leaves its owner thread.
pub(crate) struct FileHandle(PathBuf);

impl FileHandle {
	pub(crate) fn path(&self) -> &Path {
		&self.0
	}
}

/// Only the options actually used by this application cross the platform boundary.
pub(crate) struct FileDialog {
	window: Option<WebviewWindow>,
	title: Option<String>,
	filters: Vec<FileFilter>,
	file_name: Option<String>,
	directory: Option<PathBuf>,
}

impl FileDialog {
	pub(crate) fn new() -> Self {
		Self {
			window: None,
			title: None,
			filters: Vec::new(),
			file_name: None,
			directory: None,
		}
	}

	pub(crate) fn set_parent(mut self, window: &WebviewWindow) -> Self {
		self.window = Some(window.clone());
		self
	}

	pub(crate) fn set_title(mut self, title: impl Into<String>) -> Self {
		self.title = Some(title.into());
		self
	}

	pub(crate) fn set_file_name(mut self, name: impl Into<String>) -> Self {
		self.file_name = Some(name.into());
		self
	}

	pub(crate) fn set_directory(mut self, directory: impl AsRef<Path>) -> Self {
		let directory = directory.as_ref();
		self.directory = (!directory.as_os_str().is_empty()).then(|| directory.to_owned());
		self
	}

	pub(crate) fn add_filter(mut self, name: impl Into<String>, extensions: &[&str]) -> Self {
		self.filters.push(FileFilter {
			name: name.into(),
			patterns: extensions
				.iter()
				.map(|extension| format!("*.{extension}"))
				.collect(),
		});
		self
	}

	fn request(self, action: FileAction) -> Result<(WebviewWindow, FileRequest), PickerError> {
		let window = self.window.ok_or(PickerError::ParentUnavailable)?;
		let title = self.title.unwrap_or_else(|| match action {
			FileAction::Open => "Open File".into(),
			FileAction::Save => "Save File".into(),
			FileAction::Folder => "Select Folder".into(),
		});
		let request = FileRequest {
			action,
			title,
			filters: self.filters,
			file_name: self.file_name,
			directory: self.directory,
		};
		request.validate()?;
		Ok((window, request))
	}
}

pub(crate) async fn pick_file(dialog: FileDialog) -> Result<Option<FileHandle>, PickerError> {
	file(dialog, FileAction::Open).await
}

pub(crate) async fn pick_folder(dialog: FileDialog) -> Result<Option<FileHandle>, PickerError> {
	file(dialog, FileAction::Folder).await
}

pub(crate) async fn save_file(dialog: FileDialog) -> Result<Option<FileHandle>, PickerError> {
	file(dialog, FileAction::Save).await
}

async fn file(dialog: FileDialog, action: FileAction) -> Result<Option<FileHandle>, PickerError> {
	let (window, request) = dialog.request(action)?;
	#[cfg(target_os = "linux")]
	let result = linux::file(&window, request).await;
	#[cfg(any(target_os = "macos", windows))]
	let result = registry::file(&window, request).await;
	result.map(|path| path.map(FileHandle))
}

pub(crate) async fn confirm_warning(
	window: &WebviewWindow,
	title: &str,
	description: &str,
) -> bool {
	prompt(window, title, description, PromptKind::ConfirmWarning).await == PromptChoice::Accept
}

pub(crate) async fn ask_unsaved(
	window: &WebviewWindow,
	title: &str,
	description: &str,
	offer_save: bool,
) -> PromptChoice {
	prompt(
		window,
		title,
		description,
		PromptKind::Unsaved { offer_save },
	)
	.await
}

async fn prompt(
	window: &WebviewWindow,
	title: &str,
	description: &str,
	kind: PromptKind,
) -> PromptChoice {
	let request = PromptRequest {
		title: title.into(),
		description: description.into(),
		kind,
	};
	if request.validate().is_err() {
		return PromptChoice::Cancel;
	}
	#[cfg(target_os = "linux")]
	let result = linux::prompt(window, request).await;
	#[cfg(any(target_os = "macos", windows))]
	let result = registry::prompt(window, request).await;
	result.unwrap_or(PromptChoice::Cancel)
}

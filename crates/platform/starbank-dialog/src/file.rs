//! Owner-thread construction of the three supported native file chooser actions.

use std::path::PathBuf;

use gtk::prelude::*;

use crate::{DialogError, FileAction, FileRequest, isolation::PickerParent, session};

/// Start a native chooser on the initialized GTK owner thread.
///
/// Setup failures are returned synchronously. A successfully shown chooser
/// completes once, after its owned GTK objects have been disposed.
pub fn show_file(
	request: FileRequest,
	completion: impl FnOnce(Result<Option<PathBuf>, DialogError>) + 'static,
) -> Result<(), DialogError> {
	request.validate()?;
	let parent = PickerParent::acquire()?;
	let action = match request.action {
		FileAction::Open => gtk::FileChooserAction::Open,
		FileAction::Save => gtk::FileChooserAction::Save,
		FileAction::Folder => gtk::FileChooserAction::SelectFolder,
	};
	// Default button labels preserve GTK localization and its native/portal policy.
	let dialog = gtk::FileChooserNative::new(
		Some(&request.title),
		parent.as_ref().map(PickerParent::window),
		action,
		None,
		None,
	);
	if request.action == FileAction::Save {
		dialog.set_do_overwrite_confirmation(true);
	}
	for filter in &request.filters {
		let native = gtk::FileFilter::new();
		native.set_name(Some(&filter.name));
		for pattern in &filter.patterns {
			native.add_pattern(pattern);
		}
		dialog.add_filter(&native);
	}
	// Invalid/unrepresentable start folders were historically ignored. A supplied
	// NUL was already rejected above; do not broaden supported filename encoding.
	if let Some(directory) = request
		.directory
		.as_ref()
		.filter(|path| path.to_str().is_some())
	{
		let _ = dialog.set_current_folder(directory);
	}
	if let Some(name) = &request.file_name {
		let candidate = request
			.directory
			.as_ref()
			.map(|directory| directory.join(name));
		if request.action == FileAction::Save
			&& !candidate.as_ref().is_some_and(|path| path.exists())
		{
			dialog.set_current_name(name);
		} else if let Some(path) = candidate.as_deref().filter(|path| path.to_str().is_some()) {
			let _ = dialog.set_filename(path);
		} else if candidate.is_none() {
			let _ = dialog.set_filename(name);
		}
	}
	session::show_file(dialog, parent, Box::new(completion));
	Ok(())
}

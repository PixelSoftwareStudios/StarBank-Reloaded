//! RFD remains the native implementation on macOS and Windows.

use std::path::PathBuf;

use rfd::{AsyncFileDialog, AsyncMessageDialog, MessageButtons, MessageDialogResult, MessageLevel};
use starbank_dialog::{FileAction, FileRequest, PromptChoice, PromptKind, PromptRequest};
use tauri::WebviewWindow;

use super::PickerError;

const SAVE_LABEL: &str = "Save";
const DISCARD_LABEL: &str = "Discard";
const CANCEL_LABEL: &str = "Cancel";

pub(super) async fn file(
	window: &WebviewWindow,
	request: FileRequest,
) -> Result<Option<PathBuf>, PickerError> {
	let mut dialog = AsyncFileDialog::new()
		.set_parent(window)
		.set_title(request.title);
	for filter in request.filters {
		let extensions: Vec<_> = filter
			.patterns
			.iter()
			.map(|pattern| pattern.strip_prefix("*.").unwrap_or(pattern))
			.collect();
		dialog = dialog.add_filter(filter.name, &extensions);
	}
	if let Some(name) = request.file_name {
		dialog = dialog.set_file_name(name);
	}
	if let Some(directory) = request.directory {
		dialog = dialog.set_directory(directory);
	}
	let selected = match request.action {
		FileAction::Open => dialog.pick_file().await,
		FileAction::Save => dialog.save_file().await,
		FileAction::Folder => dialog.pick_folder().await,
	};
	Ok(selected.map(|file| file.path().to_owned()))
}

pub(super) async fn prompt(
	window: &WebviewWindow,
	request: PromptRequest,
) -> Result<PromptChoice, PickerError> {
	let buttons = match request.kind {
		PromptKind::Unsaved { offer_save: true } => MessageButtons::YesNoCancelCustom(
			SAVE_LABEL.into(),
			DISCARD_LABEL.into(),
			CANCEL_LABEL.into(),
		),
		_ => MessageButtons::OkCancel,
	};
	let result = AsyncMessageDialog::new()
		.set_parent(window)
		.set_title(request.title)
		.set_description(request.description)
		.set_level(MessageLevel::Warning)
		.set_buttons(buttons)
		.show()
		.await;
	Ok(choice(&result, request.kind))
}

fn choice(result: &MessageDialogResult, kind: PromptKind) -> PromptChoice {
	match (kind, result) {
		(PromptKind::ConfirmWarning, MessageDialogResult::Ok) => PromptChoice::Accept,
		(PromptKind::Unsaved { offer_save: false }, MessageDialogResult::Ok) => {
			PromptChoice::Discard
		}
		(PromptKind::Unsaved { offer_save: true }, MessageDialogResult::Custom(label))
			if label == SAVE_LABEL =>
		{
			PromptChoice::Save
		}
		(PromptKind::Unsaved { offer_save: true }, MessageDialogResult::Custom(label))
			if label == DISCARD_LABEL =>
		{
			PromptChoice::Discard
		}
		_ => PromptChoice::Cancel,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn custom_choices_require_the_three_button_prompt() {
		for (label, expected) in [
			(SAVE_LABEL, PromptChoice::Save),
			(DISCARD_LABEL, PromptChoice::Discard),
			(CANCEL_LABEL, PromptChoice::Cancel),
			("Unexpected", PromptChoice::Cancel),
		] {
			let result = MessageDialogResult::Custom(label.into());
			assert_eq!(
				choice(&result, PromptKind::Unsaved { offer_save: true }),
				expected
			);
			assert_eq!(
				choice(&result, PromptKind::Unsaved { offer_save: false }),
				PromptChoice::Cancel
			);
			assert_eq!(
				choice(&result, PromptKind::ConfirmWarning),
				PromptChoice::Cancel
			);
		}
	}

	#[test]
	fn ok_and_other_response_domains_fail_closed() {
		assert_eq!(
			choice(&MessageDialogResult::Ok, PromptKind::ConfirmWarning),
			PromptChoice::Accept
		);
		assert_eq!(
			choice(
				&MessageDialogResult::Ok,
				PromptKind::Unsaved { offer_save: false }
			),
			PromptChoice::Discard
		);
		assert_eq!(
			choice(
				&MessageDialogResult::Ok,
				PromptKind::Unsaved { offer_save: true }
			),
			PromptChoice::Cancel
		);
		for result in [
			MessageDialogResult::Yes,
			MessageDialogResult::No,
			MessageDialogResult::Cancel,
		] {
			assert_eq!(
				choice(&result, PromptKind::Unsaved { offer_save: true }),
				PromptChoice::Cancel
			);
		}
	}
}

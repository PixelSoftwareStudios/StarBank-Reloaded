//! Literal-text warning and unsaved-change native prompts.

use gtk::prelude::*;

use crate::{DialogError, PromptChoice, PromptKind, PromptRequest, isolation, session};

/// Show an owner-thread warning prompt without changing its historical parent.
pub fn show_prompt(
	request: PromptRequest,
	completion: impl FnOnce(Result<PromptChoice, DialogError>) + 'static,
) -> Result<(), DialogError> {
	request.validate()?;
	isolation::ensure_owner()?;
	let buttons = match request.kind {
		PromptKind::Unsaved { offer_save: true } => gtk::ButtonsType::None,
		_ => gtk::ButtonsType::OkCancel,
	};
	// Builder properties pass literal strings, not printf format strings.
	let dialog = gtk::MessageDialog::builder()
		.title(request.title.as_str())
		.text(request.title.as_str())
		.secondary_text(request.description.as_str())
		.modal(true)
		.message_type(gtk::MessageType::Warning)
		.buttons(buttons)
		.build();
	if request.kind == (PromptKind::Unsaved { offer_save: true }) {
		dialog.add_button("Save", gtk::ResponseType::Yes);
		dialog.add_button("Discard", gtk::ResponseType::No);
		dialog.add_button("Cancel", gtk::ResponseType::Cancel);
	}
	make_labels_selectable(&dialog);
	session::show_prompt(dialog, request.kind, Box::new(completion));
	Ok(())
}

fn make_labels_selectable(dialog: &gtk::MessageDialog) {
	if let Some(area) = dialog.message_area().downcast_ref::<gtk::Container>() {
		for child in area.children() {
			if let Some(label) = child.downcast_ref::<gtk::Label>() {
				label.set_selectable(true);
			}
		}
	}
}

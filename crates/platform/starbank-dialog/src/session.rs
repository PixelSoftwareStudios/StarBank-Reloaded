//! GTK-owner-local response state; only completed Rust values leave this boundary.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use gtk::{FileChooserNative, MessageDialog, ResponseType, prelude::*};

use crate::{
	DialogError, PromptChoice, PromptKind, isolation::PickerParent, widget_lifecycle::destroy_owned,
};

type Completion<R> = Box<dyn FnOnce(R)>;

trait OwnedDialog {
	fn dispose(self);
}

impl OwnedDialog for FileChooserNative {
	fn dispose(self) {
		self.destroy();
	}
}

impl OwnedDialog for MessageDialog {
	fn dispose(self) {
		destroy_owned(self.upcast());
	}
}

struct Session<D: OwnedDialog, R> {
	dialog: Option<D>,
	parent: Option<PickerParent>,
	completion: Option<Completion<R>>,
}

impl<D: OwnedDialog, R> Session<D, R> {
	fn pending(
		dialog: D,
		parent: Option<PickerParent>,
		completion: Completion<R>,
	) -> Rc<RefCell<Option<Self>>> {
		Rc::new(RefCell::new(Some(Self {
			dialog: Some(dialog),
			parent,
			completion: Some(completion),
		})))
	}

	fn dispose(&mut self) {
		if let Some(dialog) = self.dialog.take() {
			dialog.dispose();
		}
		// Native disposal precedes proxy destruction, which precedes lease release.
		drop(self.parent.take());
	}

	fn finish(mut self, result: R) {
		let completion = self.completion.take();
		self.dispose();
		if let Some(completion) = completion {
			completion(result);
		}
	}
}

impl<D: OwnedDialog, R> Drop for Session<D, R> {
	fn drop(&mut self) {
		self.dispose();
	}
}

pub(crate) fn show_file(
	dialog: FileChooserNative,
	parent: Option<PickerParent>,
	completion: Completion<Result<Option<PathBuf>, DialogError>>,
) {
	let pending = Session::pending(dialog.clone(), parent, completion);
	dialog.connect_response(move |dialog, response| {
		// The signal retains owner-side state even if the async receiver disappears.
		// Remove it before any GTK call that could emit a nested response.
		let session = pending.borrow_mut().take();
		if let Some(session) = session {
			let path = if response == ResponseType::Accept {
				// Preserve the existing Linux adapter's UTF-8 selection policy.
				dialog.filename().filter(|path| path.to_str().is_some())
			} else {
				None
			};
			// Run after show()/signal emission releases temporary GTK references.
			gtk::glib::idle_add_local_once(move || session.finish(Ok(path)));
		}
	});
	dialog.show();
}

pub(crate) fn show_prompt(
	dialog: MessageDialog,
	kind: PromptKind,
	completion: Completion<Result<PromptChoice, DialogError>>,
) {
	let pending = Session::pending(dialog.clone(), None, completion);
	dialog.connect_response(move |_, response| {
		let session = pending.borrow_mut().take();
		if let Some(session) = session {
			gtk::glib::idle_add_local_once(move || {
				session.finish(Ok(prompt_choice(kind, response)))
			});
		}
	});
	dialog.show_all();
}

fn prompt_choice(kind: PromptKind, response: ResponseType) -> PromptChoice {
	match (kind, response) {
		(PromptKind::ConfirmWarning, ResponseType::Ok) => PromptChoice::Accept,
		(PromptKind::Unsaved { offer_save: true }, ResponseType::Yes) => PromptChoice::Save,
		(PromptKind::Unsaved { offer_save: true }, ResponseType::No)
		| (PromptKind::Unsaved { offer_save: false }, ResponseType::Ok) => PromptChoice::Discard,
		_ => PromptChoice::Cancel,
	}
}

#[cfg(test)]
mod tests;

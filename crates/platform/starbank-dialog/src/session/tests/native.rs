//! CI-only X11 lifecycle checks on actual GTK objects, not a namespace or portal proof.

use std::{
	cell::Cell,
	rc::Rc,
	thread,
	time::{Duration, Instant},
};

use gtk::glib::translate::IntoGlib as _;
use gtk::{FileChooserAction, FileChooserNative, MessageDialog, ResponseType, glib, prelude::*};

use crate::{
	DialogError, PromptChoice, PromptKind,
	isolation::{PickerParent, ensure_owner},
	session,
};

const RESPONSE_TIMEOUT: Duration = Duration::from_secs(3);
const TITLE: &str = "Starbank dialog lifecycle fixture";
const BANK_BYTES: &[u8] = b"<Bank version='1'/>";

#[test]
#[ignore = "requires CI Xvfb with native-gtk, X11, GTK animations enabled and GTK_USE_PORTAL=0"]
fn native_dialog_owner_cleanup_precedes_completion_and_releases_picker_lease() {
	gtk::init().expect("CI GTK display");
	let context = glib::MainContext::default();
	let _owner = context
		.acquire()
		.expect("retain actual default-context ownership");
	let display = gtk::gdk::Display::default().expect("default display");
	assert_eq!(display.type_().name(), "GdkX11Display");
	let settings = gtk::Settings::default().expect("default settings");
	assert!(
		settings.is_gtk_enable_animations(),
		"fixture needs unchanged animation-enabled default"
	);
	assert_eq!(
		thread::spawn(ensure_owner)
			.join()
			.expect("wrong-thread probe"),
		Err(DialogError::WrongThread)
	);
	let temp = tempfile::tempdir().expect("owned fixture directory");
	let path = temp.path().join("Fixture.SC2Bank");
	std::fs::write(&path, BANK_BYTES).expect("owned bank fixture");
	let initial_parent = PickerParent::acquire()
		.expect("initial context")
		.expect("X11 proxy");
	let isolated_display = initial_parent.window().display();
	assert_ne!(isolated_display, display);
	drop(initial_parent);

	for response in [
		ResponseType::Accept,
		ResponseType::Cancel,
		ResponseType::DeleteEvent,
	] {
		let parent = PickerParent::acquire()
			.expect("isolated context")
			.expect("X11 proxy");
		assert_eq!(parent.window().display(), isolated_display);
		assert!(matches!(PickerParent::acquire(), Err(DialogError::Busy)));
		let proxy = parent.window().downgrade();
		let dialog = FileChooserNative::new(
			Some(TITLE),
			Some(parent.window()),
			FileChooserAction::Open,
			None,
			None,
		);
		assert!(dialog.set_filename(&path));
		let native = dialog.downgrade();
		let completed = Rc::new(Cell::new(false));
		let observed = Rc::clone(&completed);
		let expected = (response == ResponseType::Accept).then(|| path.clone());
		session::show_file(
			dialog.clone(),
			Some(parent),
			Box::new(move |result| {
				assert_eq!(result, Ok(expected));
				assert!(
					native.upgrade().is_none(),
					"native object finalized before completion"
				);
				assert!(
					proxy.upgrade().is_none(),
					"proxy finalized before completion"
				);
				let next = PickerParent::acquire().expect("lease released before completion");
				drop(next);
				assert!(!observed.replace(true), "completion exactly once");
			}),
		);
		pump_until(|| dialog.filename().as_ref() == Some(&path));
		dialog.emit_by_name::<()>("response", &[&response.into_glib()]);
		dialog.emit_by_name::<()>("response", &[&ResponseType::Cancel.into_glib()]);
		assert!(!completed.get(), "cleanup waits until the signal returns");
		drop(dialog);
		pump_until(|| completed.get());
	}

	// This test owns its GTK process. Simulate an external setting toggle;
	// the library must leave it untouched and retain the prior ready context.
	settings.set_gtk_enable_animations(false);
	assert!(
		PickerParent::acquire()
			.expect("disabled-animation fallback")
			.is_none()
	);
	assert!(!settings.is_gtk_enable_animations());
	settings.set_gtk_enable_animations(true);
	let reused = PickerParent::acquire()
		.expect("retained context after toggle")
		.expect("proxy");
	assert_eq!(reused.window().display(), isolated_display);
	drop(reused);
	for (kind, response, expected) in [
		(
			PromptKind::ConfirmWarning,
			ResponseType::Ok,
			PromptChoice::Accept,
		),
		(
			PromptKind::ConfirmWarning,
			ResponseType::DeleteEvent,
			PromptChoice::Cancel,
		),
		(
			PromptKind::Unsaved { offer_save: true },
			ResponseType::Yes,
			PromptChoice::Save,
		),
		(
			PromptKind::Unsaved { offer_save: true },
			ResponseType::No,
			PromptChoice::Discard,
		),
		(
			PromptKind::Unsaved { offer_save: true },
			ResponseType::Cancel,
			PromptChoice::Cancel,
		),
		(
			PromptKind::Unsaved { offer_save: false },
			ResponseType::Ok,
			PromptChoice::Discard,
		),
	] {
		let dialog = MessageDialog::builder().title(TITLE).build();
		let weak = dialog.downgrade();
		let completed = Rc::new(Cell::new(false));
		let observed = Rc::clone(&completed);
		session::show_prompt(
			dialog.clone(),
			kind,
			Box::new(move |result| {
				assert_eq!(result, Ok(expected));
				assert!(
					weak.upgrade().is_none(),
					"prompt finalized before completion"
				);
				assert!(!observed.replace(true));
			}),
		);
		dialog.response(response);
		dialog.response(ResponseType::Cancel);
		drop(dialog);
		pump_until(|| completed.get());
	}
	// An abandoned Rust receiver cannot own or dispose GTK objects.
	let parent = PickerParent::acquire().expect("context").expect("proxy");
	let proxy = parent.window().downgrade();
	let dialog = FileChooserNative::new(
		Some(TITLE),
		Some(parent.window()),
		FileChooserAction::Open,
		None,
		None,
	);
	let native = dialog.downgrade();
	let (sender, receiver) = std::sync::mpsc::sync_channel(1);
	let completed = Rc::new(Cell::new(false));
	let observed = Rc::clone(&completed);
	session::show_file(
		dialog.clone(),
		Some(parent),
		Box::new(move |result| {
			assert_eq!(result, Ok(None));
			assert!(native.upgrade().is_none());
			assert!(proxy.upgrade().is_none());
			assert!(sender.try_send(result).is_err());
			observed.set(true);
		}),
	);
	thread::spawn(move || drop(receiver))
		.join()
		.expect("abandoned receiver");
	assert!(!completed.get());
	assert!(matches!(PickerParent::acquire(), Err(DialogError::Busy)));
	dialog.emit_by_name::<()>("response", &[&ResponseType::Cancel.into_glib()]);
	drop(dialog);
	pump_until(|| completed.get());
	assert_eq!(gtk::gdk::Display::default().as_ref(), Some(&display));
	assert_eq!(gtk::Settings::default().as_ref(), Some(&settings));
	assert!(settings.is_gtk_enable_animations());
	assert_eq!(
		std::fs::read(path).expect("unchanged synthetic bank"),
		BANK_BYTES
	);
}

fn pump_until(mut ready: impl FnMut() -> bool) {
	let deadline = Instant::now() + RESPONSE_TIMEOUT;
	let context = glib::MainContext::default();
	while !ready() {
		assert!(
			Instant::now() < deadline,
			"bounded GTK lifecycle observation timed out"
		);
		context.iteration(false);
		thread::yield_now();
	}
}

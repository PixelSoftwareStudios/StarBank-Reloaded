//! GTK stays on Tauri's owner thread; only owned Rust results cross the channel.

use std::path::PathBuf;

use starbank_dialog::{FileRequest, PromptChoice, PromptRequest};
use tauri::WebviewWindow;

use super::PickerError;

type Completion<T> = Box<dyn FnOnce(Result<T, PickerError>)>;

pub(super) async fn file(
	window: &WebviewWindow,
	request: FileRequest,
) -> Result<Option<PathBuf>, PickerError> {
	dispatch(window, move |completion| {
		starbank_dialog::show_file(request, completion)
	})
	.await
}

pub(super) async fn prompt(
	window: &WebviewWindow,
	request: PromptRequest,
) -> Result<PromptChoice, PickerError> {
	dispatch(window, move |completion| {
		starbank_dialog::show_prompt(request, completion)
	})
	.await
}

async fn dispatch<T, F>(window: &WebviewWindow, start: F) -> Result<T, PickerError>
where
	T: Send + 'static,
	F: FnOnce(Completion<T>) -> Result<(), PickerError> + Send + 'static,
{
	let (sender, mut receiver) = tauri::async_runtime::channel(1);
	window
		.run_on_main_thread(move || {
			if sender.is_closed() {
				return;
			}
			let completed = sender.clone();
			let completion = Box::new(move |result| {
				let _ = completed.try_send(result);
			});
			if let Err(error) = start(completion) {
				let _ = sender.try_send(Err(error));
			}
		})
		.map_err(|_| PickerError::DispatchUnavailable)?;
	receiver
		.recv()
		.await
		.ok_or(PickerError::ResponseUnavailable)?
}

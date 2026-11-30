use starbank_dialog::PromptChoice;
use tauri::WebviewWindow;

use super::CloseChoice;

pub(crate) async fn ask_unsaved(
	window: &WebviewWindow,
	title: &str,
	description: &str,
	offer_save: bool,
) -> CloseChoice {
	let result = crate::native_picker::ask_unsaved(window, title, description, offer_save).await;
	choice_from_response(result, offer_save)
}

fn choice_from_response(result: PromptChoice, offer_save: bool) -> CloseChoice {
	match result {
		PromptChoice::Save if offer_save => CloseChoice::Save,
		PromptChoice::Discard => CloseChoice::Discard,
		_ => CloseChoice::Cancel,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn save_requires_a_prompt_that_offered_it() {
		assert!(choice_from_response(PromptChoice::Save, true) == CloseChoice::Save);
		assert!(choice_from_response(PromptChoice::Save, false) == CloseChoice::Cancel);
	}

	#[test]
	fn discard_and_cancel_remain_explicit() {
		for offer_save in [true, false] {
			assert!(
				choice_from_response(PromptChoice::Discard, offer_save) == CloseChoice::Discard
			);
			assert!(choice_from_response(PromptChoice::Cancel, offer_save) == CloseChoice::Cancel);
			assert!(choice_from_response(PromptChoice::Accept, offer_save) == CloseChoice::Cancel);
		}
	}
}

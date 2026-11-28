//! File picker dispatch with explicit setup failure and normal cancellation.

use rfd::{AsyncFileDialog, FileHandle};

#[cfg(target_os = "linux")]
pub(crate) type PickerError = rfd::GtkPickerError;
#[cfg(not(target_os = "linux"))]
pub(crate) type PickerError = std::convert::Infallible;

pub(crate) async fn pick_file(dialog: AsyncFileDialog) -> Result<Option<FileHandle>, PickerError> {
	#[cfg(target_os = "linux")]
	{
		dialog.pick_file_with_gtk_isolation().await
	}
	#[cfg(not(target_os = "linux"))]
	{
		Ok(dialog.pick_file().await)
	}
}

pub(crate) async fn pick_folder(
	dialog: AsyncFileDialog,
) -> Result<Option<FileHandle>, PickerError> {
	#[cfg(target_os = "linux")]
	{
		dialog.pick_folder_with_gtk_isolation().await
	}
	#[cfg(not(target_os = "linux"))]
	{
		Ok(dialog.pick_folder().await)
	}
}

pub(crate) async fn save_file(dialog: AsyncFileDialog) -> Result<Option<FileHandle>, PickerError> {
	#[cfg(target_os = "linux")]
	{
		dialog.save_file_with_gtk_isolation().await
	}
	#[cfg(not(target_os = "linux"))]
	{
		Ok(dialog.save_file().await)
	}
}

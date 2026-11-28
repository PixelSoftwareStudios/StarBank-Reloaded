mod file_dialog;
mod message_dialog;

mod gtk_future;

#[cfg(target_os = "linux")]
mod picker_display;

mod utils;

pub(self) trait AsGtkDialog {
    fn gtk_dialog_ptr(&self) -> *mut gtk_sys::GtkDialog;
    unsafe fn show(&self);
}

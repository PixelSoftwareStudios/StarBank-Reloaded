//! Owner-thread Linux native dialogs with explicit completion and cleanup.
#![deny(unsafe_code)]

mod error;
mod model;

#[cfg(all(target_os = "linux", feature = "native-gtk"))]
mod file;
#[cfg(all(target_os = "linux", feature = "native-gtk"))]
mod isolation;
#[cfg(all(target_os = "linux", feature = "native-gtk"))]
mod prompt;
#[cfg(all(target_os = "linux", feature = "native-gtk"))]
mod session;
#[cfg(all(target_os = "linux", feature = "native-gtk"))]
mod widget_lifecycle;

pub use error::DialogError;
pub use model::{FileAction, FileFilter, FileRequest, PromptChoice, PromptKind, PromptRequest};

#[cfg(all(target_os = "linux", feature = "native-gtk"))]
pub use file::show_file;
#[cfg(all(target_os = "linux", feature = "native-gtk"))]
pub use prompt::show_prompt;

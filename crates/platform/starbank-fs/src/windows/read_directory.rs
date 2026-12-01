//! Bounded directory enumeration using the parent of a retained source handle.

use std::{
	collections::VecDeque,
	ffi::OsString,
	fs::File,
	io,
	mem::offset_of,
	os::windows::{ffi::OsStringExt as _, io::AsRawHandle as _},
	path::{Path, PathBuf},
	ptr,
};

use cap_primitives::fs::{OpenOptions as RelativeOptions, OpenOptionsExt as _};
use windows_sys::{
	Wdk::Storage::FileSystem::{
		FILE_NAMES_INFORMATION, FileNamesInformation, NtQueryDirectoryFile,
	},
	Win32::{
		Foundation::{STATUS_NO_MORE_FILES, STATUS_PENDING, STATUS_SUCCESS},
		Storage::FileSystem::{
			FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_SHARE_READ, FILE_SHARE_WRITE,
		},
		System::IO::IO_STATUS_BLOCK,
	},
};

use crate::StorageError;

use super::{
	DIRECTORY_ACCESS, DirectoryScope, Identity, NO_REPARSE_OR_RECALL, check_directory,
	terminal_name,
};

const PAGE_BYTES: u32 = 8 * 1024;
const _: () = {
	assert!(offset_of!(FILE_NAMES_INFORMATION, NextEntryOffset) == records::NEXT_OFFSET);
	assert!(offset_of!(FILE_NAMES_INFORMATION, FileNameLength) == records::NAME_LENGTH_OFFSET);
	assert!(offset_of!(FILE_NAMES_INFORMATION, FileName) == records::NAME_OFFSET);
	assert!(std::mem::align_of::<Buffer>() >= records::RECORD_ALIGNMENT);
};

#[repr(C, align(8))]
struct Buffer([u8; PAGE_BYTES as usize]);

pub(super) struct AdjacentEntries<'scope> {
	_scope: &'scope DirectoryScope,
	directory: PathBuf,
	listing: File,
	buffer: Box<Buffer>,
	names: VecDeque<OsString>,
	position: ScanPosition,
}

#[derive(Clone, Copy)]
enum ScanPosition {
	First,
	More,
	Done,
}

pub(super) fn entries<'scope>(
	scope: &'scope DirectoryScope,
	parent: &Path,
) -> Result<AdjacentEntries<'scope>, StorageError> {
	let grandparent = scope._ancestors.last().ok_or(StorageError::Unsupported(
		"listing adjacent backups directly in a Windows drive root is unavailable",
	))?;
	let leaf = terminal_name(parent)?;
	// Reopen the parent relative to its retained ancestor. A cloned handle could
	// share the previous enumeration cursor.
	let mut options = RelativeOptions::new();
	options
		.access_mode(DIRECTORY_ACCESS | FILE_LIST_DIRECTORY)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(FILE_FLAG_BACKUP_SEMANTICS | NO_REPARSE_OR_RECALL);
	let listing =
		cap_primitives::fs::open(grandparent, Path::new(leaf), &options).map_err(|error| {
			StorageError::io("open retained Windows backup directory for listing", error)
		})?;
	check_directory(&listing)?;
	if Identity::read(&listing)? != scope.identity {
		return Err(StorageError::Conflict);
	}

	Ok(AdjacentEntries {
		_scope: scope,
		directory: parent.to_owned(),
		listing,
		buffer: Box::new(Buffer([0; PAGE_BYTES as usize])),
		names: VecDeque::new(),
		position: ScanPosition::First,
	})
}

impl Iterator for AdjacentEntries<'_> {
	type Item = Result<PathBuf, StorageError>;

	fn next(&mut self) -> Option<Self::Item> {
		loop {
			if let Some(name) = self.names.pop_front() {
				return Some(Ok(self.directory.join(name)));
			}
			let restart = match self.position {
				ScanPosition::First => true,
				ScanPosition::More => false,
				ScanPosition::Done => return None,
			};
			match read_page(&self.listing, &mut self.buffer, restart).and_then(|page| {
				page.map(records::parse_names)
					.transpose()
					.map_err(|error| StorageError::io("parse Windows backup directory", error))
			}) {
				Ok(Some(names)) => {
					self.names
						.extend(names.into_iter().map(|name| OsString::from_wide(&name)));
					self.position = ScanPosition::More;
				}
				Ok(None) => self.position = ScanPosition::Done,
				Err(error) => {
					self.position = ScanPosition::Done;
					return Some(Err(error));
				}
			}
		}
	}
}

fn read_page<'buffer>(
	listing: &File,
	buffer: &'buffer mut Buffer,
	restart: bool,
) -> Result<Option<&'buffer [u8]>, StorageError> {
	let mut completion = IO_STATUS_BLOCK::default();
	// SAFETY: entries constructs the sole live list handle using explicit SYNCHRONIZE
	// and a synchronous cap-primitives open. The aligned initialized buffer and status
	// block remain writable through the call. No async event or APC is registered.
	let status = unsafe {
		NtQueryDirectoryFile(
			listing.as_raw_handle(),
			ptr::null_mut(),
			None,
			ptr::null(),
			&raw mut completion,
			ptr::from_mut(buffer).cast(),
			PAGE_BYTES,
			FileNamesInformation,
			false,
			ptr::null(),
			restart,
		)
	};
	if status == STATUS_PENDING {
		// Returning would drop live kernel output storage if the synchronous invariant broke.
		std::process::abort();
	}
	if status == STATUS_NO_MORE_FILES {
		return Ok(None);
	}
	if status != STATUS_SUCCESS {
		return Err(StorageError::io(
			"query Windows backup directory",
			io::Error::other(format!("NTSTATUS {status:#010x}")),
		));
	}
	let written = buffer
		.0
		.get(..completion.Information)
		.filter(|written| !written.is_empty())
		.ok_or_else(|| {
			StorageError::io(
				"query Windows backup directory",
				io::Error::new(io::ErrorKind::InvalidData, "invalid byte count"),
			)
		})?;
	Ok(Some(written))
}

mod records;
#[cfg(test)]
mod tests;

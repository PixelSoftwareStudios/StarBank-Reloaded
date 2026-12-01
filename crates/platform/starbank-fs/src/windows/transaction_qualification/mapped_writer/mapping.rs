//! Unique bounded writable view; only this leaf owns mapping FFI and raw pointers.
//!
//! The consumed original file is closed before construction returns. No reference or
//! pointer to the view escapes. Construction and control mutation remain on the child's
//! independently reduced actor thread; no Send/Sync implementation is supplied.
//! Cleanup unmaps before closing the unnamed section. Failure aborts the owned child.
//!
//! https://learn.microsoft.com/windows/win32/api/memoryapi/nf-memoryapi-createfilemappingw
//! https://learn.microsoft.com/windows/win32/api/memoryapi/nf-memoryapi-mapviewoffile
//! https://learn.microsoft.com/windows/win32/api/memoryapi/nf-memoryapi-flushviewoffile

use std::{
	ffi::c_void,
	fs::File,
	io::{self, Write as _},
	os::windows::io::{AsRawHandle as _, FromRawHandle as _, IntoRawHandle as _, OwnedHandle},
	ptr::{self, NonNull},
};

use windows_sys::Win32::{
	Foundation::CloseHandle,
	System::Memory::{
		CreateFileMappingW, FILE_MAP_WRITE, FlushViewOfFile, MEMORY_MAPPED_VIEW_ADDRESS,
		MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile,
	},
};

use super::{BEFORE, MARKER_BYTE, MAX_BYTES};

pub(super) struct Mapping {
	view: Option<NonNull<c_void>>,
	section: Option<OwnedHandle>,
	length: usize,
}

impl Mapping {
	/// Consumes the verified READ|WRITE file; zero maximum size never extends it.
	pub(super) fn create(original: File, length: usize) -> io::Result<Self> {
		if length != BEFORE.len() || length == 0 || length > MAX_BYTES {
			return Err(io::Error::other(
				"mapping requires the bounded nonempty fixture length",
			));
		}
		// SAFETY: caller owns the verified synchronous READ|WRITE fixture. Null security
		// and name produce a non-inherited unnamed section; zero sizes preserve file EOF.
		let raw = unsafe {
			CreateFileMappingW(
				original.as_raw_handle(),
				ptr::null(),
				PAGE_READWRITE,
				0,
				0,
				ptr::null(),
			)
		};
		if raw.is_null() {
			return Err(io::Error::last_os_error());
		}
		// SAFETY: successful CreateFileMappingW transfers one new owned section handle.
		let section = unsafe { OwnedHandle::from_raw_handle(raw) };
		// SAFETY: this live PAGE_READWRITE section spans the existing nonempty file. The
		// bounded zero-offset view requests writable data only, without executable pages.
		let address =
			unsafe { MapViewOfFile(section.as_raw_handle(), FILE_MAP_WRITE, 0, 0, length) };
		let view = NonNull::new(address.Value).ok_or_else(io::Error::last_os_error)?;
		let original = original.into_raw_handle();
		// SAFETY: the verified File's ownership transfers exactly once. Confirm closure
		// before readiness so an unnoticed ordinary write handle cannot explain refusal.
		if unsafe { CloseHandle(original) } == 0 {
			fail_stop(b"Owned mapping original file close failed; aborting fixture child\n");
		}
		Ok(Self {
			view: Some(view),
			section: Some(section),
			length,
		})
	}

	/// Fresh control only. No transaction or other fixture writer exists at this cut.
	pub(super) fn write_control_marker(&mut self) -> io::Result<()> {
		let view = self
			.view
			.ok_or_else(|| io::Error::other("mapping already released"))?;
		// SAFETY: the live unique writable view contains length>0 initialized fixture bytes.
		// No Rust slice/reference escapes; no concurrent controller transaction is permitted
		// in this control. In-page faults terminate only the parent's owned child process.
		let original = unsafe { view.as_ptr().cast::<u8>().read_volatile() };
		if original != BEFORE[0] {
			return Err(io::Error::other(
				"fresh mapped control differs before its first-byte marker",
			));
		}
		// SAFETY: same live uniquely accessed writable view; offset zero lies within length.
		unsafe { view.as_ptr().cast::<u8>().write_volatile(MARKER_BYTE) };
		// SAFETY: same validated view span remains mapped. This requests writeback only,
		// without a claim about file timestamps, metadata flush or physical power loss.
		if unsafe { FlushViewOfFile(view.as_ptr(), self.length) } == 0 {
			return Err(io::Error::last_os_error());
		}
		Ok(())
	}

	pub(super) fn release(mut self) -> io::Result<()> {
		self.close()
	}

	fn close(&mut self) -> io::Result<()> {
		if let Some(view) = self.view {
			// SAFETY: the exact base was returned by MapViewOfFile and has not been unmapped.
			if unsafe {
				UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
					Value: view.as_ptr(),
				})
			} == 0
			{
				return Err(io::Error::last_os_error());
			}
			self.view = None;
		}
		if let Some(section) = self.section.take() {
			let raw = section.into_raw_handle();
			// SAFETY: ownership was removed from OwnedHandle exactly once, after its view was
			// unmapped. A failed close cannot be represented as a released child capability.
			if unsafe { CloseHandle(raw) } == 0 {
				fail_stop(b"Owned mapping section close failed; aborting fixture child\n");
			}
		}
		Ok(())
	}
}

impl Drop for Mapping {
	fn drop(&mut self) {
		if self.close().is_err() {
			fail_stop(b"Owned mapped-view cleanup failed; aborting fixture child\n");
		}
	}
}

fn fail_stop(message: &'static [u8]) -> ! {
	// Error reporting must not panic into the test harness instead of terminating.
	let _ = io::stderr().write_all(message);
	std::process::abort();
}

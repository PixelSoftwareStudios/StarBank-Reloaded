//! FILE_BASIC_INFO operations on the independently owned ordinary metadata handle.
//!
//! https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-setfileinformationbyhandle
use super::BasicMarker;
use std::{fs::File, io, os::windows::io::AsRawHandle as _};
use windows_sys::Win32::{
	Foundation::{ERROR_SHARING_VIOLATION, ERROR_TRANSACTIONAL_CONFLICT},
	Storage::FileSystem::{FILE_BASIC_INFO, FileBasicInfo, SetFileInformationByHandle},
};

#[derive(Debug)]
pub(super) enum SetResult {
	Refused(i32),
	Applied(BasicMarker),
}

pub(super) fn read(file: &File) -> io::Result<BasicMarker> {
	// SAFETY: the actor owns this live metadata-read handle; the SDK class matches its output.
	let basic = unsafe { crate::windows::query::<FILE_BASIC_INFO>(file, FileBasicInfo) }
		.map_err(io::Error::other)?;
	Ok(BasicMarker {
		created: basic.CreationTime,
		attributes: basic.FileAttributes,
	})
}

pub(super) fn set(file: &File, marker: BasicMarker) -> io::Result<SetResult> {
	let before = read(file)?;
	let basic = FILE_BASIC_INFO {
		CreationTime: marker.created,
		FileAttributes: marker.attributes,
		..Default::default()
	};
	// SAFETY: this exact owned actor handle has FILE_WRITE_ATTRIBUTES. The initialized
	// SDK structure remains live; zero time fields leave unrelated times unchanged.
	let accepted = unsafe {
		SetFileInformationByHandle(
			file.as_raw_handle(),
			FileBasicInfo,
			(&raw const basic).cast(),
			u32::try_from(size_of::<FILE_BASIC_INFO>()).map_err(io::Error::other)?,
		)
	};
	// Preserve BOOL's GetLastError immediately, before any readback/native call.
	let error = (accepted == 0).then(io::Error::last_os_error);
	let after = read(file).map_err(|readback| io::Error::other(format!("preopened attribute set accepted={} native_error={:?}; readback failed qualified=false: {readback}", accepted != 0, error.as_ref().and_then(io::Error::raw_os_error))))?;
	if let Some(error) = error {
		let code = error.raw_os_error();
		if after != before {
			return Err(io::Error::other(format!(
				"preopened attribute set native_error={code:?}; observed_mutation=true qualified=false despite refusal"
			)));
		}
		return match code {
			Some(code)
				if code == ERROR_SHARING_VIOLATION.cast_signed()
					|| code == ERROR_TRANSACTIONAL_CONFLICT.cast_signed() =>
			{
				Ok(SetResult::Refused(code))
			}
			_ => Err(io::Error::other(format!(
				"preopened attribute set unexpected native_error={code:?}; observed_mutation=false qualified=false: {error}"
			))),
		};
	}
	if after != marker || after == before {
		return Err(io::Error::other(format!(
			"preopened attribute set accepted=true; observed_mutation={} qualified=false; exact changed marker not observed",
			after != before
		)));
	}
	Ok(SetResult::Applied(after))
}

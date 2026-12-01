use std::{
	ffi::{OsStr, OsString},
	fs::File,
	io,
	os::windows::{ffi::OsStringExt as _, io::AsRawHandle as _},
	path::{Component, PathBuf, Prefix},
	ptr,
};

use windows_sys::Win32::Storage::FileSystem::{
	FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
	GetVolumeInformationByHandleW, VOLUME_NAME_GUID,
};

use super::{MAX_WIDE_PATH_UNITS, context};

pub(in super::super) struct HeldVolumePath<'file> {
	wide: Vec<u16>,
	source: &'file File,
}

impl<'file> HeldVolumePath<'file> {
	pub(in super::super) fn from_fixture(source: &'file File, leaf: &OsStr) -> io::Result<Self> {
		require_ntfs(source)?;
		let mut wide = vec![u16::MAX; MAX_WIDE_PATH_UNITS as usize];
		// SAFETY: source is live and wide is writable for the advertised size.
		let length = unsafe {
			GetFinalPathNameByHandleW(
				source.as_raw_handle(),
				wide.as_mut_ptr(),
				MAX_WIDE_PATH_UNITS,
				VOLUME_NAME_GUID,
			)
		};
		if length == 0 {
			return Err(context(
				"read held fixture volume path",
				io::Error::last_os_error(),
			));
		}
		let path = decode_path(&wide, length)?;
		let mut parts = path.components();
		if !matches!(parts.next(), Some(Component::Prefix(prefix))
			if matches!(prefix.kind(), Prefix::Verbatim(volume) if is_volume_guid(volume)))
			|| parts.next() != Some(Component::RootDir)
			|| !parts.all(|component| matches!(component, Component::Normal(_)))
			|| path.file_name() != Some(leaf)
		{
			return Err(invalid(
				"held fixture does not have the expected volume GUID path",
			));
		}
		wide.truncate(length as usize + 1);
		Ok(Self { wide, source })
	}

	pub(super) fn as_ptr(&self) -> *const u16 {
		self.wide.as_ptr()
	}

	pub(super) fn require_same_file(&self, writer: &File) -> io::Result<()> {
		let source = file_id(self.source)?;
		let opened = file_id(writer)?;
		if opened.VolumeSerialNumber != source.VolumeSerialNumber
			|| opened.FileId.Identifier != source.FileId.Identifier
		{
			return Err(invalid(
				"transaction opened a different file than the NTFS fixture",
			));
		}
		Ok(())
	}
}

pub(super) fn decode_path(wide: &[u16], length: u32) -> io::Result<PathBuf> {
	// The successful Win32 length excludes its terminator. A required-size
	// response does not fit in the original buffer and is rejected.
	let (end, path) = wide
		.get(..=length as usize)
		.and_then(<[u16]>::split_last)
		.ok_or_else(|| invalid("resolved Windows path exceeds its bounded buffer"))?;
	if *end != 0 || path.contains(&0) {
		return Err(invalid("resolved Windows path lacks one terminal NUL"));
	}
	Ok(PathBuf::from(OsString::from_wide(path)))
}

fn is_volume_guid(volume: &OsStr) -> bool {
	let Some(guid) = volume
		.to_str()
		.and_then(|value| value.strip_prefix("Volume{")?.strip_suffix('}'))
	else {
		return false;
	};
	guid.len() == 36
		&& guid.bytes().enumerate().all(|(index, byte)| {
			if matches!(index, 8 | 13 | 18 | 23) {
				byte == b'-'
			} else {
				byte.is_ascii_hexdigit()
			}
		})
}

fn require_ntfs(source: &File) -> io::Result<()> {
	const NTFS: [u16; 5] = [b'N' as u16, b'T' as u16, b'F' as u16, b'S' as u16, 0];
	let mut name = [u16::MAX; 32];
	// SAFETY: the borrowed File stays live, name covers the reported length and
	// optional volume outputs are absent.
	let result = unsafe {
		GetVolumeInformationByHandleW(
			source.as_raw_handle(),
			ptr::null_mut(),
			0,
			ptr::null_mut(),
			ptr::null_mut(),
			ptr::null_mut(),
			name.as_mut_ptr(),
			name.len() as u32,
		)
	};
	if result == 0 {
		return Err(context(
			"read held fixture filesystem type",
			io::Error::last_os_error(),
		));
	}
	if !name.starts_with(&NTFS) {
		return Err(io::Error::new(
			io::ErrorKind::Unsupported,
			"loader probe requires local NTFS",
		));
	}
	Ok(())
}

fn file_id(file: &File) -> io::Result<FILE_ID_INFO> {
	let mut info = FILE_ID_INFO::default();
	// SAFETY: the FileIdInfo selector writes exactly the initialized SDK struct
	// through the output pointer while the borrowed file handle is still live.
	let result = unsafe {
		GetFileInformationByHandleEx(
			file.as_raw_handle(),
			FileIdInfo,
			(&raw mut info).cast(),
			size_of::<FILE_ID_INFO>() as u32,
		)
	};
	if result == 0 {
		return Err(context(
			"read held NTFS file identity",
			io::Error::last_os_error(),
		));
	}
	Ok(info)
}

fn invalid(reason: &'static str) -> io::Error {
	io::Error::new(io::ErrorKind::InvalidData, reason)
}

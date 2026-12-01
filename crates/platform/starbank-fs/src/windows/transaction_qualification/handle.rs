use std::{
	ffi::OsString,
	fs::File,
	io,
	os::windows::{
		ffi::OsStringExt as _,
		io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle},
	},
	path::{Component, PathBuf, Prefix},
	ptr,
};

use windows_sys::Win32::{
	Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE},
	Storage::FileSystem::{
		CommitTransaction, CreateFileTransactedW, CreateTransaction, FILE_SHARE_READ,
		FILE_SHARE_WRITE, GetFinalPathNameByHandleW, OPEN_EXISTING, RollbackTransaction,
		SetEndOfFile, TRANSACTION_DO_NOT_PROMOTE, VOLUME_NAME_GUID,
	},
};

use crate::{StorageError, windows::NO_REPARSE_OR_RECALL};

// Wide path capacity includes the terminal NUL for the extended-length Windows path.
const PATH_CAPACITY: u32 = 32_768;
// KTM applies this timeout before the transaction is prepared. It is not a commit deadline.
const TRANSACTION_TIMEOUT_MS: u32 = 15_000;
// KTM defines zero as infinite: only the process probe's owned parent/job kills end this wait.
const PROCESS_CONTROLLED_TIMEOUT_MS: u32 = 0;
const STREAM_SEPARATOR: u16 = b':' as u16;
const DATA_STREAM_TYPE: [u16; 6] = [
	b':' as u16,
	b'$' as u16,
	b'D' as u16,
	b'A' as u16,
	b'T' as u16,
	b'A' as u16,
];

pub(super) struct Transaction(OwnedHandle);

impl Transaction {
	pub(super) fn begin() -> Result<Self, StorageError> {
		Self::with_timeout(TRANSACTION_TIMEOUT_MS)
	}

	/// Parent job/kill deadlines, rather than KTM expiry, own this process-cut lifetime.
	pub(super) fn begin_process_cut() -> Result<Self, StorageError> {
		Self::with_timeout(PROCESS_CONTROLLED_TIMEOUT_MS)
	}

	fn with_timeout(timeout_ms: u32) -> Result<Self, StorageError> {
		// SAFETY: null attributes give a noninheritable handle. The optional unit-of-work ID
		// and description are absent, and the two reserved isolation parameters are zero.
		let handle = unsafe {
			CreateTransaction(
				ptr::null_mut(),
				ptr::null_mut(),
				TRANSACTION_DO_NOT_PROMOTE,
				0,
				0,
				timeout_ms,
				ptr::null(),
			)
		};
		owned(handle, "create local NTFS transaction").map(Self)
	}

	pub(super) fn open_writer(&self, path: &VolumePath) -> Result<File, StorageError> {
		// SAFETY: VolumePath holds the validated, NUL-terminated native name. The transaction
		// is live, and the optional security, template, miniversion, and reserved inputs are absent.
		let handle = unsafe {
			CreateFileTransactedW(
				path.wide.as_ptr(),
				GENERIC_READ | GENERIC_WRITE,
				FILE_SHARE_READ,
				ptr::null(),
				OPEN_EXISTING,
				NO_REPARSE_OR_RECALL,
				ptr::null_mut(),
				self.0.as_raw_handle(),
				ptr::null(),
				ptr::null(),
			)
		};
		owned(handle, "open existing transacted NTFS file").map(File::from)
	}

	/// Read access only; after writer admission TxF still assigns writer isolation semantics.
	/// The caller closes each returned ADS handle before ending this same transaction.
	pub(super) fn open_named_reader(
		&self,
		path: &VolumePath,
		suffix: &[u16],
	) -> Result<File, StorageError> {
		let wide = named_stream_path(path, suffix)?;
		// SAFETY: the path is a validated held volume-GUID name plus a bounded counted
		// data-stream suffix and terminal NUL. This exact owned transaction remains live.
		// No write/create/delete right or optional template/miniversion is requested.
		let handle = unsafe {
			CreateFileTransactedW(
				wide.as_ptr(),
				GENERIC_READ,
				FILE_SHARE_READ | FILE_SHARE_WRITE,
				ptr::null(),
				OPEN_EXISTING,
				NO_REPARSE_OR_RECALL,
				ptr::null_mut(),
				self.0.as_raw_handle(),
				ptr::null(),
				ptr::null(),
			)
		};
		owned(
			handle,
			"open existing named stream in the same NTFS transaction",
		)
		.map(File::from)
	}

	pub(super) fn commit(self) -> Result<(), StorageError> {
		// SAFETY: this live transaction handle is owned. The caller has closed every
		// transacted file handle before requesting the synchronous commit.
		let result = unsafe { CommitTransaction(self.0.as_raw_handle()) };
		checked(result, "commit local NTFS transaction")
	}

	pub(super) fn rollback(self) -> Result<(), StorageError> {
		// SAFETY: the live noninheritable handle belongs to this transaction. The caller has
		// closed its transacted file handle before requesting the synchronous rollback.
		let result = unsafe { RollbackTransaction(self.0.as_raw_handle()) };
		checked(result, "roll back local NTFS transaction")
	}
}

fn named_stream_path(path: &VolumePath, suffix: &[u16]) -> Result<Vec<u16>, StorageError> {
	let name = suffix
		.strip_prefix(&[STREAM_SEPARATOR])
		.and_then(|rest| rest.strip_suffix(DATA_STREAM_TYPE.as_slice()))
		.filter(|name| !name.is_empty())
		.ok_or(StorageError::UnsafePath(
			"expected a nonempty named $DATA stream suffix",
		))?;
	if name.iter().any(|&unit| {
		unit == 0 || unit == STREAM_SEPARATOR || unit == b'/' as u16 || unit == b'\\' as u16
	}) {
		return Err(StorageError::UnsafePath(
			"unsafe counted named-stream suffix",
		));
	}
	let Some((&0, base)) = path.wide.split_last() else {
		return Err(StorageError::UnsafePath(
			"held volume path has no terminal NUL",
		));
	};
	if base.contains(&0) {
		return Err(StorageError::UnsafePath(
			"held volume path has an interior NUL",
		));
	}
	let length = base
		.len()
		.checked_add(suffix.len())
		.and_then(|len| len.checked_add(1))
		.filter(|&len| len <= PATH_CAPACITY as usize)
		.ok_or(StorageError::UnsafePath(
			"named stream exceeds the wide path bound",
		))?;
	let mut wide = Vec::with_capacity(length);
	wide.extend_from_slice(base);
	wide.extend_from_slice(suffix);
	wide.push(0);
	Ok(wide)
}

pub(super) struct VolumePath {
	pub(super) path: PathBuf,
	wide: Vec<u16>,
}

impl VolumePath {
	pub(super) fn from_handle(file: &File) -> Result<Self, StorageError> {
		let mut wide = vec![u16::MAX; PATH_CAPACITY as usize];
		// SAFETY: the descriptor is live and the buffer has PATH_CAPACITY writable UTF-16 units.
		let length = unsafe {
			GetFinalPathNameByHandleW(
				file.as_raw_handle(),
				wide.as_mut_ptr(),
				PATH_CAPACITY,
				VOLUME_NAME_GUID,
			)
		};
		if length == 0 {
			return Err(last_error("resolve a held NTFS name to a volume GUID path"));
		}
		if length >= PATH_CAPACITY {
			return Err(StorageError::UnsafePath(
				"held NTFS name exceeds the wide path bound",
			));
		}
		wide.truncate(length as usize + 1);
		let Some((&0, name)) = wide.split_last() else {
			return Err(StorageError::UnsafePath(
				"held NTFS name has no terminal NUL",
			));
		};
		if name.contains(&0) {
			return Err(StorageError::UnsafePath(
				"held NTFS name has an interior NUL",
			));
		}
		let path = PathBuf::from(OsString::from_wide(name));
		let mut components = path.components();
		let guid_root = matches!(components.next(), Some(Component::Prefix(prefix))
			if matches!(prefix.kind(), Prefix::Verbatim(volume) if native_volume_guid(volume)));
		if !guid_root || components.next() != Some(Component::RootDir) {
			return Err(StorageError::UnsafePath(
				"held NTFS name is not rooted at a volume GUID",
			));
		}
		Ok(Self { path, wide })
	}
}

fn native_volume_guid(volume: &std::ffi::OsStr) -> bool {
	// The volume prefix itself is ASCII; the rest of the returned path stays native UTF-16.
	let Some(guid) = volume
		.to_str()
		.and_then(|name| name.strip_prefix("Volume{")?.strip_suffix('}'))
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

pub(super) fn finish_at_cursor(file: &File) -> Result<(), StorageError> {
	// SAFETY: the file is a live transacted writer. SetEndOfFile uses the current cursor,
	// which the caller has positioned just after the complete replacement bytes.
	let result = unsafe { SetEndOfFile(file.as_raw_handle()) };
	checked(result, "set transacted NTFS end of file")
}

fn owned(handle: HANDLE, operation: &'static str) -> Result<OwnedHandle, StorageError> {
	if handle == INVALID_HANDLE_VALUE {
		return Err(last_error(operation));
	}
	// SAFETY: only CreateTransaction and CreateFileTransactedW results arrive here. Both
	// transfer ownership of a newly opened handle on success.
	Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn checked(result: i32, operation: &'static str) -> Result<(), StorageError> {
	if result == 0 {
		Err(last_error(operation))
	} else {
		Ok(())
	}
}

fn last_error(operation: &'static str) -> StorageError {
	StorageError::io(operation, io::Error::last_os_error())
}

#[test]
fn counted_ads_suffix_preserves_native_units_and_rejects_path_escapes() {
	let base = r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\bank.SC2Bank";
	let path = VolumePath {
		path: PathBuf::from(base),
		wide: base.encode_utf16().chain([0]).collect(),
	};
	let suffix: Vec<_> = ":Bank É 二 🙂:$DATA".encode_utf16().collect();
	let actual = named_stream_path(&path, &suffix).expect("valid counted fixture suffix");
	assert_eq!(
		actual,
		base.encode_utf16()
			.chain(suffix.iter().copied())
			.chain([0])
			.collect::<Vec<_>>()
	);
	// An unpaired high surrogate must remain a native unit, never pass through String.
	const UNPAIRED_HIGH_SURROGATE: u16 = 0xD800;
	let mut unpaired = vec![STREAM_SEPARATOR, UNPAIRED_HIGH_SURROGATE];
	unpaired.extend_from_slice(&DATA_STREAM_TYPE);
	let actual = named_stream_path(&path, &unpaired).expect("counted unpaired native unit");
	let base_units = path.wide.len() - 1;
	assert_eq!(&actual[base_units..actual.len() - 1], unpaired.as_slice());
	for suffix in [
		"::$DATA",
		":x",
		":x:$INDEX_ALLOCATION",
		":x:y:$DATA",
		":x/y:$DATA",
		":x\\y:$DATA",
		":x\0y:$DATA",
		":x:$DATA\0",
	] {
		assert!(
			named_stream_path(&path, &suffix.encode_utf16().collect::<Vec<_>>()).is_err(),
			"{suffix:?}"
		);
	}
	let oversized = VolumePath {
		path: path.path.clone(),
		wide: vec![b'x' as u16; PATH_CAPACITY as usize],
	};
	assert!(named_stream_path(&oversized, &suffix).is_err());
	let mut too_long = oversized;
	too_long.wide.push(0);
	assert!(named_stream_path(&too_long, &suffix).is_err());
}

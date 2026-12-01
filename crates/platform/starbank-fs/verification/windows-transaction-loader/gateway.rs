//! Test-only TxF gateway. No imports bind to TxF exports at program startup.

#[path = "gateway/path.rs"]
mod path;
#[path = "gateway/resolution.rs"]
mod resolution;

use std::{
	ffi::c_void,
	fs::File,
	io::{self, Read},
	mem,
	os::windows::{
		ffi::OsStrExt as _,
		io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle},
	},
	path::{Component, Path, Prefix},
	ptr,
};

use windows_sys::{
	Win32::{
		Foundation::{
			FreeLibrary, GENERIC_READ, GENERIC_WRITE, HANDLE, HMODULE, INVALID_HANDLE_VALUE,
		},
		Security::SECURITY_ATTRIBUTES,
		Storage::FileSystem::{
			FILE_CREATION_DISPOSITION, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
			FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE, FILE_SHARE_READ, OPEN_EXISTING,
			TRANSACTION_DO_NOT_PROMOTE, TXFS_MINIVERSION,
		},
		System::{
			LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
			SystemInformation::GetSystemDirectoryW,
		},
	},
	core::{BOOL, GUID, PCWSTR},
};

pub(super) use path::HeldVolumePath;
use resolution::{Export, ModuleName, resolve};

// Match windows-sys 0.61.2 Win32::Storage::FileSystem prototypes exactly.
type RawExport = unsafe extern "system" fn() -> isize;
type CreateTransactionFn = unsafe extern "system" fn(
	*mut SECURITY_ATTRIBUTES,
	*mut GUID,
	u32,
	u32,
	u32,
	u32,
	PCWSTR,
) -> HANDLE;
type FinishTransactionFn = unsafe extern "system" fn(HANDLE) -> BOOL;
type CreateFileTransactedFn = unsafe extern "system" fn(
	PCWSTR,
	u32,
	FILE_SHARE_MODE,
	*const SECURITY_ATTRIBUTES,
	FILE_CREATION_DISPOSITION,
	FILE_FLAGS_AND_ATTRIBUTES,
	HANDLE,
	HANDLE,
	*const TXFS_MINIVERSION,
	*const c_void,
) -> HANDLE;

const MAX_WIDE_PATH_UNITS: u32 = 32_768;
const ACTIVE_TIMEOUT_MS: u32 = 15_000;

struct Module(HMODULE);

impl Module {
	fn load(system: &Path, name: ModuleName) -> io::Result<Self> {
		let wide: Vec<_> = system
			.join(name.filename())
			.as_os_str()
			.encode_wide()
			.chain([0])
			.collect();
		// SAFETY: wide is a live, NUL-terminated absolute path from a checked Windows
		// system directory and a fixed DLL leaf. The reserved file handle is absent.
		let handle =
			unsafe { LoadLibraryExW(wide.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
		if handle.is_null() {
			return Err(io::Error::last_os_error());
		}
		Ok(Self(handle))
	}

	fn lookup(&self, export: Export) -> io::Result<RawExport> {
		// SAFETY: the counted module reference is live. Export names are fixed C strings.
		unsafe { GetProcAddress(self.0, export.name().as_ptr().cast()) }
			.ok_or_else(io::Error::last_os_error)
	}
}

impl Drop for Module {
	fn drop(&mut self) {
		// SAFETY: LoadLibraryExW returned this owned reference. No transaction or writer
		// can outlive the API that owns it.
		unsafe { FreeLibrary(self.0) };
	}
}

pub(super) struct TxApi {
	create: CreateTransactionFn,
	commit: FinishTransactionFn,
	rollback: FinishTransactionFn,
	open: CreateFileTransactedFn,
	_ktm: Module,
	_kernel: Module,
}

impl TxApi {
	pub(super) fn load() -> io::Result<Self> {
		let system = system_directory()?;
		let exports = resolve(|module| Module::load(&system, module), Module::lookup)?;
		// SAFETY: resolve accepted all exact name/provider pairs from the system
		// modules. Each cast uses its pinned SDK ABI; both module references are retained.
		let api = unsafe {
			Self {
				create: mem::transmute::<RawExport, CreateTransactionFn>(
					exports.create_transaction,
				),
				commit: mem::transmute::<RawExport, FinishTransactionFn>(
					exports.commit_transaction,
				),
				rollback: mem::transmute::<RawExport, FinishTransactionFn>(
					exports.rollback_transaction,
				),
				open: mem::transmute::<RawExport, CreateFileTransactedFn>(
					exports.create_file_transacted,
				),
				_ktm: exports.ktm,
				_kernel: exports.kernel,
			}
		};
		Ok(api)
	}

	pub(super) fn begin(&self) -> io::Result<Transaction<'_>> {
		// SAFETY: the resolved CreateTransaction ABI is live. Null attributes make
		// the new handle non-inheritable; other unused arguments have documented values.
		let handle = unsafe {
			(self.create)(
				ptr::null_mut(),
				ptr::null_mut(),
				TRANSACTION_DO_NOT_PROMOTE,
				0,
				0,
				ACTIVE_TIMEOUT_MS,
				ptr::null(),
			)
		};
		Ok(Transaction {
			handle: owned(handle).map_err(|err| context("begin local TxF transaction", err))?,
			api: self,
		})
	}
}

pub(super) struct Transaction<'api> {
	handle: OwnedHandle,
	api: &'api TxApi,
}

impl Transaction<'_> {
	pub(super) fn with_open_existing<T>(
		&self,
		path: &HeldVolumePath<'_>,
		observe: impl FnOnce(&mut dyn Read) -> io::Result<T>,
	) -> io::Result<T> {
		// SAFETY: the issued path is a NUL-terminated volume GUID name bound to a
		// held file. The transaction and dynamic export are live. Optional inputs are absent.
		let handle = unsafe {
			(self.api.open)(
				path.as_ptr(),
				GENERIC_READ | GENERIC_WRITE,
				FILE_SHARE_READ,
				ptr::null(),
				OPEN_EXISTING,
				FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
				ptr::null_mut(),
				self.handle.as_raw_handle(),
				ptr::null(),
				ptr::null(),
			)
		};
		let mut file = File::from(
			owned(handle).map_err(|err| context("open existing path through TxF", err))?,
		);
		path.require_same_file(&file)?;
		// The callback can borrow the reader, but the gateway owns the File and
		// closes it before returning, even if the callback forgets its borrow.
		let observation = observe(&mut file);
		drop(file);
		observation
	}

	pub(super) fn commit(self) -> io::Result<()> {
		// SAFETY: self owns a live transaction, and cannot be consumed during a
		// scoped file callback. The API keeps the export live for the call.
		let result = unsafe { (self.api.commit)(self.handle.as_raw_handle()) };
		checked(result, "commit empty TxF transaction")
	}

	pub(super) fn rollback(self) -> io::Result<()> {
		// SAFETY: self owns a live transaction, and cannot be consumed during a
		// scoped file callback. The API keeps the export live for the call.
		let result = unsafe { (self.api.rollback)(self.handle.as_raw_handle()) };
		checked(result, "roll back untouched TxF transaction")
	}
}

// Keep the API borrowed until the transaction handle's drop glue runs, even
// when the last explicit use of the transaction ended earlier.
impl Drop for Transaction<'_> {
	fn drop(&mut self) {}
}

fn system_directory() -> io::Result<std::path::PathBuf> {
	let mut units = vec![u16::MAX; MAX_WIDE_PATH_UNITS as usize];
	// SAFETY: units is initialized and writable for the whole advertised capacity.
	let length = unsafe { GetSystemDirectoryW(units.as_mut_ptr(), MAX_WIDE_PATH_UNITS) };
	if length == 0 {
		return Err(context(
			"query the Windows system directory",
			io::Error::last_os_error(),
		));
	}
	let path = path::decode_path(&units, length)?;
	let mut parts = path.components();
	if !matches!(parts.next(), Some(Component::Prefix(prefix))
		if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
		|| parts.next() != Some(Component::RootDir)
		|| !parts.all(|component| matches!(component, Component::Normal(_)))
	{
		return Err(io::Error::new(
			io::ErrorKind::InvalidData,
			"system directory is not an absolute local disk path",
		));
	}
	Ok(path)
}

fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
	if handle.is_null() || handle == INVALID_HANDLE_VALUE {
		return Err(io::Error::last_os_error());
	}
	// SAFETY: these are successful transaction and file openings that transfer unique ownership.
	Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn checked(result: BOOL, operation: &'static str) -> io::Result<()> {
	if result == 0 {
		return Err(context(operation, io::Error::last_os_error()));
	}
	Ok(())
}

pub(super) fn context(operation: &'static str, source: io::Error) -> io::Error {
	io::Error::new(source.kind(), format!("{operation}: {source}"))
}

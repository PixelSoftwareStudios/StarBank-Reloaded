//! Held directory authority for the host application's default backup location.
#![forbid(unsafe_code)]

use std::{
	ffi::OsStr,
	fmt,
	fs::File,
	path::{Path, PathBuf},
};

use cap_primitives::fs::{OpenOptions, OpenOptionsExt as _};
use windows_sys::Win32::{
	Foundation::ERROR_FILE_NOT_FOUND,
	Storage::FileSystem::{
		FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL,
	},
};

use super::{
	DIRECTORY_ACCESS, DirectoryScope, Identity, NO_REPARSE_OR_RECALL, WindowsDirectoryIdentity,
	check_directory,
	create::{WRITABLE_PARENT_ACCESS, require_case_insensitive, require_ntfs, validate_leaf},
	stage_security::PrivateStageSecurity,
	sync::flush,
	terminal_name,
};
use crate::StorageError;

pub(super) const BACKUPS_DIRECTORY: &str = "Backups";
const DIRECTORY_FLAGS: u32 = FILE_FLAG_BACKUP_SEMANTICS | NO_REPARSE_OR_RECALL;
const DIRECTORY_SHARING: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE;

/// Holds the default backup directory and its local NTFS ancestor handles.
pub struct WindowsDefaultBackupDirectory {
	path: PathBuf,
	scope: DirectoryScope,
}

impl WindowsDefaultBackupDirectory {
	/// Opens or provisions the host application's fixed Backups directory.
	///
	/// Call from trusted host code with its resolved app-data path. The OS data
	/// parent must already exist. Existing directories keep their security descriptors.
	/// Application names must be ordinary single Win32 leaves without device aliases.
	/// Missing application and backup children receive protected owner security.
	///
	/// # Errors
	///
	/// Rejects unsafe paths, unqualified directories, access failures, collisions,
	/// and filesystem verification or flush failures. A failure after exclusive
	/// creation can leave an application or backup directory in place.
	pub fn prepare(host_app_data: &Path) -> Result<Self, StorageError> {
		let location = HostAppData::new(host_app_data)?;
		let base = location.open_base()?;
		let app = match existing_child(&base, location.leaf)? {
			Some(child) => attach_child(base, child)?,
			None => provision_child(base, location.parent, location.leaf)?,
		};
		let name = OsStr::new(BACKUPS_DIRECTORY);
		let path = host_app_data.join(name);
		let scope = match existing_child(&app, name)? {
			Some(child) => {
				let scope = attach_child(app, child)?;
				let writable = open_writable(&scope, &path)?;
				flush(&writable, "sync existing Windows backup directory")?;
				scope
			}
			None => provision_child(app, host_app_data, name)?,
		};
		let grant = Self { path, scope };
		grant.validate()?;
		Ok(grant)
	}

	/// Opens the host application's fixed Backups directory for inspection.
	///
	/// Call from trusted host code with its resolved app-data path. This is read-only.
	/// An absent application directory or Backups child returns None after
	/// qualifying the existing data parent and any existing managed child.
	///
	/// # Errors
	///
	/// Rejects missing or unsafe data parents, unqualified children, and access
	/// or filesystem observation failures.
	pub fn open_existing(host_app_data: &Path) -> Result<Option<Self>, StorageError> {
		let location = HostAppData::new(host_app_data)?;
		let base = location.open_base()?;
		let Some(app) = existing_child(&base, location.leaf)? else {
			return Ok(None);
		};
		let app = attach_child(base, app)?;
		let name = OsStr::new(BACKUPS_DIRECTORY);
		let Some(backups) = existing_child(&app, name)? else {
			return Ok(None);
		};
		Ok(Some(Self {
			path: host_app_data.join(name),
			scope: attach_child(app, backups)?,
		}))
	}

	/// Returns the host-resolved path associated with this held grant.
	#[must_use]
	pub fn path(&self) -> &Path {
		&self.path
	}

	/// Returns the held local volume and file identity for later comparison.
	#[must_use]
	pub fn identity(&self) -> WindowsDirectoryIdentity {
		WindowsDirectoryIdentity::from_scope(&self.scope)
	}

	/// Rechecks the current name and directory profile against the held identity.
	///
	/// # Errors
	///
	/// Rejects a missing, changed, inaccessible, or unqualified directory binding.
	pub fn validate(&self) -> Result<(), StorageError> {
		let app = self.path.parent().ok_or(StorageError::Conflict)?;
		let fresh = Self::open_existing(app)?.ok_or(StorageError::Conflict)?;
		if fresh.identity() != self.identity()
			|| Identity::read(&self.scope.parent)? != self.scope.identity
		{
			return Err(StorageError::Conflict);
		}
		Ok(())
	}
}

impl fmt::Debug for WindowsDefaultBackupDirectory {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("WindowsDefaultBackupDirectory")
			.finish_non_exhaustive()
	}
}

struct HostAppData<'a> {
	parent: &'a Path,
	leaf: &'a OsStr,
}

impl<'a> HostAppData<'a> {
	fn new(path: &'a Path) -> Result<Self, StorageError> {
		if !path.is_absolute() {
			return Err(StorageError::UnsafePath(
				"the host app data path must be absolute",
			));
		}
		let parent = path
			.parent()
			.filter(|path| path.file_name().is_some())
			.ok_or(StorageError::UnsafePath(
				"the host data parent must be below the drive root",
			))?;
		let leaf = terminal_name(path)?;
		validate_directory_leaf(leaf)?;
		Ok(Self { parent, leaf })
	}

	fn open_base(&self) -> Result<DirectoryScope, StorageError> {
		let base = DirectoryScope::open_parent(self.parent)?;
		require_ntfs(&base.parent)?;
		require_case_insensitive(&base.parent)?;
		Ok(base)
	}
}

fn existing_child(parent: &DirectoryScope, leaf: &OsStr) -> Result<Option<File>, StorageError> {
	match open_relative_handle(&parent.parent, leaf, DIRECTORY_ACCESS) {
		Ok(child) => {
			require_directory_profile(&child)?;
			Ok(Some(child))
		}
		Err(StorageError::Io { source, .. })
			if source.raw_os_error() == Some(ERROR_FILE_NOT_FOUND.cast_signed()) =>
		{
			Ok(None)
		}
		Err(error) => Err(error),
	}
}

fn open_relative_handle(parent: &File, leaf: &OsStr, access: u32) -> Result<File, StorageError> {
	validate_directory_leaf(leaf)?;
	let mut options = OpenOptions::new();
	options
		.access_mode(access)
		.share_mode(DIRECTORY_SHARING)
		.custom_flags(DIRECTORY_FLAGS);
	cap_primitives::fs::open(parent, Path::new(leaf), &options)
		.map_err(|error| StorageError::io("open relative Windows backup directory", error))
}

fn require_directory_profile(directory: &File) -> Result<(), StorageError> {
	check_directory(directory)?;
	require_case_insensitive(directory)
}

fn validate_directory_leaf(leaf: &OsStr) -> Result<(), StorageError> {
	validate_leaf(leaf)?;
	// The relative opener also rejects normalized stems and COM0/LPT0 as
	// file-not-found. Exclude them before treating that code as absence.
	if let Some(stem) = Path::new(leaf).file_prefix().and_then(OsStr::to_str) {
		let stem = stem.trim_end().to_uppercase();
		if matches!(stem.as_str(), "COM0" | "LPT0") {
			return Err(StorageError::UnsafePath(
				"the directory leaf is a reserved DOS device name",
			));
		}
		validate_leaf(OsStr::new(&stem))?;
	}
	Ok(())
}

fn attach_child(mut parent: DirectoryScope, child: File) -> Result<DirectoryScope, StorageError> {
	let identity = Identity::read(&child)?;
	if parent.identity.volume != identity.volume {
		return Err(StorageError::Conflict);
	}
	parent._ancestors.push(parent.parent);
	Ok(DirectoryScope {
		parent: child,
		_ancestors: parent._ancestors,
		identity,
	})
}

fn open_writable(scope: &DirectoryScope, path: &Path) -> Result<File, StorageError> {
	let parent = scope._ancestors.last().ok_or(StorageError::UnsafePath(
		"the provisioning parent must be below the drive root",
	))?;
	let writable = open_relative_handle(parent, terminal_name(path)?, WRITABLE_PARENT_ACCESS)?;
	require_directory_profile(&writable)?;
	if Identity::read(&writable)? != scope.identity {
		return Err(StorageError::Conflict);
	}
	Ok(writable)
}

fn provision_child(
	parent: DirectoryScope,
	parent_path: &Path,
	leaf: &OsStr,
) -> Result<DirectoryScope, StorageError> {
	let writable_parent = open_writable(&parent, parent_path)?;
	flush(
		&writable_parent,
		"sync Windows backup parent before directory creation",
	)?;
	let security = PrivateStageSecurity::current()?;
	let created = security.create_directory(
		&writable_parent,
		leaf,
		WRITABLE_PARENT_ACCESS | READ_CONTROL,
	)?;
	require_directory_profile(&created)?;
	security.verify(&created)?;
	let created_identity = Identity::read(&created)?;
	flush(&created, "sync newly created Windows backup directory")?;
	flush(
		&writable_parent,
		"sync Windows backup parent after directory creation",
	)?;
	let reopened = open_relative_handle(&parent.parent, leaf, DIRECTORY_ACCESS | READ_CONTROL)?;
	require_directory_profile(&reopened)?;
	security.verify(&reopened)?;
	let scope = attach_child(parent, reopened)?;
	if created_identity != scope.identity {
		return Err(StorageError::Conflict);
	}
	Ok(scope)
}

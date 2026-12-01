//! Synthetic default-directory acceptance; no actual user AppData or bank files.
//!
//! Read-only opens must not create missing app/backups leaves. Prepare may create
//! only those two leaves below the existing qualified base, with private new security.
//! Existing inherited owner/group/DACL remain unchanged. Retained grants pin identity;
//! after drop, replacement requires a newly observed identity rather than old adoption.
//! Unsafe names, missing base, collisions, denied access, reparse and nonzero case
//! profiles fail without copied bank files or privilege/policy changes. Successful
//! native flush qualification is observed; no synthetic flush failure is claimed.

#[path = "tests/files.rs"]
mod files;
#[path = "tests/special_profiles.rs"]
mod special_profiles;

use super::default_backup_directory::{BACKUPS_DIRECTORY, WindowsDefaultBackupDirectory};
use crate::{
	StorageError, WindowsDirectoryIdentity,
	windows::{
		NO_REPARSE_OR_RECALL,
		rename_qualification::{prepare_reduced_fixture, with_reduced_token},
		stage_security::{EffectiveToken, PrivateStageSecurity, SecurityDescriptor},
	},
};
use std::{
	error::Error,
	ffi::{OsString, c_void},
	fmt,
	fs::{self, File, OpenOptions},
	io,
	os::windows::{fs::OpenOptionsExt as _, io::AsRawHandle as _},
	path::{Path, PathBuf},
	ptr::{self, NonNull},
	slice,
};
use windows_sys::Win32::{
	Foundation::{ERROR_SUCCESS, LocalFree},
	Security::{
		Authorization::{
			ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
			SE_FILE_OBJECT, SetSecurityInfo,
		},
		DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
		OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
	},
	Storage::FileSystem::{
		FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
		READ_CONTROL, SYNCHRONIZE, WRITE_DAC,
	},
};

const APP_ID: &str = "org.starbank.synthetic";
const LOWERCASE_BACKUPS: &str = "backups";
const COLLISION: &[u8] = b"unchanged synthetic namespace collision";
const SECURITY_PARTS: u32 =
	OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
const MAX_SECURITY_UNITS: usize = 4_096;

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_default_backup_directory_lifecycle_and_existing_security()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(|| {
		let host = host_path(&root, "FreshAppDataRoot")?;
		let base = host.parent().expect("fixture base");
		assert!(WindowsDefaultBackupDirectory::open_existing(&host)?.is_none());
		assert!(names(base)?.is_empty());
		let grant = WindowsDefaultBackupDirectory::prepare(&host)?;
		let backup = host.join(BACKUPS_DIRECTORY);
		assert_eq!(grant.path(), backup);
		assert_eq!(names(base)?, [OsString::from(APP_ID)]);
		assert_eq!(names(&host)?, [OsString::from(BACKUPS_DIRECTORY)]);
		assert!(names(&backup)?.is_empty());
		private(&host)?;
		private(&backup)?;
		grant.validate()?;
		let original = grant.identity();
		assert_eq!(original, WindowsDirectoryIdentity::read(&backup)?);
		let retired = host.join("RetiredBackups");
		assert!(
			fs::rename(&backup, &retired).is_err(),
			"retained grant must pin its directory"
		);
		grant.validate()?;
		drop(grant);
		fs::rename(&backup, &retired)?;
		let replacement = WindowsDefaultBackupDirectory::prepare(&host)?;
		assert_ne!(replacement.identity(), original);
		assert_eq!(WindowsDirectoryIdentity::read(&retired)?, original);
		assert_eq!(
			WindowsDefaultBackupDirectory::open_existing(&host)?
				.expect("present")
				.identity(),
			replacement.identity()
		);
		drop(replacement);
		let partial = host_path(&root, "PartialAppDataRoot")?;
		fs::create_dir(&partial)?;
		let before = DirectoryState::read(&partial)?;
		assert!(WindowsDefaultBackupDirectory::open_existing(&partial)?.is_none());
		assert_eq!(DirectoryState::read(&partial)?, before);
		let grant = WindowsDefaultBackupDirectory::prepare(&partial)?;
		assert_eq!(WindowsDirectoryIdentity::read(&partial)?, before.identity);
		assert_eq!(security(&partial)?, before.security);
		private(grant.path())?;
		drop(grant);
		for (scenario, stored_name) in [
			("ExistingAppDataRoot", BACKUPS_DIRECTORY),
			("AliasAppDataRoot", LOWERCASE_BACKUPS),
		] {
			let existing = host_path(&root, scenario)?;
			fs::create_dir_all(existing.join(stored_name))?;
			let app_before = DirectoryState::read(&existing)?;
			let backup_before = DirectoryState::read(&existing.join(stored_name))?;
			let observed = WindowsDefaultBackupDirectory::open_existing(&existing)?
				.expect("ordinary existing directory");
			assert_eq!(observed.identity(), backup_before.identity);
			let prepared = WindowsDefaultBackupDirectory::prepare(&existing)?;
			prepared.validate()?;
			assert_eq!(prepared.identity(), observed.identity());
			assert_eq!(DirectoryState::read(&existing)?, app_before);
			assert_eq!(
				DirectoryState::read(&existing.join(stored_name))?,
				backup_before
			);
		}
		eprintln!(
			"Default backup directory: missing reads side-effect free, private fresh/partial leaves, inherited ACL and stored alias preserved, held identity and post-drop replacement verified"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn host_path(root: &Path, scenario: &str) -> io::Result<PathBuf> {
	let base = root.join(scenario);
	fs::create_dir(&base)?;
	Ok(base.join(APP_ID))
}

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_default_backup_directory_refuses_unsafe_and_denied_profiles()
-> Result<(), Box<dyn Error>> {
	use windows_sys::Win32::Storage::FileSystem::{FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY};
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(|| {
		let missing = root.join("MissingBase").join(APP_ID);
		assert!(WindowsDefaultBackupDirectory::open_existing(&missing).is_err());
		assert!(WindowsDefaultBackupDirectory::prepare(&missing).is_err());
		assert!(names(&root)?.is_empty(), "no recursive base creation");
		let relative = Path::new("MissingRelativeBase").join(APP_ID);
		assert!(matches!(
			WindowsDefaultBackupDirectory::prepare(&relative),
			Err(StorageError::UnsafePath(_))
		));
		let inner = root.join("TraversalBase");
		fs::create_dir(&inner)?;
		let mut raw = inner.as_os_str().to_os_string();
		raw.push(r"\..\");
		raw.push(APP_ID);
		let traversal = PathBuf::from(raw);
		assert!(
			traversal
				.components()
				.any(|part| matches!(part, std::path::Component::ParentDir))
		);
		assert!(matches!(
			WindowsDefaultBackupDirectory::prepare(&traversal),
			Err(StorageError::UnsafePath(_))
		));
		for reserved in ["COM0", "LPT0"] {
			assert!(matches!(
				WindowsDefaultBackupDirectory::open_existing(&inner.join(reserved)),
				Err(StorageError::UnsafePath(_))
			));
			assert!(matches!(
				WindowsDefaultBackupDirectory::prepare(&inner.join(reserved)),
				Err(StorageError::UnsafePath(_))
			));
		}
		assert!(names(&inner)?.is_empty());
		assert_eq!(names(&root)?, [OsString::from("TraversalBase")]);
		for app_collision in [true, false] {
			let host = host_path(
				&root,
				if app_collision {
					"AppCollision"
				} else {
					"BackupsCollision"
				},
			)?;
			let collision = if app_collision {
				host.clone()
			} else {
				fs::create_dir(&host)?;
				host.join(BACKUPS_DIRECTORY)
			};
			fs::write(&collision, COLLISION)?;
			let mut permission = ReadonlyCollision::new(&collision)?;
			let observed = WindowsDefaultBackupDirectory::open_existing(&host);
			let prepared = WindowsDefaultBackupDirectory::prepare(&host);
			let bytes = fs::read(&collision);
			let readonly =
				fs::metadata(&collision).map(|metadata| metadata.permissions().readonly());
			// Restore before asserting or propagating captured results; Drop also covers unwinding.
			permission.restore()?;
			assert!(matches!(observed, Err(StorageError::UnsafePath(_))));
			assert!(matches!(prepared, Err(StorageError::UnsafePath(_))));
			assert_eq!(bytes?, COLLISION);
			assert!(readonly?);
		}
		let denied = host_path(&root, "DeniedBase")?;
		let base = denied.parent().expect("base");
		deny_creation(base, FILE_ADD_SUBDIRECTORY)?;
		let before = DirectoryState::read(base)?;
		assert!(WindowsDefaultBackupDirectory::open_existing(&denied)?.is_none());
		let error = WindowsDefaultBackupDirectory::prepare(&denied)
			.expect_err("base creation rights must actually be denied");
		assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
		assert_eq!(DirectoryState::read(base)?, before);
		let denied = host_path(&root, "DeniedBackups")?;
		let backup = denied.join(BACKUPS_DIRECTORY);
		fs::create_dir_all(&backup)?;
		deny_creation(&backup, FILE_ADD_FILE)?;
		let before = DirectoryState::read(&backup)?;
		let readonly = WindowsDefaultBackupDirectory::open_existing(&denied)?
			.expect("read-only lookup must not request file-creation access");
		assert_eq!(readonly.identity(), before.identity);
		readonly.validate()?;
		let error = WindowsDefaultBackupDirectory::prepare(&denied)
			.expect_err("write preparation must observe the actual creation denial");
		assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
		assert_eq!(DirectoryState::read(&backup)?, before);
		assert_eq!(names(&denied)?, [OsString::from(BACKUPS_DIRECTORY)]);
		eprintln!(
			"Default backup directory refusals verified without copied bank files or privilege changes"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn names(path: &Path) -> io::Result<Vec<OsString>> {
	let mut names = fs::read_dir(path)?
		.map(|entry| entry.map(|entry| entry.file_name()))
		.collect::<io::Result<Vec<_>>>()?;
	names.sort();
	Ok(names)
}

struct ReadonlyCollision {
	path: PathBuf,
	original: Option<fs::Permissions>,
}
impl ReadonlyCollision {
	fn new(path: &Path) -> io::Result<Self> {
		let original = fs::metadata(path)?.permissions();
		let mut readonly = original.clone();
		readonly.set_readonly(true);
		let owned = Self {
			path: path.to_owned(),
			original: Some(original),
		};
		fs::set_permissions(path, readonly)?;
		Ok(owned)
	}
	fn restore(&mut self) -> io::Result<()> {
		if let Some(original) = &self.original {
			fs::set_permissions(&self.path, original.clone())?;
			self.original = None;
		}
		Ok(())
	}
}
impl Drop for ReadonlyCollision {
	fn drop(&mut self) {
		if let Err(error) = self.restore() {
			eprintln!("Owned read-only fixture permission cleanup failed: {error}");
		}
	}
}

fn open_directory(path: &Path, access: u32) -> io::Result<File> {
	OpenOptions::new()
		.access_mode(access)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(FILE_FLAG_BACKUP_SEMANTICS | NO_REPARSE_OR_RECALL)
		.open(path)
}

fn private(path: &Path) -> Result<(), Box<dyn Error>> {
	let directory = open_directory(path, READ_CONTROL | FILE_READ_ATTRIBUTES | SYNCHRONIZE)?;
	PrivateStageSecurity::current()?.verify(&directory)?;
	Ok(())
}

#[derive(Debug, PartialEq, Eq)]
struct DirectoryState {
	identity: WindowsDirectoryIdentity,
	security: SecuritySnapshot,
	names: Vec<OsString>,
}
impl DirectoryState {
	fn read(path: &Path) -> Result<Self, Box<dyn Error>> {
		Ok(Self {
			identity: WindowsDirectoryIdentity::read(path)?,
			security: security(path)?,
			names: names(path)?,
		})
	}
}

#[derive(PartialEq, Eq)]
struct SecuritySnapshot(Vec<u16>);
impl fmt::Debug for SecuritySnapshot {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("SecuritySnapshot")
			.field("owner_group_dacl", &"redacted")
			.finish()
	}
}

struct LocalAllocation(NonNull<c_void>);
impl LocalAllocation {
	fn new(value: *mut c_void) -> io::Result<Self> {
		NonNull::new(value)
			.map(Self)
			.ok_or_else(|| io::Error::other("missing native security allocation"))
	}
}
impl Drop for LocalAllocation {
	fn drop(&mut self) {
		// SAFETY: successful security conversion/query APIs transfer LocalFree allocations.
		unsafe { LocalFree(self.0.as_ptr()) };
	}
}

fn security(path: &Path) -> io::Result<SecuritySnapshot> {
	let file = open_directory(path, READ_CONTROL | FILE_READ_ATTRIBUTES | SYNCHRONIZE)?;
	let mut descriptor = ptr::null_mut();
	// SAFETY: live READ_CONTROL handle and writable descriptor slot. No audit SACL requested.
	let status = unsafe {
		GetSecurityInfo(
			file.as_raw_handle(),
			SE_FILE_OBJECT,
			SECURITY_PARTS,
			ptr::null_mut(),
			ptr::null_mut(),
			ptr::null_mut(),
			ptr::null_mut(),
			&mut descriptor,
		)
	};
	if status != ERROR_SUCCESS {
		return Err(io::Error::from_raw_os_error(status.cast_signed()));
	}
	let descriptor = LocalAllocation::new(descriptor)?;
	let (mut text, mut length) = (ptr::null_mut(), 0);
	// SAFETY: the owned descriptor remains live; both output slots are writable.
	let result = unsafe {
		ConvertSecurityDescriptorToStringSecurityDescriptorW(
			descriptor.0.as_ptr(),
			SDDL_REVISION_1,
			SECURITY_PARTS,
			&mut text,
			&mut length,
		)
	};
	if result == 0 {
		return Err(io::Error::last_os_error());
	}
	let text = LocalAllocation::new(text.cast())?;
	let length = usize::try_from(length).map_err(io::Error::other)?;
	if length == 0 || length > MAX_SECURITY_UNITS {
		return Err(io::Error::other("security fixture exceeds its bound"));
	}
	// SAFETY: successful conversion returned this many initialized UTF-16 units including NUL.
	let units = unsafe { slice::from_raw_parts(text.0.as_ptr().cast::<u16>(), length) };
	assert_eq!(units.last(), Some(&0));
	Ok(SecuritySnapshot(units.to_vec()))
}

fn deny_creation(path: &Path, right: u32) -> Result<(), Box<dyn Error>> {
	let user = EffectiveToken::current()?.user()?;
	let descriptor =
		SecurityDescriptor::from_sddl(&format!("D:P(D;;{right:#x};;;WD)(A;;FA;;;{user})"))?;
	let (mut present, mut defaulted, mut dacl) = (0, 0, ptr::null_mut());
	// SAFETY: the descriptor is owned and all output slots are writable.
	let result = unsafe {
		GetSecurityDescriptorDacl(
			descriptor.fixture_ptr(),
			&mut present,
			&mut dacl,
			&mut defaulted,
		)
	};
	if result == 0 {
		return Err(io::Error::last_os_error().into());
	}
	assert_ne!(present, 0);
	assert!(!dacl.is_null());
	let file = open_directory(
		path,
		WRITE_DAC | READ_CONTROL | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
	)?;
	// SAFETY: owned fixture only, WRITE_DAC handle, present DACL remains live; no other fields set.
	let status = unsafe {
		SetSecurityInfo(
			file.as_raw_handle(),
			SE_FILE_OBJECT,
			DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
			ptr::null_mut(),
			ptr::null_mut(),
			dacl,
			ptr::null_mut(),
		)
	};
	if status != ERROR_SUCCESS {
		return Err(io::Error::from_raw_os_error(status.cast_signed()).into());
	}
	Ok(())
}

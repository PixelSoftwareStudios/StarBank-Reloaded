//! Managed directory provisioning probe on an owned local NTFS fixture.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::mem::size_of;
use std::os::windows::{fs::MetadataExt as _, io::AsRawHandle as _};
use std::path::{Path, PathBuf};

use cap_primitives::fs::{OpenOptions, OpenOptionsExt as _};
use windows_sys::{
	Wdk::Storage::FileSystem::{
		FILE_CASE_SENSITIVE_INFORMATION, FileCaseSensitiveInformation, NtSetInformationFile,
	},
	Win32::{
		Foundation::STATUS_SUCCESS,
		Storage::FileSystem::{
			FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
			FILE_CASE_SENSITIVE_INFO, FILE_DELETE_CHILD, FILE_FLAG_BACKUP_SEMANTICS,
			FILE_LIST_DIRECTORY, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES,
			FileCaseSensitiveInfo, READ_CONTROL,
		},
		System::IO::IO_STATUS_BLOCK,
	},
};

use super::{
	DIRECTORY_ACCESS, DirectoryScope, Identity, NO_REPARSE_OR_RECALL, check_directory, query,
	read_directory,
	rename_qualification::{prepare_reduced_fixture, with_reduced_token},
	stage_security::{
		EffectiveToken, PrivateStageSecurity, RelativeKind, SecurityDescriptor, create_relative,
	},
	terminal_name,
};
use crate::StorageError;

const APP_DATA: &str = "AppData";
const APP_DATA_ALIAS: &str = "appdata";
const APP: &str = "StarBank";
const BACKUPS: &str = "Backups";
const OTHER: &str = "Other";
const RETIRED: &str = "Retired";
const SENTINEL: &str = "Sentinel.txt";
const SENTINEL_BYTES: &[u8] = b"unchanged fixture";
const CASE_SENSITIVE_FLAG: u32 = 1; // Windows SDK FILE_CS_FLAG_CASE_SENSITIVE_DIR.

#[derive(Clone, Copy)]
enum DefaultChild {
	AppData,
	App,
	Backups,
}

impl DefaultChild {
	fn path(self, fixture: &Path) -> PathBuf {
		match self {
			Self::AppData => fixture.join(APP_DATA),
			Self::App => fixture.join(APP_DATA).join(APP),
			Self::Backups => fixture.join(APP_DATA).join(APP).join(BACKUPS),
		}
	}
}

struct HeldDirectory {
	path: PathBuf,
	scope: DirectoryScope,
}

impl HeldDirectory {
	fn open(path: &Path) -> Result<Self, StorageError> {
		let scope = DirectoryScope::open_parent(path)?;
		require_profile(&scope.parent)?;
		Ok(Self {
			path: path.to_owned(),
			scope,
		})
	}

	fn open_expected(path: &Path, identity: Identity) -> Result<Self, StorageError> {
		let held = Self::open(path)?;
		if held.scope.identity != identity {
			return Err(StorageError::Conflict);
		}
		Ok(held)
	}

	fn open_writable(&self) -> Result<File, StorageError> {
		Self::open_expected(&self.path, self.scope.identity)?;
		let parent = self
			.scope
			._ancestors
			.last()
			.ok_or(StorageError::UnsafePath(
				"the provisioning parent must be below the drive root",
			))?;
		let leaf = terminal_name(&self.path)?;
		let writable = open_child(
			parent,
			leaf,
			DIRECTORY_ACCESS | FILE_ADD_SUBDIRECTORY | READ_CONTROL,
		)?;
		if Identity::read(&writable)? != self.scope.identity {
			return Err(StorageError::Conflict);
		}
		Ok(writable)
	}

	fn names(&self) -> Result<Vec<OsString>, StorageError> {
		let mut names = read_directory::entries(&self.scope, &self.path)?
			.map(|entry| {
				entry.map(|path| path.file_name().expect("directory entry leaf").to_owned())
			})
			.collect::<Result<Vec<_>, _>>()?;
		names.sort_unstable();
		Ok(names)
	}
}

struct OwnerSecurity {
	descriptor: SecurityDescriptor,
	verifier: PrivateStageSecurity,
}

impl OwnerSecurity {
	fn current() -> Result<Self, StorageError> {
		let token = EffectiveToken::current()?;
		let user = token.user()?;
		let group = token.primary_group()?;
		let descriptor =
			SecurityDescriptor::from_sddl(&format!("O:{user}G:{group}D:P(A;;FA;;;{user})"))?;
		Ok(Self {
			descriptor,
			verifier: PrivateStageSecurity::current()?,
		})
	}

	fn verify(&self, file: &File) -> Result<Identity, StorageError> {
		require_profile(file)?;
		self.verifier.verify(file)?;
		Identity::read(file)
	}
}

fn require_profile(directory: &File) -> Result<(), StorageError> {
	check_directory(directory)?;
	// SAFETY: this information class initializes the matching Windows SDK structure.
	let case = unsafe { query::<FILE_CASE_SENSITIVE_INFO>(directory, FileCaseSensitiveInfo) }?;
	if case.Flags != 0 {
		return Err(StorageError::Unsupported(
			"expected case-insensitive local NTFS",
		));
	}
	Ok(())
}

fn open_child(parent: &File, leaf: &OsStr, access: u32) -> Result<File, StorageError> {
	let mut options = OpenOptions::new();
	options
		.access_mode(access)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(FILE_FLAG_BACKUP_SEMANTICS | NO_REPARSE_OR_RECALL);
	let child = cap_primitives::fs::open(parent, Path::new(leaf), &options)
		.map_err(|error| StorageError::io("open held NTFS directory child", error))?;
	require_profile(&child)?;
	Ok(child)
}

fn provision(
	fixture: &HeldDirectory,
	parent: &HeldDirectory,
	child: DefaultChild,
	requested: &Path,
	security: &OwnerSecurity,
) -> Result<HeldDirectory, StorageError> {
	let expected = child.path(&fixture.path);
	if requested.as_os_str() != expected.as_os_str() || expected.parent() != Some(&parent.path) {
		return Err(StorageError::UnsafePath(
			"expected the fixed default backup directory child",
		));
	}
	HeldDirectory::open_expected(&fixture.path, fixture.scope.identity)?;
	let leaf = terminal_name(requested)?;
	let writable = parent.open_writable()?;
	if parent.path != fixture.path {
		security.verify(&writable)?;
	}
	let access = DIRECTORY_ACCESS | FILE_LIST_DIRECTORY | READ_CONTROL;
	let created = create_relative(
		&writable,
		leaf,
		access,
		RelativeKind::NoReparseDirectory,
		Some(&security.descriptor),
	)?;
	let identity = security.verify(&created)?;
	if identity.volume != fixture.scope.identity.volume {
		return Err(StorageError::Conflict);
	}
	let reopened = open_child(&parent.scope.parent, leaf, access)?;
	if security.verify(&reopened)? != identity {
		return Err(StorageError::Conflict);
	}
	HeldDirectory::open_expected(requested, identity)
}

fn assert_case_collision(
	fixture: &HeldDirectory,
	security: &OwnerSecurity,
) -> Result<(), Box<dyn std::error::Error>> {
	let leaf = OsStr::new(APP_DATA_ALIAS);
	let writable = fixture.open_writable()?;
	let access = DIRECTORY_ACCESS | READ_CONTROL;
	let seed = create_relative(
		&writable,
		leaf,
		access,
		RelativeKind::NoReparseDirectory,
		Some(&security.descriptor),
	)?;
	let identity = security.verify(&seed)?;
	let alias = fixture.path.join(leaf);
	let sentinel = alias.join(SENTINEL);
	fs::write(&sentinel, SENTINEL_BYTES)?;
	let child = DefaultChild::AppData;
	let canonical = child.path(&fixture.path);
	let collision = provision(fixture, fixture, child, &canonical, security);
	assert!(matches!(collision, Err(error) if error.kind() == io::ErrorKind::AlreadyExists));
	let reopened = open_child(&fixture.scope.parent, leaf, access)?;
	assert_eq!(
		security.verify(&reopened)?,
		identity,
		"case collision changed the occupied directory"
	);
	assert_eq!(fixture.names()?, [OsString::from(APP_DATA_ALIAS)]);
	assert_eq!(fs::read(&sentinel)?, SENTINEL_BYTES);
	drop((seed, reopened));
	fs::remove_file(sentinel)?;
	fs::remove_dir(alias)?;
	Ok(())
}

#[test]
#[ignore = "requires native Windows and a fixture on local NTFS"]
fn local_ntfs_reduced_default_backup_directory_provisioning()
-> Result<(), Box<dyn std::error::Error>> {
	let temporary = tempfile::TempDir::new()?;
	let root = prepare_reduced_fixture(&temporary)?;
	let fixture_identity = HeldDirectory::open(&root)?.scope.identity;
	with_reduced_token(move || {
		let fixture = HeldDirectory::open_expected(&root, fixture_identity)?;
		let security = OwnerSecurity::current()?;
		let app_data_path = DefaultChild::AppData.path(&root);
		assert!(fixture.names()?.is_empty(), "start with a fresh fixture");
		for invalid in [
			root.join(OTHER),
			root.join(OTHER).join("..").join(APP_DATA),
			root.join(APP_DATA_ALIAS),
		] {
			assert!(matches!(
				provision(
					&fixture,
					&fixture,
					DefaultChild::AppData,
					&invalid,
					&security
				),
				Err(StorageError::UnsafePath(_)),
			));
		}
		assert!(
			fixture.names()?.is_empty(),
			"refused paths must create no directory"
		);
		assert_case_collision(&fixture, &security)?;
		assert!(
			fixture.names()?.is_empty(),
			"case collision fixture must be cleaned up"
		);
		let app_data = provision(
			&fixture,
			&fixture,
			DefaultChild::AppData,
			&app_data_path,
			&security,
		)?;
		let app_path = DefaultChild::App.path(&root);
		let app = provision(&fixture, &app_data, DefaultChild::App, &app_path, &security)?;
		let backups_path = DefaultChild::Backups.path(&root);
		assert!(matches!(
			provision(
				&fixture,
				&app_data,
				DefaultChild::Backups,
				&backups_path,
				&security
			),
			Err(StorageError::UnsafePath(_)),
		));
		assert!(
			app.names()?.is_empty(),
			"the incorrect held parent must create no directory"
		);
		let backups = provision(
			&fixture,
			&app,
			DefaultChild::Backups,
			&backups_path,
			&security,
		)?;
		let backup_identity = backups.scope.identity;
		let file = backups_path.join(SENTINEL);
		fs::write(&file, SENTINEL_BYTES)?;
		let collision = provision(
			&fixture,
			&app,
			DefaultChild::Backups,
			&backups_path,
			&security,
		);
		assert!(matches!(collision, Err(error) if error.kind() == io::ErrorKind::AlreadyExists));
		let reopened = open_child(
			&app.scope.parent,
			OsStr::new(BACKUPS),
			DIRECTORY_ACCESS | READ_CONTROL,
		)?;
		assert_eq!(
			security.verify(&reopened)?,
			backup_identity,
			"collision must preserve directory identity and security"
		);
		assert_eq!(fs::read(&file)?, SENTINEL_BYTES);
		assert_eq!(fixture.names()?, [OsString::from(APP_DATA)]);
		assert_eq!(app_data.names()?, [OsString::from(APP)]);
		assert_eq!(app.names()?, [OsString::from(BACKUPS)]);
		assert_eq!(backups.names()?, [OsString::from(SENTINEL)]);

		let retired = root.join(RETIRED);
		let app_data_identity = app_data.scope.identity;
		assert!(
			fs::rename(&app_data_path, &retired).is_err(),
			"held scope must prevent ancestor rename"
		);
		HeldDirectory::open_expected(&app_data_path, app_data_identity)?;
		drop((reopened, backups, app, app_data));
		fs::rename(&app_data_path, &retired)?;
		let replacement = provision(
			&fixture,
			&fixture,
			DefaultChild::AppData,
			&app_data_path,
			&security,
		)?;
		assert_ne!(replacement.scope.identity, app_data_identity);
		assert!(matches!(
			HeldDirectory::open_expected(&app_data_path, app_data_identity),
			Err(StorageError::Conflict)
		));
		assert!(
			replacement.names()?.is_empty(),
			"retired authority must create no entry in its replacement"
		);
		assert_eq!(
			fixture.names()?,
			[OsString::from(APP_DATA), OsString::from(RETIRED)]
		);
		assert_eq!(
			fs::read(retired.join(APP).join(BACKUPS).join(SENTINEL))?,
			SENTINEL_BYTES
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

#[test]
#[ignore = "requires native local NTFS and existing permission to create a directory symbolic link"]
fn local_ntfs_default_backup_directory_refuses_reparse_seed()
-> Result<(), Box<dyn std::error::Error>> {
	let temporary = tempfile::TempDir::new()?;
	let root = prepare_reduced_fixture(&temporary)?;
	let target = root.join(OTHER);
	fs::create_dir(&target)?;
	fs::write(target.join(SENTINEL), SENTINEL_BYTES)?;
	let link = DefaultChild::AppData.path(&root);
	std::os::windows::fs::symlink_dir(&target, &link)?;
	assert_ne!(
		fs::symlink_metadata(&link)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT,
		0
	);
	with_reduced_token(|| {
		let fixture = HeldDirectory::open(&root)?;
		let security = OwnerSecurity::current()?;
		let refusal = provision(&fixture, &fixture, DefaultChild::AppData, &link, &security)
			.err()
			.expect("an occupied reparse leaf must be refused");
		eprintln!("Occupied reparse leaf refused: {refusal}");
		let refusal = HeldDirectory::open(&link)
			.err()
			.expect("a reparse parent must be refused");
		eprintln!("Reparse parent refused: {refusal}");
		assert_eq!(
			HeldDirectory::open(&target)?.names()?,
			[OsString::from(SENTINEL)]
		);
		assert_eq!(fs::read(target.join(SENTINEL))?, SENTINEL_BYTES);
		Ok(())
	})?;
	fs::remove_dir(&link)?;
	let missing = root.join(RETIRED);
	std::os::windows::fs::symlink_dir(&missing, &link)?;
	assert_ne!(
		fs::symlink_metadata(&link)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT,
		0
	);
	with_reduced_token(|| {
		let fixture = HeldDirectory::open(&root)?;
		let security = OwnerSecurity::current()?;
		let refusal = provision(&fixture, &fixture, DefaultChild::AppData, &link, &security)
			.err()
			.expect("a dangling reparse leaf must be refused");
		eprintln!("Dangling reparse leaf refused: {refusal}");
		assert!(
			matches!(fs::symlink_metadata(&missing), Err(error) if error.kind() == io::ErrorKind::NotFound),
			"a dangling reparse leaf must never create at its target"
		);
		assert_eq!(
			fixture.names()?,
			[OsString::from(APP_DATA), OsString::from(OTHER)]
		);
		Ok(())
	})?;
	fs::remove_dir(&link)?;
	temporary.close()?;
	Ok(())
}

#[test]
#[ignore = "requires native local NTFS with existing permission to set directory case sensitivity"]
fn local_ntfs_default_backup_directory_refuses_case_sensitive_seed()
-> Result<(), Box<dyn std::error::Error>> {
	let temporary = tempfile::TempDir::new()?;
	let root = prepare_reduced_fixture(&temporary)?;
	let path = DefaultChild::AppData.path(&root);
	fs::create_dir(&path)?;
	{
		let fixture = HeldDirectory::open(&root)?;
		let access = DIRECTORY_ACCESS
			| FILE_WRITE_ATTRIBUTES
			| FILE_ADD_FILE
			| FILE_ADD_SUBDIRECTORY
			| FILE_DELETE_CHILD;
		let directory = open_child(&fixture.scope.parent, OsStr::new(APP_DATA), access)?;
		let input = FILE_CASE_SENSITIVE_INFORMATION {
			Flags: CASE_SENSITIVE_FLAG,
		};
		let mut completion = IO_STATUS_BLOCK::default();
		let bytes = u32::try_from(size_of::<FILE_CASE_SENSITIVE_INFORMATION>())?;
		// SAFETY: the synchronous directory handle and matching SDK input and completion
		// structures remain live for this call on the owned, empty fixture directory.
		let status = unsafe {
			NtSetInformationFile(
				directory.as_raw_handle(),
				&mut completion,
				(&raw const input).cast(),
				bytes,
				FileCaseSensitiveInformation,
			)
		};
		assert_eq!(
			status, STATUS_SUCCESS,
			"fixture must actually enable NTFS directory case sensitivity, NTSTATUS {status:#010x}"
		);
	}
	with_reduced_token(|| {
		let case_sensitive = DirectoryScope::open_parent(&path)?;
		// SAFETY: this information class initializes the matching Windows SDK structure.
		let case = unsafe {
			query::<FILE_CASE_SENSITIVE_INFO>(&case_sensitive.parent, FileCaseSensitiveInfo)
		}?;
		assert_eq!(
			case.Flags, CASE_SENSITIVE_FLAG,
			"the reduced actor must observe the real nonzero NTFS flag"
		);
		assert!(matches!(
			HeldDirectory::open(&path),
			Err(StorageError::Unsupported(_))
		));
		assert!(
			read_directory::entries(&case_sensitive, &path)?
				.next()
				.is_none()
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

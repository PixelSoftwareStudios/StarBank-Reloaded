//! Optional NTFS refusal probes with host-dependent setup permissions.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::mem::size_of;
use std::os::windows::{fs::MetadataExt as _, io::AsRawHandle as _};

use windows_sys::{
	Wdk::Storage::FileSystem::{
		FILE_CASE_SENSITIVE_INFORMATION, FileCaseSensitiveInformation, NtSetInformationFile,
	},
	Win32::{
		Foundation::STATUS_SUCCESS,
		Storage::FileSystem::{
			FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
			FILE_CASE_SENSITIVE_INFO, FILE_DELETE_CHILD, FILE_WRITE_ATTRIBUTES,
			FileCaseSensitiveInfo,
		},
		System::IO::IO_STATUS_BLOCK,
	},
};

use super::{
	APP_DATA, DIRECTORY_ACCESS, DefaultChild, DirectoryScope, HeldDirectory, OTHER, OwnerSecurity,
	RETIRED, SENTINEL, SENTINEL_BYTES, StorageError, open_child, prepare_reduced_fixture,
	provision, query, read_directory, with_reduced_token,
};

const CASE_SENSITIVE_FLAG: u32 = 1; // Windows SDK FILE_CS_FLAG_CASE_SENSITIVE_DIR.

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

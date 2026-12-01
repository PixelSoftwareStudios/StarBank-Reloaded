//! Host-dependent setup; all actual default-directory API calls use the reduced token.
use super::{
	APP_ID, BACKUPS_DIRECTORY, WindowsDefaultBackupDirectory, host_path, names, open_directory,
	prepare_reduced_fixture, with_reduced_token,
};
use std::{error::Error, fs, io, mem::size_of, os::windows::io::AsRawHandle as _, ptr};
use windows_sys::{
	Wdk::Storage::FileSystem::{
		FILE_CASE_SENSITIVE_INFORMATION, FileCaseSensitiveInformation, NtSetInformationFile,
	},
	Win32::{
		Foundation::{STATUS_PENDING, STATUS_SUCCESS},
		Storage::FileSystem::{
			FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_CASE_SENSITIVE_INFO, FILE_DELETE_CHILD,
			FILE_READ_ATTRIBUTES, FILE_WRITE_ATTRIBUTES, FileCaseSensitiveInfo, SYNCHRONIZE,
		},
		System::IO::IO_STATUS_BLOCK,
	},
};

const SENTINEL: &str = "Namespace.fixture";
const SENTINEL_BYTES: &[u8] = b"unchanged synthetic redirect target";
const CASE_SENSITIVE_FLAG: u32 = 1; // Windows FILE_CS_FLAG_CASE_SENSITIVE_DIR.

#[test]
#[ignore = "requires native NTFS and existing directory symlink/case-profile setup permissions"]
fn local_ntfs_default_backup_directory_refuses_reparse_and_case_profiles()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	let target = root.join("Target");
	fs::create_dir(&target)?;
	fs::write(target.join(SENTINEL), SENTINEL_BYTES)?;
	let host = host_path(&root, "ReparseAppDataRoot")?;
	std::os::windows::fs::symlink_dir(&target, &host)?;
	with_reduced_token(|| {
		assert!(WindowsDefaultBackupDirectory::open_existing(&host).is_err());
		assert!(WindowsDefaultBackupDirectory::prepare(&host).is_err());
		assert_eq!(names(&target)?, [std::ffi::OsString::from(SENTINEL)]);
		assert_eq!(fs::read(target.join(SENTINEL))?, SENTINEL_BYTES);
		Ok(())
	})?;
	fs::remove_dir(&host)?;
	let missing = root.join("MissingRedirectTarget");
	std::os::windows::fs::symlink_dir(&missing, &host)?;
	with_reduced_token(|| {
		assert!(WindowsDefaultBackupDirectory::open_existing(&host).is_err());
		assert!(WindowsDefaultBackupDirectory::prepare(&host).is_err());
		assert!(
			matches!(fs::symlink_metadata(&missing), Err(error) if error.kind() == io::ErrorKind::NotFound)
		);
		Ok(())
	})?;
	fs::remove_dir(&host)?;
	fs::create_dir(&host)?;
	let backup = host.join(BACKUPS_DIRECTORY);
	std::os::windows::fs::symlink_dir(&target, &backup)?;
	with_reduced_token(|| {
		assert!(WindowsDefaultBackupDirectory::open_existing(&host).is_err());
		assert!(WindowsDefaultBackupDirectory::prepare(&host).is_err());
		assert_eq!(names(&target)?, [std::ffi::OsString::from(SENTINEL)]);
		Ok(())
	})?;
	fs::remove_dir(&backup)?;
	qualify_case_profile(&root)?;
	temporary.close()?;
	Ok(())
}

fn qualify_case_profile(root: &std::path::Path) -> Result<(), Box<dyn Error>> {
	let host = host_path(root, "CaseAppDataRoot")?;
	let base = host.parent().expect("case base");
	let directory = open_directory(
		base,
		FILE_READ_ATTRIBUTES
			| FILE_WRITE_ATTRIBUTES
			| FILE_ADD_FILE
			| FILE_ADD_SUBDIRECTORY
			| FILE_DELETE_CHILD
			| SYNCHRONIZE,
	)?;
	let input = FILE_CASE_SENSITIVE_INFORMATION {
		Flags: CASE_SENSITIVE_FLAG,
	};
	let mut completion = IO_STATUS_BLOCK::default();
	// SAFETY: std opened this owned empty directory synchronously; matching SDK input
	// and IOSB remain live. No privilege is enabled by this fixture setup.
	let status = unsafe {
		NtSetInformationFile(
			directory.as_raw_handle(),
			&mut completion,
			ptr::from_ref(&input).cast(),
			u32::try_from(size_of::<FILE_CASE_SENSITIVE_INFORMATION>())?,
			FileCaseSensitiveInformation,
		)
	};
	if status == STATUS_PENDING {
		std::process::abort();
	}
	assert_eq!(
		status, STATUS_SUCCESS,
		"case profile setup must actually succeed"
	);
	drop(directory);
	with_reduced_token(|| {
		let directory = open_directory(base, FILE_READ_ATTRIBUTES | SYNCHRONIZE)?;
		// SAFETY: the query class writes the matching initialized SDK structure.
		let case = unsafe {
			crate::windows::query::<FILE_CASE_SENSITIVE_INFO>(&directory, FileCaseSensitiveInfo)
		}?;
		assert_eq!(case.Flags, CASE_SENSITIVE_FLAG);
		assert!(WindowsDefaultBackupDirectory::open_existing(&host).is_err());
		assert!(WindowsDefaultBackupDirectory::prepare(&host).is_err());
		assert!(names(base)?.is_empty());
		assert!(!base.join(APP_ID).exists());
		Ok(())
	})?;
	Ok(())
}

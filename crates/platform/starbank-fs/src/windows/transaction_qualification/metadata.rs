//! Rich metadata feasibility on owned NTFS files, under the verified reduced token.
//!
//! Acceptance: seed two binary EAs, a protected mixed-ACE DACL and three named data
//! streams; clear ARCHIVE and set HIDDEN/SYSTEM/NOT_CONTENT_INDEXED plus a distinct
//! creation time only after setup writes. Capture the actual baseline after setup.
//! A checked same-file TxF commit changes only the unnamed bytes, preserves owner,
//! group, DACL/control, EAs, ADS and creation time, and records ARCHIVE/write-time
//! effects separately. A partial transactional write followed by rollback restores
//! the original bytes and captured metadata. Never restore metadata to force a pass.
//! This does not qualify audit SACLs, privileges, concurrent metadata actors, EFS,
//! arbitrary NTFS metadata, process termination or physical power-loss durability.

mod admission;
mod ea;
mod prewrite;
pub(super) mod security;
mod streams;

pub(super) use streams::{
	BINARY_MARKER_BYTE, BINARY_STREAM_BYTES, BINARY_STREAM_SUFFIX, BinaryStreamExpectation,
};

use super::{
	AFTER, BANK_NAME, BEFORE, DirectoryScope, FileSnapshot, Identity, NO_REPARSE_OR_RECALL,
	PARTIAL, TxTarget, assert_same_object, handle, prepare_reduced_fixture, seek_start,
	with_reduced_token,
};
use cap_primitives::fs::{OpenOptions as RelativeOpenOptions, OpenOptionsExt as _};
use std::{
	error::Error,
	fs::{self, File},
	io::{self, Seek as _, Write},
	os::windows::io::AsRawHandle as _,
	path::Path,
};
use windows_sys::Win32::{
	Foundation::{ERROR_SHARING_VIOLATION, GENERIC_READ, GENERIC_WRITE},
	Storage::FileSystem::{
		FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
		FILE_ATTRIBUTE_SYSTEM, FILE_BASIC_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
		FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, FileBasicInfo, SYNCHRONIZE,
		SetFileInformationByHandle, WRITE_DAC,
	},
};

const SEEDED_ATTRIBUTES: u32 =
	FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED;
const FILETIME_TICKS_PER_SECOND: i64 = 10_000_000;
const WINDOWS_TO_UNIX_EPOCH_SECONDS: i64 = 11_644_473_600;
// Distinct 2000/2001/2002 UTC sentinels distinguish preservation from actual write effects.
const CREATION_UNIX_SECONDS: i64 = 946_684_800;
const WRITE_UNIX_SECONDS: i64 = 978_307_200;
const CHANGE_UNIX_SECONDS: i64 = 1_009_843_200;
const CREATION_SENTINEL: i64 =
	(WINDOWS_TO_UNIX_EPOCH_SECONDS + CREATION_UNIX_SECONDS) * FILETIME_TICKS_PER_SECOND;
const WRITE_SENTINEL: i64 =
	(WINDOWS_TO_UNIX_EPOCH_SECONDS + WRITE_UNIX_SECONDS) * FILETIME_TICKS_PER_SECOND;
const CHANGE_SENTINEL: i64 =
	(WINDOWS_TO_UNIX_EPOCH_SECONDS + CHANGE_UNIX_SECONDS) * FILETIME_TICKS_PER_SECOND;

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_transactional_rich_metadata_commit_and_rollback() -> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let fixture = Fixture::seed(&root, "metadata-commit")?;
		qualify_commit(&fixture)?;
		let fixture = Fixture::seed(&root, "metadata-rollback")?;
		qualify_rollback(&fixture)?;
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

pub(super) struct Fixture {
	pub(super) target: TxTarget,
	pub(super) opening: FileSnapshot,
	pub(super) metadata: MetadataSnapshot,
}

impl Fixture {
	pub(super) fn seed(root: &Path, scenario: &str) -> Result<Self, Box<dyn Error>> {
		let directory = root.join(scenario);
		fs::create_dir(&directory)?;
		let path = directory.join(BANK_NAME);
		let setup_scope = DirectoryScope::open(&path)?;
		let mut options = RelativeOpenOptions::new();
		options
			.write(true)
			.create_new(true)
			.access_mode(GENERIC_READ | GENERIC_WRITE | WRITE_DAC)
			.share_mode(FILE_SHARE_READ)
			.custom_flags(NO_REPARSE_OR_RECALL);
		let mut setup =
			cap_primitives::fs::open(&setup_scope.parent, Path::new(BANK_NAME), &options)?;
		setup.write_all(BEFORE)?;
		ea::seed(&setup)?;
		security::seed(&setup)?;
		streams::seed(&setup)?;
		setup.sync_all()?;
		let seeded_identity = Identity::read(&setup)?;
		drop(setup);
		let target = TxTarget::open(&path)?;
		assert_eq!(target.scope.identity, setup_scope.identity);
		assert_eq!(Identity::read(&target.bridge)?, seeded_identity);
		seed_basic_metadata(&target)?;
		let opening = target.snapshot(&target.bridge)?;
		assert_eq!(opening.bytes(), BEFORE);
		let metadata = MetadataSnapshot::read(&target.bridge)?;
		assert_eq!(metadata.basic.attributes, SEEDED_ATTRIBUTES);
		assert_eq!(metadata.basic.created, CREATION_SENTINEL);
		assert_eq!(metadata.basic.modified, WRITE_SENTINEL);
		assert_eq!(metadata.basic.changed, CHANGE_SENTINEL);
		Ok(Self {
			target,
			opening,
			metadata,
		})
	}
}

#[derive(Debug, Eq, PartialEq)]
struct BasicSnapshot {
	attributes: u32,
	created: i64,
	modified: i64,
	changed: i64,
}

impl BasicSnapshot {
	fn read(file: &File) -> io::Result<Self> {
		// SAFETY: FileBasicInfo writes the matching initialized SDK integer structure.
		let basic = unsafe { crate::windows::query::<FILE_BASIC_INFO>(file, FileBasicInfo) }
			.map_err(io::Error::other)?;
		Ok(Self {
			attributes: basic.FileAttributes,
			created: basic.CreationTime,
			modified: basic.LastWriteTime,
			changed: basic.ChangeTime,
		})
	}
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct MetadataSnapshot {
	basic: BasicSnapshot,
	ea: ea::EaSnapshot,
	security: security::SecuritySnapshot,
	streams: streams::StreamSnapshot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BasicMarker {
	pub(super) created: i64,
	pub(super) attributes: u32,
}

/// Whether the active ordinary view permitted exact named-stream verification.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum StreamObservation {
	Verified,
	SharingUnavailable,
}

impl MetadataSnapshot {
	/// Compares one explicit binary-stream marker while every other selected field is preserved.
	pub(super) fn require_binary_marker(&self, current: &Self) -> io::Result<()> {
		if current.ea != self.ea
			|| current.security != self.security
			|| current.streams != self.streams.with_binary_marker()?
			|| current.basic.created != self.basic.created
			|| current.basic.attributes & !FILE_ATTRIBUTE_ARCHIVE
				!= self.basic.attributes & !FILE_ATTRIBUTE_ARCHIVE
		{
			return Err(io::Error::other(
				"binary stream marker or unaffected selected metadata differs",
			));
		}
		Ok(())
	}

	pub(super) fn security(&self) -> &security::SecuritySnapshot {
		&self.security
	}

	/// Observes an explicit external DACL marker without treating it as unchanged security.
	pub(super) fn require_with_security(
		&self,
		current: &Self,
		expected_security: &security::SecuritySnapshot,
	) -> io::Result<()> {
		if current.ea != self.ea
			|| &current.security != expected_security
			|| current.streams != self.streams
			|| current.basic.created != self.basic.created
			|| current.basic.attributes & !FILE_ATTRIBUTE_ARCHIVE
				!= self.basic.attributes & !FILE_ATTRIBUTE_ARCHIVE
		{
			return Err(io::Error::other(
				"selected metadata differs from explicit security observation",
			));
		}
		Ok(())
	}

	pub(super) fn basic_marker(&self) -> BasicMarker {
		BasicMarker {
			created: self.basic.created,
			attributes: self.basic.attributes,
		}
	}

	/// Compare only the supported invariant metadata; write/change times vary by operation.
	pub(super) fn require_preserved(
		&self,
		current: &Self,
		expected: BasicMarker,
	) -> io::Result<()> {
		if current.ea != self.ea
			|| current.security != self.security
			|| current.streams != self.streams
			|| current.basic.created != expected.created
			|| current.basic.attributes & !FILE_ATTRIBUTE_ARCHIVE
				!= expected.attributes & !FILE_ATTRIBUTE_ARCHIVE
		{
			return Err(io::Error::other(
				"supported fixture metadata was not preserved",
			));
		}
		Ok(())
	}

	/// Checks stable held-handle metadata while an independent transaction is active.
	/// Native named-stream observation returned sharing violation with the writer closed
	/// but its transaction active. Only that actual error is recorded as unavailable;
	/// it supplies no stream-content proof. Full postcommit stream verification is required.
	pub(super) fn require_active_view(
		&self,
		file: &File,
		expected: BasicMarker,
	) -> io::Result<StreamObservation> {
		let basic = observed("active basic metadata", BasicSnapshot::read(file))?;
		let ea = observed("active extended attributes", ea::read(file))?;
		let security = observed("active owner/group/DACL", security::read(file))?;
		if basic.created != expected.created
			|| basic.attributes != expected.attributes
			|| ea != self.ea
			|| security != self.security
		{
			return Err(io::Error::other(
				"active supported metadata differs from its expected state",
			));
		}
		let stream_observation = match streams::read(file) {
			Ok(streams) if streams == self.streams => StreamObservation::Verified,
			Ok(_) => {
				return Err(io::Error::other(
					"active named streams differ from baseline",
				));
			}
			Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION.cast_signed()) => {
				StreamObservation::SharingUnavailable
			}
			Err(error) => return observed("active named streams", Err(error)),
		};
		let ea_after = observed("active extended attributes recheck", ea::read(file))?;
		let security_after = observed("active owner/group/DACL recheck", security::read(file))?;
		let basic_after = observed("active basic metadata recheck", BasicSnapshot::read(file))?;
		if ea_after != ea || security_after != security || basic_after != basic {
			return Err(io::Error::other(
				"active metadata changed during observation",
			));
		}
		Ok(stream_observation)
	}

	pub(super) fn read(file: &File) -> io::Result<Self> {
		Self::read_with_binary_marker(file, BinaryStreamExpectation::Original)
	}

	pub(super) fn read_with_binary_marker(
		file: &File,
		binary: BinaryStreamExpectation,
	) -> io::Result<Self> {
		let basic = observed("basic metadata", BasicSnapshot::read(file))?;
		let snapshot = Self {
			basic,
			ea: observed("extended attributes", ea::read(file))?,
			security: observed("owner/group/DACL", security::read(file))?,
			streams: observed(
				"named streams",
				streams::read_with_binary_marker(file, binary),
			)?,
		};
		if observed("basic metadata recheck", BasicSnapshot::read(file))? != snapshot.basic {
			return Err(io::Error::other(
				"rich fixture basic metadata changed during observation",
			));
		}
		Ok(snapshot)
	}
}

fn observed<T>(field: &'static str, result: io::Result<T>) -> io::Result<T> {
	result.map_err(|error| {
		io::Error::new(
			error.kind(),
			format!("rich fixture {field} observation: {error}"),
		)
	})
}

fn seed_basic_metadata(target: &TxTarget) -> io::Result<()> {
	let mut options = RelativeOpenOptions::new();
	options
		.access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES | SYNCHRONIZE)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(NO_REPARSE_OR_RECALL);
	let file = cap_primitives::fs::open(&target.scope.parent, Path::new(&target.leaf), &options)?;
	assert_eq!(
		Identity::read(&file).map_err(io::Error::other)?,
		Identity::read(&target.bridge).map_err(io::Error::other)?
	);
	let basic = FILE_BASIC_INFO {
		CreationTime: CREATION_SENTINEL,
		LastAccessTime: 0,
		LastWriteTime: WRITE_SENTINEL,
		ChangeTime: CHANGE_SENTINEL,
		FileAttributes: SEEDED_ATTRIBUTES,
	};
	let length = u32::try_from(size_of::<FILE_BASIC_INFO>()).map_err(io::Error::other)?;
	// SAFETY: the held source has FILE_WRITE_ATTRIBUTES. The pointer and size describe
	// the initialized SDK structure; zero LastAccessTime leaves that field unchanged.
	let result = unsafe {
		SetFileInformationByHandle(
			file.as_raw_handle(),
			FileBasicInfo,
			(&raw const basic).cast(),
			length,
		)
	};
	if result == 0 {
		return Err(io::Error::last_os_error());
	}
	// No data writer remains to re-mark ARCHIVE on cleanup. This metadata-only handle
	// is closed before the observed baseline; no metadata-durability claim is made.
	drop(file);
	Ok(())
}

#[derive(Debug)]
enum ArchiveTransition {
	RemainedClear,
	MarkedForArchive,
}

fn qualify_commit(fixture: &Fixture) -> Result<(), Box<dyn Error>> {
	let target = &fixture.target;
	let transaction = handle::Transaction::begin()?;
	let mut writer = target.checked_writer(&transaction, fixture.opening.fingerprint())?;
	seek_start(&writer)?;
	writer.write_all(AFTER)?;
	assert_eq!(writer.stream_position()?, AFTER.len() as u64);
	handle::finish_at_cursor(&writer)?;
	writer.sync_all()?;
	let inside = target.snapshot(&writer)?;
	assert_eq!(inside.bytes(), AFTER);
	assert_same_object(&fixture.opening, &inside);
	assert_eq!(target.snapshot(&target.bridge)?.bytes(), BEFORE);
	drop(writer);
	transaction.commit()?;
	let strict = target.scope.open_file(&target.leaf)?;
	let current = target.snapshot(&strict)?;
	assert_eq!(current.bytes(), AFTER);
	assert_same_object(&fixture.opening, &current);
	let metadata = MetadataSnapshot::read(&strict)?;
	fixture
		.metadata
		.require_preserved(&metadata, fixture.metadata.basic_marker())?;
	assert_eq!(
		metadata.basic.attributes & !FILE_ATTRIBUTE_ARCHIVE,
		SEEDED_ATTRIBUTES
	);
	let archive = if metadata.basic.attributes & FILE_ATTRIBUTE_ARCHIVE == 0 {
		ArchiveTransition::RemainedClear
	} else {
		ArchiveTransition::MarkedForArchive
	};
	assert_ne!(metadata.basic.modified, fixture.metadata.basic.modified);
	assert_ne!(metadata.basic.changed, fixture.metadata.basic.changed);
	eprintln!(
		"TxF rich metadata commit: same identity, owner/group/mixed DACL/control, EAs, all named streams and creation time preserved; archive_transition={archive:?}; write/change times updated separately"
	);
	Ok(())
}

fn qualify_rollback(fixture: &Fixture) -> Result<(), Box<dyn Error>> {
	let target = &fixture.target;
	let transaction = handle::Transaction::begin()?;
	let mut writer = target.checked_writer(&transaction, fixture.opening.fingerprint())?;
	seek_start(&writer)?;
	writer.write_all(PARTIAL)?;
	assert_eq!(writer.stream_position()?, PARTIAL.len() as u64);
	handle::finish_at_cursor(&writer)?;
	writer.sync_all()?;
	assert_eq!(target.snapshot(&writer)?.bytes(), PARTIAL);
	assert_eq!(target.snapshot(&target.bridge)?.bytes(), BEFORE);
	drop(writer);
	transaction.rollback()?;
	let strict = target.scope.open_file(&target.leaf)?;
	let current = target.snapshot(&strict)?;
	assert_eq!(current.bytes(), BEFORE);
	assert_eq!(current.fingerprint(), fixture.opening.fingerprint());
	assert_eq!(MetadataSnapshot::read(&strict)?, fixture.metadata);
	eprintln!(
		"TxF rich metadata rollback: exact opening bytes, fingerprint, owner/group/mixed DACL/control, EAs, all named streams and captured basic metadata restored; audit SACL and last-access policy excluded"
	);
	Ok(())
}

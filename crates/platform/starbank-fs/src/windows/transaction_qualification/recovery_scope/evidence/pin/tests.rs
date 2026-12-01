//! Actual independently reduced sharing controls on owned local NTFS evidence.

use std::{
	collections::BTreeSet,
	error::Error,
	ffi::{OsStr, OsString},
	fs::{self, File, OpenOptions},
	io,
	os::windows::fs::OpenOptionsExt as _,
	path::{Path, PathBuf},
	thread,
};

use windows_sys::Win32::{
	Foundation::ERROR_SHARING_VIOLATION,
	Storage::FileSystem::{
		DELETE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL,
	},
};

use super::super::super::{RECOVERY_DIRECTORY, RecoveryScope};
use super::super::{
	Artifact, AttemptId, CopyBinding, DESCRIPTOR_LIMIT, SealedEvidence, open_sealed, seal,
};
use super::{PinAction, PinFailure, PinnedEvidence};
use crate::{
	FileSnapshot, StorageError,
	windows::{
		DIRECTORY_ACCESS, DirectoryScope, Identity, NO_REPARSE_OR_RECALL,
		create::WRITABLE_PARENT_ACCESS,
		default_backup_directory::{BACKUPS_DIRECTORY, open_relative_handle},
		read_snapshot,
		rename_qualification::{prepare_reduced_fixture, with_reduced_token},
		stage_security::PrivateStageSecurity,
		terminal_name,
	},
};

const ARTIFACTS: [Artifact; 3] = [Artifact::Opening, Artifact::Prepared, Artifact::Descriptor];
const MAX_BYTES: usize = 4096;
const BANK: &str = "Source.SC2Bank";
const BEFORE: &[u8] = b"<Bank version='1'/>\0\xff";
const PREPARED: &[u8] = b"prepared private evidence\0\xa3";
const BACKUP: &str = "PriorBackup.fixture";
const PRIOR_BACKUP: &[u8] = b"unchanged ordinary backup bytes";
const RENAME_DESTINATION: &str = "owned-rename-probe.fixture";
const ORDINARY_SHARING: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_recovery_pins_exclude_ordinary_write_and_delete_access() -> Result<(), Box<dyn Error>>
{
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(|| {
		let fixture = Fixture::new(&root)?;
		let scope = fixture.scope()?;
		let sealed = fixture.seal(&scope)?;
		let attempt = sealed.descriptor.attempt;
		let original = artifact_bindings(&scope, attempt)?;
		let paths = ARTIFACTS.map(|role| scope.path.join(attempt.leaf(role)));
		let renamed = scope.path.join(RENAME_DESTINATION);
		for path in &paths {
			actor(|| admitted_actions(path, &renamed))?;
		}
		assert_eq!(artifact_bindings(&scope, attempt)?, original);
		// A completed rename round trip may legitimately set the descriptor's change stamp.
		let seal = fixture.reopen(&scope, attempt)?;
		let pin = PinnedEvidence::open(
			&scope,
			&fixture.source,
			fixture.opening.fingerprint(),
			&seal,
			MAX_BYTES,
		)?;
		for (role, path) in ARTIFACTS.into_iter().zip(&paths) {
			let results = actor(|| Ok(refused_actions(path, &renamed)))?;
			for (operation, result) in results {
				let error = result.expect_err("an active pin must deny the same access");
				assert_eq!(
					error.raw_os_error(),
					Some(ERROR_SHARING_VIOLATION.cast_signed()),
					"{role:?} {operation}: {error}"
				);
			}
			assert_absent(&renamed);
		}
		pin.reverify(
			&fixture.source,
			fixture.opening.fingerprint(),
			&seal,
			MAX_BYTES,
		)?;
		assert_eq!(artifact_bindings(&scope, attempt)?, original);
		fixture.require_unchanged()?;
		drop(pin);
		assert_eq!(fixture.reopen(&scope, attempt)?, seal);
		for path in &paths {
			actor(|| admitted_actions(path, &renamed))?;
		}
		assert_eq!(artifact_bindings(&scope, attempt)?, original);
		fixture.reopen(&scope, attempt)?;
		assert_exact_names(&scope, attempt)?;
		fixture.require_unchanged()?;
		eprintln!(
			"NTFS evidence pins: all three ordinary write/DELETE opens and reversible rename pass before and after pins, exact sharing refusal while pinned, stable IDs/digests and untouched source/Backups"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_recovery_pin_failure_releases_earlier_handles() -> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(|| {
		let fixture = Fixture::new(&root)?;
		let scope = fixture.scope()?;
		let sealed = fixture.seal(&scope)?;
		let attempt = sealed.descriptor.attempt;
		let original = artifact_bindings(&scope, attempt)?;
		let descriptor = scope.path.join(attempt.leaf(Artifact::Descriptor));
		// Only this later role has a live writer; the earlier two can be opened.
		let writer = actor(|| open_access(&descriptor, Access::Write))?;
		let failure = match PinnedEvidence::open(
			&scope,
			&fixture.source,
			fixture.opening.fingerprint(),
			&sealed,
			MAX_BYTES,
		) {
			Ok(_) => panic!("the preexisting ordinary writer must block the descriptor pin"),
			Err(error) => error,
		};
		let PinFailure::Leaf {
			role: Artifact::Descriptor,
			action: PinAction::Open,
			error: StorageError::Io { source, .. },
		} = failure
		else {
			panic!("descriptor direct-open refusal required, observed {failure}");
		};
		assert_eq!(
			source.raw_os_error(),
			Some(ERROR_SHARING_VIOLATION.cast_signed())
		);
		for role in [Artifact::Opening, Artifact::Prepared] {
			let leaf = scope.path.join(attempt.leaf(role));
			actor(|| {
				drop(open_access(&leaf, Access::Write)?);
				drop(open_access(&leaf, Access::Delete)?);
				Ok(())
			})?;
		}
		drop(writer);
		let pin = PinnedEvidence::open(
			&scope,
			&fixture.source,
			fixture.opening.fingerprint(),
			&sealed,
			MAX_BYTES,
		)?;
		pin.reverify(
			&fixture.source,
			fixture.opening.fingerprint(),
			&sealed,
			MAX_BYTES,
		)?;
		drop(pin);
		assert_eq!(artifact_bindings(&scope, attempt)?, original);
		assert_eq!(fixture.reopen(&scope, attempt)?, sealed);
		assert_exact_names(&scope, attempt)?;
		fixture.require_unchanged()?;
		eprintln!(
			"NTFS evidence partial acquisition: direct descriptor pin refused with a live ordinary writer, earlier two released, fresh pin and exact evidence verify after actor dropped"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

enum Access {
	Write,
	Delete,
}

fn open_access(path: &Path, access: Access) -> io::Result<File> {
	let mut options = OpenOptions::new();
	options
		.share_mode(ORDINARY_SHARING)
		.custom_flags(NO_REPARSE_OR_RECALL);
	match access {
		Access::Write => options.write(true),
		Access::Delete => options.access_mode(DELETE),
	};
	options.open(path)
}

fn admitted_actions(path: &Path, renamed: &Path) -> io::Result<()> {
	drop(open_access(path, Access::Write)?);
	drop(open_access(path, Access::Delete)?);
	assert_absent(renamed);
	fs::rename(path, renamed)?;
	fs::rename(renamed, path)?;
	assert_absent(renamed);
	Ok(())
}

fn refused_actions(path: &Path, renamed: &Path) -> [(&'static str, io::Result<()>); 3] {
	[
		("WRITE open", open_access(path, Access::Write).map(drop)),
		("DELETE open", open_access(path, Access::Delete).map(drop)),
		("rename", fs::rename(path, renamed)),
	]
}

fn assert_absent(path: &Path) {
	let error =
		fs::symlink_metadata(path).expect_err("sole owned rename destination remains absent");
	assert_eq!(error.kind(), io::ErrorKind::NotFound);
}

fn actor<T: Send>(action: impl FnOnce() -> io::Result<T> + Send) -> io::Result<T> {
	// The new OS thread starts unimpersonated. It obtains its own verified reduced session.
	thread::scope(|scope| {
		scope
			.spawn(move || {
				let mut result = None;
				with_reduced_token(|| {
					result = Some(action());
					Ok(())
				})?;
				result.ok_or_else(|| {
					io::Error::other("evidence sharing actor returned no observation")
				})?
			})
			.join()
			.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
	})
}

fn artifact_bindings(
	scope: &RecoveryScope,
	attempt: AttemptId,
) -> Result<[CopyBinding; 3], StorageError> {
	let read = |role, max_bytes| {
		scope
			.read_snapshot(OsStr::new(&attempt.leaf(role)), max_bytes)
			.map(|snapshot| CopyBinding::from_fingerprint(snapshot.fingerprint()))
	};
	Ok([
		read(Artifact::Opening, MAX_BYTES)?,
		read(Artifact::Prepared, MAX_BYTES)?,
		read(Artifact::Descriptor, DESCRIPTOR_LIMIT)?,
	])
}

fn assert_exact_names(scope: &RecoveryScope, attempt: AttemptId) -> Result<(), StorageError> {
	let names = scope
		.entries()?
		.take(ARTIFACTS.len() + 1)
		.collect::<Result<BTreeSet<_>, _>>()?;
	let expected = BTreeSet::from(ARTIFACTS.map(|role| OsString::from(attempt.leaf(role))));
	assert_eq!(names, expected);
	scope.validate()
}

struct Fixture {
	source: DirectoryScope,
	bank: PathBuf,
	opening: FileSnapshot,
	scratch: PathBuf,
	backup: PathBuf,
	backup_before: FileSnapshot,
}

impl Fixture {
	fn new(root: &Path) -> Result<Self, Box<dyn Error>> {
		let source_path = root.join("Source");
		fs::create_dir(&source_path)?;
		let bank = source_path.join(BANK);
		fs::write(&bank, BEFORE)?;
		let source = DirectoryScope::open_parent(&source_path)?;
		let opening = read_snapshot(&bank, MAX_BYTES)?;
		let scratch = root.join("OwnedScratch");
		fs::create_dir(&scratch)?;
		seed_recovery(&scratch)?;
		let backups = scratch.join(BACKUPS_DIRECTORY);
		fs::create_dir(&backups)?;
		let backup = backups.join(BACKUP);
		fs::write(&backup, PRIOR_BACKUP)?;
		let backup_before = read_snapshot(&backup, MAX_BYTES)?;
		Ok(Self {
			source,
			bank,
			opening,
			scratch,
			backup,
			backup_before,
		})
	}

	fn scope(&self) -> Result<RecoveryScope, StorageError> {
		RecoveryScope::open_existing(&self.scratch, &self.source)
	}

	fn seal(&self, scope: &RecoveryScope) -> Result<SealedEvidence, io::Error> {
		seal(scope, &self.source, &self.opening, PREPARED, MAX_BYTES)
			.map_err(|failure| io::Error::other(format!("owned evidence publication: {failure:?}")))
	}

	fn reopen(
		&self,
		scope: &RecoveryScope,
		attempt: AttemptId,
	) -> Result<SealedEvidence, io::Error> {
		open_sealed(
			scope,
			&self.source,
			self.opening.fingerprint(),
			attempt,
			MAX_BYTES,
		)
		.map_err(|failure| io::Error::other(format!("owned evidence reobservation: {failure:?}")))
	}

	fn require_unchanged(&self) -> Result<(), Box<dyn Error>> {
		for (path, child, baseline) in [
			(&self.bank, BANK, &self.opening),
			(&self.backup, BACKUP, &self.backup_before),
		] {
			let observed = read_snapshot(path, MAX_BYTES)?;
			assert_eq!(observed.fingerprint(), baseline.fingerprint());
			assert_eq!(observed.bytes(), baseline.bytes());
			let names = fs::read_dir(path.parent().expect("owned fixture parent"))?
				.take(2)
				.map(|entry| entry.map(|entry| entry.file_name()))
				.collect::<Result<Vec<_>, _>>()?;
			assert_eq!(names, [OsString::from(child)]);
		}
		Ok(())
	}
}

fn seed_recovery(scratch: &Path) -> Result<(), StorageError> {
	let scope = DirectoryScope::open_parent(scratch)?;
	let parent = scope._ancestors.last().ok_or(StorageError::Conflict)?;
	let writable = open_relative_handle(parent, terminal_name(scratch)?, WRITABLE_PARENT_ACCESS)?;
	if Identity::read(&writable)? != scope.identity {
		return Err(StorageError::Conflict);
	}
	let security = PrivateStageSecurity::current()?;
	let child = security.create_directory(
		&writable,
		OsStr::new(RECOVERY_DIRECTORY),
		DIRECTORY_ACCESS | READ_CONTROL,
	)?;
	security.verify(&child)
}

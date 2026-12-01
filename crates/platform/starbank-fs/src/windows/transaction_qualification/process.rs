//! Owned-process TxF interruption, with Windows and its filesystem kept running.
//!
//! Acceptance: a nonce/identity-bound exact test child independently enters the
//! verified reduced token after a kill-on-close job is assigned and START is sent.
//! Kill after writer close before commit must restore original bytes/metadata;
//! kill after successful commit before strict read must retain committed bytes.
//! Both cuts retain flushed original/prepared fixture artifacts and their identities.
//! Only bounded read-only sharing-conflict observations may retry after child reap;
//! visible wrong bytes fail immediately. Never replay a write, commit or restoration.
//! Infinite KTM timeout removes timer-abort ambiguity; parent/job deadlines own lifetime.
//! No SACL, privilege, production receipt, OS-crash or power-loss qualification.

use super::{
	AFTER, BANK_NAME, BEFORE, DirectoryScope, Identity, MAX_BYTES, Observation, TxTarget,
	metadata::{Fixture, MetadataSnapshot},
	prepare_reduced_fixture, read_file_bytes, with_reduced_token,
};
use crate::{
	FileSnapshot, StorageError,
	windows::process_test_io::{Launch, Worker},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{
	error::Error,
	ffi::OsString,
	fs::File,
	io::{self, Write as _},
	path::Path,
};

mod evidence;
mod worker;

const ROOT_PREFIX: &str = "starbank-txf-process-";
const SOURCE_DIRECTORY: &str = "Bank";
const MARKER: &str = "SyntheticTransaction.json";
const OPENING_ARTIFACT: &str = "Opening.fixture";
const PREPARED_ARTIFACT: &str = "Prepared.fixture";
const FIXTURE_ENV: &str = "STARBANK_TXF_PROCESS_FIXTURE";
const NONCE_ENV: &str = "STARBANK_TXF_PROCESS_NONCE";
const FRAME_PREFIX: &str = "STARBANK_TXF_READY ";
const WORKER_TEST: &str =
	"windows::transaction_qualification::process::worker::transaction_process_worker";
const START_BYTE: u8 = b'S';
const MAX_FRAME_BYTES: usize = 1024;
const MAX_STDOUT_BYTES: usize = 4096;
const MAX_STDOUT_LINES: usize = 8;
const NONCE_BYTES: usize = 16;
type Nonce = [u8; NONCE_BYTES];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
	WriterClosedUncommitted,
	CommittedBeforeStrictRead,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileId {
	volume: u64,
	id: [u8; 16],
}
impl From<Identity> for FileId {
	fn from(value: Identity) -> Self {
		Self {
			volume: value.volume,
			id: value.file_id,
		}
	}
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum MarkerKind {
	StarbankSyntheticTransactionV1,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Authorization {
	kind: MarkerKind,
	nonce: Nonce,
	phase: Phase,
	parent: FileId,
	source: FileId,
	original_sha256: [u8; 32],
	prepared_sha256: [u8; 32],
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadyFrame {
	nonce: Nonce,
	phase: Phase,
	parent: FileId,
	source: FileId,
	len: u64,
	sha256: [u8; 32],
}

fn launch() -> Launch {
	Launch {
		worker_test: WORKER_TEST,
		fixture_env: FIXTURE_ENV,
		nonce_env: NONCE_ENV,
		frame_prefix: FRAME_PREFIX,
		start_byte: START_BYTE,
		max_frame_bytes: MAX_FRAME_BYTES,
		max_stdout_bytes: MAX_STDOUT_BYTES,
		max_stdout_lines: MAX_STDOUT_LINES,
	}
}

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_transaction_process_death_before_and_after_commit() -> Result<(), Box<dyn Error>> {
	for phase in [
		Phase::WriterClosedUncommitted,
		Phase::CommittedBeforeStrictRead,
	] {
		let temporary = tempfile::Builder::new().prefix(ROOT_PREFIX).tempdir()?;
		let root = prepare_reduced_fixture(&temporary)?;
		qualify(&root, phase)?;
		temporary.close()?;
	}
	Ok(())
}

struct ParentState {
	fixture: Fixture,
	root_scope: DirectoryScope,
	opening: evidence::Artifact,
	prepared: evidence::Artifact,
	nonce: Nonce,
	parent: FileId,
	source: FileId,
	phase: Phase,
}
type CommittedObservation = Option<(FileSnapshot, MetadataSnapshot)>;

fn qualify(root: &Path, phase: Phase) -> Result<(), Box<dyn Error>> {
	let state = reduced(|| ParentState::prepare(root, phase))?;
	// Supervision uses the process token, matching the existing Create process probe.
	// No source/recovery file reads or writes occur in this supervisor scope.
	let mut child = at(
		"parent launch supervised child",
		Worker::<ReadyFrame>::spawn(root, &state.nonce, launch()),
	)?;
	let frame = at("parent receive child ready frame", child.ready())?;
	let committed = reduced(|| state.observe_before(frame))?;
	let status = child.terminate()?;
	assert!(
		!status.success(),
		"owned child must die while blocked at its authorized cut"
	);
	reduced(move || state.observe_after(committed))?;
	Ok(())
}

impl ParentState {
	fn prepare(root: &Path, phase: Phase) -> Result<Self, Box<dyn Error>> {
		let fixture = at(
			"parent seed rich fixture",
			Fixture::seed(root, SOURCE_DIRECTORY),
		)?;
		let root_scope = at("parent open held root", DirectoryScope::open_parent(root))?;
		let opening = at(
			"parent opening artifact",
			evidence::Artifact::create(root, &root_scope, OPENING_ARTIFACT, BEFORE),
		)?;
		let prepared = at(
			"parent prepared artifact",
			evidence::Artifact::create(root, &root_scope, PREPARED_ARTIFACT, AFTER),
		)?;
		let mut nonce = [0; NONCE_BYTES];
		getrandom::fill(&mut nonce).map_err(|error| io::Error::other(error.to_string()))?;
		let source = FileId::from(at(
			"parent read held source identity",
			Identity::read(&fixture.target.bridge),
		)?);
		let parent = FileId::from(fixture.target.scope.identity);
		let authorization = Authorization {
			kind: MarkerKind::StarbankSyntheticTransactionV1,
			nonce,
			phase,
			parent,
			source,
			original_sha256: Sha256::digest(BEFORE).into(),
			prepared_sha256: Sha256::digest(AFTER).into(),
		};
		let bytes = serde_json::to_vec(&authorization)?;
		assert!(bytes.len() <= MAX_FRAME_BYTES);
		let mut marker = at(
			"parent create marker",
			std::fs::OpenOptions::new()
				.write(true)
				.create_new(true)
				.open(root.join(MARKER)),
		)?;
		at("parent write marker", marker.write_all(&bytes))?;
		at("parent flush marker", marker.sync_all())?;
		drop(marker);
		Ok(Self {
			fixture,
			root_scope,
			opening,
			prepared,
			nonce,
			parent,
			source,
			phase,
		})
	}

	fn observe_before(&self, frame: ReadyFrame) -> Result<CommittedObservation, Box<dyn Error>> {
		let Self {
			fixture,
			nonce,
			parent,
			source,
			phase,
			..
		} = self;
		let (nonce, parent, source, phase) = (*nonce, *parent, *source, *phase);
		assert_eq!(frame.nonce, nonce);
		assert_eq!(frame.phase, phase);
		assert_eq!(frame.parent, parent);
		assert_eq!(frame.source, source);
		let expected = match phase {
			Phase::WriterClosedUncommitted => BEFORE,
			Phase::CommittedBeforeStrictRead => AFTER,
		};
		assert_eq!(frame.len, expected.len() as u64);
		assert_eq!(frame.sha256, <[u8; 32]>::from(Sha256::digest(expected)));
		assert_eq!(
			fixture.target.snapshot(&fixture.target.bridge)?.bytes(),
			expected
		);
		let committed = match phase {
			Phase::WriterClosedUncommitted => {
				evidence::assert_transaction_locked(&fixture.target)?;
				None
			}
			Phase::CommittedBeforeStrictRead => {
				let observer = fixture.target.scope.open_file(&fixture.target.leaf)?;
				let snapshot = fixture.target.snapshot(&observer)?;
				assert_eq!(snapshot.bytes(), AFTER);
				Some((snapshot, MetadataSnapshot::read(&observer)?))
			}
		};
		Ok(committed)
	}

	fn observe_after(self, committed: CommittedObservation) -> Result<(), Box<dyn Error>> {
		let Self {
			fixture,
			root_scope,
			opening,
			prepared,
			source,
			phase,
			..
		} = self;
		let expected = match phase {
			Phase::WriterClosedUncommitted => BEFORE,
			Phase::CommittedBeforeStrictRead => AFTER,
		};
		let (reader, current) = evidence::observe_after_reap(&fixture.target)?;
		assert_eq!(
			current.bytes(),
			expected,
			"never retry visible partial or wrong bytes"
		);
		assert_eq!(FileId::from(Identity::read(&reader)?), source);
		let current_metadata = MetadataSnapshot::read(&reader)?;
		match committed {
			None => {
				assert_eq!(current.fingerprint(), fixture.opening.fingerprint());
				assert_eq!(current_metadata, fixture.metadata);
			}
			Some((before, metadata)) => {
				assert_eq!(current.fingerprint(), before.fingerprint());
				assert_eq!(current_metadata, metadata);
			}
		}
		drop(reader);
		evidence::assert_data_write_released(&fixture.target)?;
		let stable = fixture.target.scope.open_file(&fixture.target.leaf)?;
		assert_eq!(
			fixture.target.snapshot(&stable)?.fingerprint(),
			current.fingerprint()
		);
		assert_eq!(MetadataSnapshot::read(&stable)?, current_metadata);
		drop(stable);
		opening.verify(&root_scope)?;
		prepared.verify(&root_scope)?;
		eprintln!(
			"TxF process cut {phase:?}: killed/reaped, fresh scoped bytes and rich metadata verified, fixture artifact IDs/digests retained; no write retry or power-loss proof"
		);
		Ok(())
	}
}

/// Runs fixture setup or observation on the verified actor and returns owned test state.
/// The supervisor receives no impersonation and performs no source file reads or writes.
fn reduced<T: Send>(action: impl FnOnce() -> Result<T, Box<dyn Error>> + Send) -> io::Result<T> {
	let mut result = None;
	with_reduced_token(|| {
		result = Some(action()?);
		Ok(())
	})?;
	result.ok_or_else(|| io::Error::other("reduced process actor omitted its owned result"))
}

fn snapshot_file(
	file: &File,
	scope: &DirectoryScope,
	name: &std::ffi::OsStr,
	limit: usize,
) -> Result<FileSnapshot, StorageError> {
	super::seek_start(file)?;
	let before = Observation::read(file)?;
	let bytes = read_file_bytes(file, &before, limit)?;
	Ok(super::super::file_snapshot(
		bytes,
		before,
		scope.identity,
		name,
	))
}

fn names(scope: &DirectoryScope) -> io::Result<Vec<OsString>> {
	let mut names = cap_primitives::fs::read_base_dir(&scope.parent)?
		.map(|entry| entry.map(|entry| entry.file_name()))
		.collect::<io::Result<Vec<_>>>()?;
	names.sort();
	Ok(names)
}

pub(super) fn at<T, E: std::fmt::Display>(
	stage: &'static str,
	result: Result<T, E>,
) -> io::Result<T> {
	result.map_err(|error| io::Error::other(format!("TxF process {stage}: {error}")))
}

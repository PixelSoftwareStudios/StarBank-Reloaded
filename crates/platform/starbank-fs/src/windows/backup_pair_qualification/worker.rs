//! A supervised worker that pauses only at a verified backup pair boundary.

use std::{
	env,
	ffi::OsStr,
	io::{self, Read as _, Write as _},
	path::{Path, PathBuf},
};

use starbank_backup::{
	BackupCatalog, BackupRecord, BackupStorage, CommitState, ReadFailure, RecordFailure, Snapshot,
	StorageIntent,
};

use crate::{CommitIssue, CommitReceipt, Fingerprint, StorageError, backup_storage::NativeStorage};

use super::{
	ArtifactProof, Authorization, Cut, DirectoryScope, Evidence, FIXTURE_ENV, FRAME_PREFIX, FileId,
	Fixture, MARKER, MAX_FRAME_BYTES, NONCE_ENV, Nonce, ROOT_PREFIX, ReadyFrame, START_BYTE,
	TestResult, limit, require_fixture_tree, with_reduced_token,
};
use crate::windows::{Observation, read_file_bytes};

#[test]
#[ignore = "internal child: requires parent marker, nonce, assigned job and stdin START gate"]
fn owned_backup_pair_worker() -> TestResult {
	let root = env::var_os(FIXTURE_ENV)
		.map(PathBuf::from)
		.ok_or_else(|| io::Error::other("backup pair worker requires an owned fixture"))?;
	if !root.is_absolute()
		|| !root
			.file_name()
			.and_then(|name| name.to_str())
			.is_some_and(|name| name.starts_with(ROOT_PREFIX))
	{
		return Err(io::Error::other("backup pair worker fixture is invalid").into());
	}
	let encoded = env::var(NONCE_ENV)?;
	let mut nonce = Nonce::default();
	assert_eq!(
		encoded.len(),
		nonce.len() * 2,
		"fixed-length owned fixture nonce"
	);
	hex::decode_to_slice(encoded, &mut nonce)
		.map_err(|error| io::Error::other(error.to_string()))?;
	let mut start = [0];
	io::stdin().lock().read_exact(&mut start)?;
	assert_eq!(
		start,
		[START_BYTE],
		"parent sends START after assigning the owned job"
	);
	with_reduced_token(move || {
		assert_eq!(
			root.canonicalize()?,
			root,
			"worker requires its canonical fixture root"
		);
		let scope = DirectoryScope::open_parent(&root)?;
		let marker = scope.open_file(OsStr::new(MARKER))?;
		let before = Observation::read(&marker)?;
		let authorization: Authorization =
			serde_json::from_slice(&read_file_bytes(&marker, &before, MAX_FRAME_BYTES)?)?;
		assert_eq!(authorization.nonce, nonce);
		assert_eq!(authorization.root, FileId::from(scope.identity));
		let fixture = Fixture::open(&root, scope)?;
		fixture.verify_binding(&authorization);
		require_fixture_tree(&root, &fixture)?;
		assert!(
			fixture.directory.entries()?.next().is_none(),
			"worker starts with no backup entries"
		);
		let native = NativeStorage::guarded_default(
			fixture.source.path(),
			&fixture.guard,
			&fixture.directory,
		)?;
		let mut storage = CheckpointStorage {
			native,
			fixture: &fixture,
			authorization: &authorization,
			payload: None,
		};
		let mut catalog = BackupCatalog::new(limit());
		let result = catalog.create(&mut storage, &fixture.source, fixture.request());
		Err(io::Error::other(format!(
			"backup worker ended before termination: {result:?}"
		))
		.into())
	})?;
	Ok(())
}

struct CheckpointStorage<'fixture> {
	native: NativeStorage<'fixture>,
	fixture: &'fixture Fixture,
	authorization: &'fixture Authorization,
	payload: Option<Fingerprint>,
}

impl BackupStorage for CheckpointStorage<'_> {
	type Fingerprint = Fingerprint;
	type Receipt = CommitReceipt;
	type Error = StorageError;
	type Issue = CommitIssue;

	fn read(
		&mut self,
		path: &Path,
		max_bytes: usize,
	) -> Result<Snapshot<Fingerprint>, ReadFailure<StorageError>> {
		self.native.read(path, max_bytes)
	}

	fn commit(
		&mut self,
		path: &Path,
		bytes: &[u8],
		intent: StorageIntent<'_, Fingerprint>,
		max_bytes: usize,
	) -> CommitState<CommitReceipt, StorageError, CommitIssue> {
		let result = self.native.commit(path, bytes, intent, max_bytes);
		if let CommitState::Verified(receipt) = &result {
			self.payload = Some(receipt.fingerprint().clone());
		}
		result
	}

	fn record_backup(
		&mut self,
		record: &BackupRecord,
	) -> Result<(), RecordFailure<StorageError, CommitIssue>> {
		// The domain calls this only after the payload's verified commit. An uncertain
		// sidecar would return before any READY frame at the second cut.
		let expected = self.fixture.record(0).map_err(checkpoint_error)?;
		assert_eq!(record, &expected, "the first known fixture record");
		if self.authorization.cut == Cut::SidecarVerified {
			self.native.record_backup(record)?;
		}
		let evidence = Evidence::read(self.fixture, record, self.authorization.cut)
			.map_err(checkpoint_error)?;
		assert_eq!(
			self.payload.as_ref(),
			Some(evidence.payload.fingerprint()),
			"payload receipt matches the independently reopened file"
		);
		let frame = ReadyFrame {
			nonce: self.authorization.nonce,
			cut: self.authorization.cut,
			directory: self.fixture.directory.identity().into(),
			payload: ArtifactProof::from(&evidence.payload),
			sidecar: evidence.sidecar.as_ref().map(ArtifactProof::from),
		};
		pause(&frame).map_err(checkpoint_error)
	}
}

fn pause(frame: &ReadyFrame) -> TestResult {
	let content = serde_json::to_string(frame)?;
	assert!(content.len() <= MAX_FRAME_BYTES, "bounded READY frame");
	{
		let mut output = io::stdout().lock();
		writeln!(output, "{FRAME_PREFIX}{content}")?;
		output.flush()?;
	}
	// The supervisor keeps its pipe open until process termination and reap.
	io::stdin().lock().read_exact(&mut [0])?;
	Err(io::Error::other("backup worker unexpectedly resumed from its cut").into())
}

fn checkpoint_error(error: Box<dyn std::error::Error>) -> RecordFailure<StorageError, CommitIssue> {
	RecordFailure::Rejected(StorageError::io(
		"hold owned backup pair checkpoint",
		io::Error::other(error.to_string()),
	))
}

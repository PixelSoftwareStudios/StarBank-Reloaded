//! Record verified private copies before an owned transaction experiment can write.
//!
//! A seal describes observed unnamed streams. Reopen requires the original witness
//! and held grant. It establishes neither commit state nor continuing exclusion.

use std::{ffi::OsStr, io};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use self::descriptor::{
	CopyBinding, DESCRIPTOR_LIMIT, Descriptor, FormatError, OpeningTarget, expected_name,
};
use super::RecoveryScope;
use crate::{
	CommitIssue, CommitOutcome, CommitReceipt, FileSnapshot, Fingerprint, StorageError,
	windows::DirectoryScope,
};

mod descriptor;
mod pin;
mod tests;

const NONCE_LENGTH: usize = 16;
const ENCODED_NONCE_LENGTH: usize = 2 * NONCE_LENGTH;
const ATTEMPT_PREFIX: &str = "starbank-recovery-";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct AttemptId([u8; NONCE_LENGTH]);

impl AttemptId {
	fn random() -> Result<Self, StorageError> {
		let mut nonce = [0; NONCE_LENGTH];
		getrandom::fill(&mut nonce).map_err(|error| {
			StorageError::io(
				"draw a recovery attempt ID",
				io::Error::other(error.to_string()),
			)
		})?;
		Ok(Self(nonce))
	}

	fn from_descriptor_leaf(leaf: &OsStr) -> Option<Self> {
		let encoded = leaf
			.as_encoded_bytes()
			.strip_prefix(ATTEMPT_PREFIX.as_bytes())?
			.strip_suffix(Artifact::Descriptor.suffix().as_bytes())?;
		if encoded.len() != ENCODED_NONCE_LENGTH
			|| !encoded
				.iter()
				.all(|unit| unit.is_ascii_hexdigit() && !unit.is_ascii_uppercase())
		{
			return None;
		}
		let mut nonce = [0; NONCE_LENGTH];
		hex::decode_to_slice(encoded, &mut nonce).ok()?;
		Some(Self(nonce))
	}

	fn leaf(self, artifact: Artifact) -> String {
		format!(
			"{ATTEMPT_PREFIX}{}{}",
			hex::encode(self.0),
			artifact.suffix()
		)
	}
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Artifact {
	Opening,
	Prepared,
	Descriptor,
}

impl Artifact {
	const fn suffix(self) -> &'static str {
		match self {
			Self::Opening => ".opening.bin",
			Self::Prepared => ".prepared.bin",
			Self::Descriptor => ".attempt.json",
		}
	}
}

#[derive(Debug, Eq, PartialEq)]
enum Stage {
	Admission,
	Publish(Artifact),
	Verify(Artifact),
}

#[derive(Debug)]
enum FailureCause {
	Storage(StorageError),
	Uncertain(CommitIssue),
	Format(FormatError),
}

#[derive(Debug)]
enum ArtifactHint {
	Receipt(Fingerprint),
	ReadBack(Fingerprint),
}

#[derive(Debug, Default)]
struct Retained {
	opening: Option<ArtifactHint>,
	prepared: Option<ArtifactHint>,
	descriptor: Option<ArtifactHint>,
}

impl Retained {
	fn slot(&mut self, artifact: Artifact) -> &mut Option<ArtifactHint> {
		match artifact {
			Artifact::Opening => &mut self.opening,
			Artifact::Prepared => &mut self.prepared,
			Artifact::Descriptor => &mut self.descriptor,
		}
	}
}

#[derive(Debug)]
struct EvidenceFailure {
	attempt: Option<AttemptId>,
	stage: Stage,
	cause: FailureCause,
	retained: Box<Retained>,
}

#[derive(Debug, Eq, PartialEq)]
struct SealedEvidence {
	descriptor: Descriptor,
	document: Fingerprint,
}

type StoreResult<T> = Result<T, (Stage, FailureCause)>;

fn seal(
	scope: &RecoveryScope,
	source_parent: &DirectoryScope,
	opening: &FileSnapshot,
	prepared: &[u8],
	max_bytes: usize,
) -> Result<SealedEvidence, EvidenceFailure> {
	let attempt = AttemptId::random().map_err(|error| EvidenceFailure {
		attempt: None,
		stage: Stage::Admission,
		cause: FailureCause::Storage(error),
		retained: Box::default(),
	})?;
	seal_attempt(scope, source_parent, opening, prepared, max_bytes, attempt)
}

fn seal_attempt(
	scope: &RecoveryScope,
	source_parent: &DirectoryScope,
	opening: &FileSnapshot,
	prepared: &[u8],
	max_bytes: usize,
	attempt: AttemptId,
) -> Result<SealedEvidence, EvidenceFailure> {
	let mut retained = Retained::default();
	let result = publish_evidence(
		scope,
		source_parent,
		opening,
		prepared,
		max_bytes,
		attempt,
		&mut retained,
	);
	result.map_err(|(stage, cause)| EvidenceFailure {
		attempt: Some(attempt),
		stage,
		cause,
		retained: Box::new(retained),
	})
}

fn publish_evidence(
	scope: &RecoveryScope,
	source_parent: &DirectoryScope,
	opening: &FileSnapshot,
	prepared: &[u8],
	max_bytes: usize,
	attempt: AttemptId,
	retained: &mut Retained,
) -> StoreResult<SealedEvidence> {
	let target = admit(scope, source_parent, opening.fingerprint(), max_bytes)?;
	if prepared.len() > max_bytes || opening.bytes().len() > max_bytes {
		return Err(storage(
			Stage::Admission,
			StorageError::TooLarge { max_bytes },
		));
	}
	let fingerprint = opening.fingerprint();
	let digest: [u8; 32] = Sha256::digest(opening.bytes()).into();
	if usize::try_from(fingerprint.windows.file.len) != Ok(opening.bytes().len())
		|| digest != *fingerprint.sha256()
	{
		return Err(storage(Stage::Admission, StorageError::Conflict));
	}
	let original = publish(scope, attempt, Artifact::Opening, opening.bytes(), retained)?;
	let candidate = publish(scope, attempt, Artifact::Prepared, prepared, retained)?;
	let descriptor = Descriptor::new(
		attempt,
		scope.directory.identity,
		target,
		CopyBinding::from_fingerprint(&original),
		CopyBinding::from_fingerprint(&candidate),
	);
	let bytes = descriptor.encode().map_err(|error| {
		(
			Stage::Publish(Artifact::Descriptor),
			FailureCause::Format(error),
		)
	})?;
	let document = publish(scope, attempt, Artifact::Descriptor, &bytes, retained)?;
	verify_evidence(
		scope,
		source_parent,
		fingerprint,
		attempt,
		max_bytes,
		descriptor,
		document,
	)
}

fn open_sealed(
	scope: &RecoveryScope,
	source_parent: &DirectoryScope,
	opening: &Fingerprint,
	attempt: AttemptId,
	max_bytes: usize,
) -> Result<SealedEvidence, EvidenceFailure> {
	let result = (|| {
		admit(scope, source_parent, opening, max_bytes)?;
		let stage = Stage::Verify(Artifact::Descriptor);
		let leaf = attempt.leaf(Artifact::Descriptor);
		let snapshot = scope
			.read_snapshot(OsStr::new(&leaf), DESCRIPTOR_LIMIT)
			.map_err(|error| storage(stage, error))?;
		let descriptor = Descriptor::decode(snapshot.bytes()).map_err(|error| {
			(
				Stage::Verify(Artifact::Descriptor),
				FailureCause::Format(error),
			)
		})?;
		verify_evidence(
			scope,
			source_parent,
			opening,
			attempt,
			max_bytes,
			descriptor,
			snapshot.fingerprint().clone(),
		)
	})();
	result.map_err(|(stage, cause)| EvidenceFailure {
		attempt: Some(attempt),
		stage,
		cause,
		retained: Box::default(),
	})
}

fn admit(
	scope: &RecoveryScope,
	source_parent: &DirectoryScope,
	opening: &Fingerprint,
	max_bytes: usize,
) -> StoreResult<OpeningTarget> {
	let target = OpeningTarget::new(opening, source_parent.identity).and_then(|target| {
		scope.require_source_parent(source_parent)?;
		scope.validate()?;
		CopyBinding::from_fingerprint(opening).bounded_length(max_bytes)?;
		Ok(target)
	});
	target.map_err(|error| storage(Stage::Admission, error))
}

fn publish(
	scope: &RecoveryScope,
	attempt: AttemptId,
	artifact: Artifact,
	bytes: &[u8],
	retained: &mut Retained,
) -> StoreResult<Fingerprint> {
	let leaf = attempt.leaf(artifact);
	let leaf = OsStr::new(&leaf);
	let stage = Stage::Publish(artifact);
	let receipt = verified_receipt(scope.create_new(leaf, bytes, bytes.len()), stage)?;
	let fingerprint = receipt.fingerprint();
	*retained.slot(artifact) = Some(ArtifactHint::Receipt(fingerprint.clone()));
	let readback = scope
		.read_snapshot(leaf, bytes.len())
		.map_err(|error| storage(Stage::Verify(artifact), error))?;
	if !expected_name(fingerprint, scope.directory.identity, leaf)
		|| readback.fingerprint() != fingerprint
		|| readback.bytes() != bytes
	{
		return Err(storage(Stage::Verify(artifact), StorageError::Conflict));
	}
	*retained.slot(artifact) = Some(ArtifactHint::ReadBack(fingerprint.clone()));
	Ok(fingerprint.clone())
}

fn verified_receipt(outcome: CommitOutcome, stage: Stage) -> StoreResult<CommitReceipt> {
	match outcome {
		CommitOutcome::CommittedVerified(receipt) => Ok(receipt),
		CommitOutcome::RejectedUnchanged(error) => Err(storage(stage, error)),
		CommitOutcome::CommitUncertain(issue) => Err((stage, FailureCause::Uncertain(issue))),
	}
}

fn verify_evidence(
	scope: &RecoveryScope,
	source_parent: &DirectoryScope,
	opening: &Fingerprint,
	attempt: AttemptId,
	max_bytes: usize,
	descriptor: Descriptor,
	document: Fingerprint,
) -> StoreResult<SealedEvidence> {
	let descriptor_error = |error| storage(Stage::Verify(Artifact::Descriptor), error);
	let target = OpeningTarget::new(opening, source_parent.identity).map_err(descriptor_error)?;
	let recovery = scope.directory.identity;
	descriptor
		.require_bound(attempt, recovery, &target, &document)
		.map_err(descriptor_error)?;
	let document_leaf = attempt.leaf(Artifact::Descriptor);
	if !expected_name(&document, recovery, OsStr::new(&document_leaf)) {
		return Err(descriptor_error(StorageError::Conflict));
	}
	let opening_len = descriptor
		.opening
		.bounded_length(max_bytes)
		.map_err(|error| storage(Stage::Verify(Artifact::Opening), error))?;
	let prepared_len = descriptor
		.prepared
		.bounded_length(max_bytes)
		.map_err(|error| storage(Stage::Verify(Artifact::Prepared), error))?;
	for (artifact, binding, len) in [
		(Artifact::Opening, &descriptor.opening, opening_len),
		(Artifact::Prepared, &descriptor.prepared, prepared_len),
	] {
		let leaf = attempt.leaf(artifact);
		let snapshot = scope
			.read_snapshot(OsStr::new(&leaf), len)
			.map_err(|error| storage(Stage::Verify(artifact), error))?;
		if CopyBinding::from_fingerprint(snapshot.fingerprint()) != *binding {
			return Err(storage(Stage::Verify(artifact), StorageError::Conflict));
		}
	}
	let document_len = CopyBinding::from_fingerprint(&document)
		.bounded_length(DESCRIPTOR_LIMIT)
		.map_err(descriptor_error)?;
	let rebound = scope
		.read_snapshot(OsStr::new(&document_leaf), document_len)
		.map_err(descriptor_error)?;
	if rebound.fingerprint() != &document {
		return Err(descriptor_error(StorageError::Conflict));
	}
	scope
		.require_source_parent(source_parent)
		.map_err(descriptor_error)?;
	Ok(SealedEvidence {
		descriptor,
		document,
	})
}

fn storage(stage: Stage, error: StorageError) -> (Stage, FailureCause) {
	(stage, FailureCause::Storage(error))
}

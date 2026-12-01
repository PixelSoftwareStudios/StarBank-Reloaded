//! Hold ordinary Windows sharing exclusions for an already verified evidence set.
//!
//! The handles deny ordinary new write/delete access to the unnamed files. This
//! probe makes no exclusion claim about preexisting writable mapped views.
#![forbid(unsafe_code)]

use std::{error::Error, ffi::OsStr, fmt, fs::File};

use super::{
	Artifact, AttemptId, EvidenceFailure, FailureCause, SealedEvidence, Stage, admit,
	expected_name, open_sealed,
};
use crate::{
	Fingerprint, StorageError,
	windows::{DirectoryScope, Observation, stage_security::PrivateStageSecurity},
};

use super::super::RecoveryScope;

mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PinAction {
	Open,
	Observe,
	Rebind,
}

#[derive(Debug)]
enum PinFailure {
	Admission(Stage, FailureCause),
	Binding(StorageError),
	Leaf {
		role: Artifact,
		action: PinAction,
		error: StorageError,
	},
	Evidence(EvidenceFailure),
}

impl fmt::Display for PinFailure {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Admission(stage, cause) => {
				write!(formatter, "evidence pin admission {stage:?}: {cause:?}")
			}
			Self::Binding(error) => write!(formatter, "evidence pin binding: {error}"),
			Self::Leaf {
				role,
				action,
				error,
			} => write!(formatter, "evidence pin {role:?} {action:?}: {error}"),
			Self::Evidence(failure) => {
				write!(formatter, "pinned evidence verification: {failure:?}")
			}
		}
	}
}

impl Error for PinFailure {}

struct PinnedEvidence<'grant> {
	scope: &'grant RecoveryScope,
	attempt: AttemptId,
	files: [PinnedFile; 3],
}

impl<'grant> PinnedEvidence<'grant> {
	fn open(
		scope: &'grant RecoveryScope,
		source_parent: &DirectoryScope,
		opening: &Fingerprint,
		seal: &SealedEvidence,
		max_bytes: usize,
	) -> Result<Self, PinFailure> {
		require_admission(scope, source_parent, opening, seal, max_bytes)?;
		let attempt = seal.descriptor.attempt;
		let security = PrivateStageSecurity::current().map_err(PinFailure::Binding)?;
		let files = [
			PinnedFile::open(scope, attempt, Artifact::Opening, &security)?,
			PinnedFile::open(scope, attempt, Artifact::Prepared, &security)?,
			PinnedFile::open(scope, attempt, Artifact::Descriptor, &security)?,
		];
		let pinned = Self {
			scope,
			attempt,
			files,
		};
		pinned.reverify(source_parent, opening, seal, max_bytes)?;
		Ok(pinned)
	}

	fn reverify(
		&self,
		source_parent: &DirectoryScope,
		opening: &Fingerprint,
		seal: &SealedEvidence,
		max_bytes: usize,
	) -> Result<(), PinFailure> {
		if seal.descriptor.attempt != self.attempt {
			return Err(PinFailure::Binding(StorageError::Conflict));
		}
		let current = open_sealed(self.scope, source_parent, opening, self.attempt, max_bytes)
			.map_err(PinFailure::Evidence)?;
		if &current != seal {
			return Err(PinFailure::Binding(StorageError::Conflict));
		}
		let security = PrivateStageSecurity::current().map_err(PinFailure::Binding)?;
		for file in &self.files {
			file.require_rebound(self.scope, self.attempt, &security)?;
		}
		self.scope
			.validate()
			.and_then(|()| self.scope.require_source_parent(source_parent))
			.map_err(PinFailure::Binding)?;
		for file in &self.files {
			file.require_held(&security)?;
		}
		Ok(())
	}
}

struct PinnedFile {
	role: Artifact,
	file: File,
	observation: Observation,
}

impl PinnedFile {
	fn open(
		scope: &RecoveryScope,
		attempt: AttemptId,
		role: Artifact,
		security: &PrivateStageSecurity,
	) -> Result<Self, PinFailure> {
		let leaf = attempt.leaf(role);
		let file = scope
			.directory
			.open_file(OsStr::new(&leaf))
			.map_err(|error| PinFailure::Leaf {
				role,
				action: PinAction::Open,
				error,
			})?;
		let observation =
			checked_observation(&file, security).map_err(|error| PinFailure::Leaf {
				role,
				action: PinAction::Observe,
				error,
			})?;
		if observation.identity.volume != scope.directory.identity.volume {
			return Err(PinFailure::Leaf {
				role,
				action: PinAction::Observe,
				error: StorageError::Conflict,
			});
		}
		Ok(Self {
			role,
			file,
			observation,
		})
	}

	fn require_rebound(
		&self,
		scope: &RecoveryScope,
		attempt: AttemptId,
		security: &PrivateStageSecurity,
	) -> Result<(), PinFailure> {
		let failed = |error| PinFailure::Leaf {
			role: self.role,
			action: PinAction::Rebind,
			error,
		};
		let leaf = attempt.leaf(self.role);
		let rebound = scope
			.directory
			.open_file(OsStr::new(&leaf))
			.map_err(failed)?;
		if checked_observation(&rebound, security).map_err(failed)? != self.observation {
			return Err(failed(StorageError::Conflict));
		}
		Ok(())
	}

	fn require_held(&self, security: &PrivateStageSecurity) -> Result<(), PinFailure> {
		let failed = |error| PinFailure::Leaf {
			role: self.role,
			action: PinAction::Observe,
			error,
		};
		if checked_observation(&self.file, security).map_err(failed)? != self.observation {
			return Err(failed(StorageError::Conflict));
		}
		Ok(())
	}
}

fn checked_observation(
	file: &File,
	security: &PrivateStageSecurity,
) -> Result<Observation, StorageError> {
	let before = Observation::read(file)?;
	security.verify(file)?;
	if Observation::read(file)? != before {
		return Err(StorageError::Conflict);
	}
	Ok(before)
}

fn require_admission(
	scope: &RecoveryScope,
	source_parent: &DirectoryScope,
	opening: &Fingerprint,
	seal: &SealedEvidence,
	max_bytes: usize,
) -> Result<(), PinFailure> {
	let target = admit(scope, source_parent, opening, max_bytes)
		.map_err(|(stage, cause)| PinFailure::Admission(stage, cause))?;
	let recovery = scope.directory.identity;
	let attempt = seal.descriptor.attempt;
	seal.descriptor
		.require_bound(attempt, recovery, &target, &seal.document)
		.map_err(PinFailure::Binding)?;
	let leaf = attempt.leaf(Artifact::Descriptor);
	if !expected_name(&seal.document, recovery, OsStr::new(&leaf)) {
		return Err(PinFailure::Binding(StorageError::Conflict));
	}
	seal.descriptor
		.opening
		.bounded_length(max_bytes)
		.map_err(PinFailure::Binding)?;
	seal.descriptor
		.prepared
		.bounded_length(max_bytes)
		.map_err(PinFailure::Binding)?;
	Ok(())
}

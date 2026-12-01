//! Typed child authorization and observations at the backup publication cut.

use std::io;

use serde::{Deserialize, Serialize};
use starbank_backup::BackupRecord;

use crate::{
	FileSnapshot, WindowsDirectoryIdentity,
	backup_metadata::sidecar_path,
	windows::{Identity, process_test_io::Launch},
};

use super::{BANK, Fixture, MAX_BYTES, TestResult};

pub(super) const ROOT_PREFIX: &str = "starbank-backup-pair-";
pub(super) const MARKER: &str = "SyntheticBackupPair.json";
pub(super) const MAX_FRAME_BYTES: usize = 2_048;
const MAX_STDOUT_BYTES: usize = 4_096;
const MAX_STDOUT_LINES: usize = 8;
pub(super) const FIXTURE_ENV: &str = "STARBANK_BACKUP_PAIR_PROCESS_FIXTURE";
pub(super) const NONCE_ENV: &str = "STARBANK_BACKUP_PAIR_PROCESS_NONCE";
pub(super) const FRAME_PREFIX: &str = "STARBANK_BACKUP_PAIR_READY ";
pub(super) const START_BYTE: u8 = b'S';
const WORKER_TEST: &str = "windows::backup_pair_qualification::worker::owned_backup_pair_worker";
pub(super) type Nonce = [u8; 16];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Cut {
	PayloadVerified,
	SidecarVerified,
}

impl Cut {
	pub(super) fn records(self) -> usize {
		match self {
			Self::PayloadVerified => 0,
			Self::SidecarVerified => 1,
		}
	}
}

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FileId {
	volume: u64,
	id: [u8; 16],
}

impl From<Identity> for FileId {
	fn from(identity: Identity) -> Self {
		Self {
			volume: identity.volume,
			id: identity.file_id,
		}
	}
}

impl From<WindowsDirectoryIdentity> for FileId {
	fn from(identity: WindowsDirectoryIdentity) -> Self {
		Self {
			volume: identity.volume_serial(),
			id: identity.file_id(),
		}
	}
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum MarkerKind {
	StarbankSyntheticBackupPairV1,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Authorization {
	pub(super) kind: MarkerKind,
	pub(super) nonce: Nonce,
	pub(super) cut: Cut,
	pub(super) root: FileId,
	pub(super) source_parent: FileId,
	pub(super) source: FileId,
	pub(super) directory: FileId,
	pub(super) source_sha256: [u8; 32],
}

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ArtifactProof {
	file: FileId,
	length: usize,
	sha256: [u8; 32],
}

impl From<&FileSnapshot> for ArtifactProof {
	fn from(snapshot: &FileSnapshot) -> Self {
		Self {
			file: snapshot.fingerprint().windows.file.identity.into(),
			length: snapshot.bytes().len(),
			sha256: *snapshot.fingerprint().sha256(),
		}
	}
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReadyFrame {
	pub(super) nonce: Nonce,
	pub(super) cut: Cut,
	pub(super) directory: FileId,
	pub(super) payload: ArtifactProof,
	pub(super) sidecar: Option<ArtifactProof>,
}

pub(super) fn launch() -> Launch {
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

pub(super) struct Evidence {
	pub(super) payload: FileSnapshot,
	pub(super) sidecar: Option<FileSnapshot>,
}

impl Evidence {
	pub(super) fn read(fixture: &Fixture, record: &BackupRecord, cut: Cut) -> TestResult<Self> {
		let path = record.id().path();
		let sidecar_path = sidecar_path(path);
		let payload = fixture.read_leaf(path)?;
		assert_eq!(payload.bytes(), BANK);
		let sidecar = match cut {
			Cut::PayloadVerified => {
				let leaf = sidecar_path.file_name().expect("fixture sidecar leaf");
				let absent = fixture
					.directory
					.read_snapshot(leaf, MAX_BYTES)
					.expect_err("payload cut must precede sidecar");
				assert_eq!(absent.kind(), io::ErrorKind::NotFound);
				None
			}
			Cut::SidecarVerified => Some(fixture.read_leaf(&sidecar_path)?),
		};
		Ok(Self { payload, sidecar })
	}

	pub(super) fn verify_against(&self, previous: &Self) {
		assert_same_snapshot(&self.payload, &previous.payload);
		match (&self.sidecar, &previous.sidecar) {
			(Some(current), Some(previous)) => assert_same_snapshot(current, previous),
			(None, None) => {}
			_ => panic!("the interrupted sidecar presence changed"),
		}
	}
}

pub(super) fn assert_same_snapshot(current: &FileSnapshot, previous: &FileSnapshot) {
	assert_eq!(current.fingerprint(), previous.fingerprint());
	assert_eq!(current.bytes(), previous.bytes());
}

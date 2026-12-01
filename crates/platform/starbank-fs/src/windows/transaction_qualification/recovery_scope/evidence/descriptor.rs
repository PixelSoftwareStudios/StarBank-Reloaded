//! Bounded and canonical descriptor for private unnamed-stream evidence.

use std::{ffi::OsStr, os::windows::ffi::OsStrExt as _};

use serde::{Deserialize, Serialize};

use super::AttemptId;
use crate::{
	Fingerprint, StorageError,
	windows::{Identity, create::validate_reopenable_leaf},
};

pub(super) const DESCRIPTOR_LIMIT: usize = 4 * 1024;
const DESCRIPTOR_VERSION: u8 = 1;

#[derive(Debug)]
pub(super) enum FormatError {
	InvalidJson,
	UnsupportedVersion,
	TooLarge,
	NonCanonical,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Descriptor {
	version: u8,
	pub(super) attempt: AttemptId,
	recovery: NativeId,
	target: OpeningTarget,
	pub(super) opening: CopyBinding,
	pub(super) prepared: CopyBinding,
}

impl Descriptor {
	pub(super) fn new(
		attempt: AttemptId,
		recovery: Identity,
		target: OpeningTarget,
		opening: CopyBinding,
		prepared: CopyBinding,
	) -> Self {
		Self {
			version: DESCRIPTOR_VERSION,
			attempt,
			recovery: recovery.into(),
			target,
			opening,
			prepared,
		}
	}

	pub(super) fn encode(&self) -> Result<Vec<u8>, FormatError> {
		let bytes = serde_json::to_vec(self).map_err(|_| FormatError::InvalidJson)?;
		if bytes.len() > DESCRIPTOR_LIMIT {
			return Err(FormatError::TooLarge);
		}
		Ok(bytes)
	}

	pub(super) fn decode(bytes: &[u8]) -> Result<Self, FormatError> {
		if bytes.len() > DESCRIPTOR_LIMIT {
			return Err(FormatError::TooLarge);
		}
		let descriptor: Self =
			serde_json::from_slice(bytes).map_err(|_| FormatError::InvalidJson)?;
		if descriptor.version != DESCRIPTOR_VERSION {
			return Err(FormatError::UnsupportedVersion);
		}
		if descriptor.encode()? != bytes {
			return Err(FormatError::NonCanonical);
		}
		Ok(descriptor)
	}

	pub(super) fn require_bound(
		&self,
		attempt: AttemptId,
		recovery: Identity,
		target: &OpeningTarget,
		descriptor: &Fingerprint,
	) -> Result<(), StorageError> {
		let document_id = NativeId::from(descriptor.windows.file.identity);
		if self.attempt != attempt
			|| self.recovery != recovery.into()
			|| self.target != *target
			|| descriptor.windows.directory != recovery
			|| !document_id.on_volume(recovery)
			|| !self.opening.id.on_volume(recovery)
			|| !self.prepared.id.on_volume(recovery)
			|| self.opening.id == self.prepared.id
			|| document_id == self.opening.id
			|| document_id == self.prepared.id
			|| self.opening.id == self.target.file
			|| self.prepared.id == self.target.file
			|| document_id == self.target.file
			|| self.opening.len != self.target.len
			|| self.opening.sha256 != self.target.sha256
		{
			return Err(StorageError::Conflict);
		}
		Ok(())
	}
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeId {
	volume: u64,
	id: [u8; 16],
}

impl From<Identity> for NativeId {
	fn from(native: Identity) -> Self {
		Self {
			volume: native.volume,
			id: native.file_id,
		}
	}
}

impl NativeId {
	fn on_volume(self, directory: Identity) -> bool {
		self.volume == directory.volume && self.id != [0; 16]
	}
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OpeningTarget {
	parent: NativeId,
	file: NativeId,
	leaf: Vec<u16>,
	len: u64,
	attributes: u32,
	created: i64,
	modified: i64,
	changed: i64,
	sha256: [u8; 32],
}

impl OpeningTarget {
	pub(super) fn new(expected: &Fingerprint, parent: Identity) -> Result<Self, StorageError> {
		let observed = &expected.windows;
		let file = &observed.file;
		if observed.directory != parent || !NativeId::from(file.identity).on_volume(parent) {
			return Err(StorageError::Conflict);
		}
		validate_reopenable_leaf(&observed.name)?;
		Ok(Self {
			parent: parent.into(),
			file: file.identity.into(),
			leaf: observed.name.encode_wide().collect(),
			len: file.len,
			attributes: file.attributes,
			created: file.created,
			modified: file.modified,
			changed: file.changed,
			sha256: *expected.sha256(),
		})
	}
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CopyBinding {
	id: NativeId,
	len: u64,
	sha256: [u8; 32],
}

impl CopyBinding {
	pub(super) fn from_fingerprint(file: &Fingerprint) -> Self {
		Self {
			id: file.windows.file.identity.into(),
			len: file.windows.file.len,
			sha256: *file.sha256(),
		}
	}

	pub(super) fn bounded_length(&self, max_bytes: usize) -> Result<usize, StorageError> {
		usize::try_from(self.len)
			.ok()
			.filter(|len| *len <= max_bytes)
			.ok_or(StorageError::TooLarge { max_bytes })
	}
}

pub(super) fn expected_name(fingerprint: &Fingerprint, directory: Identity, leaf: &OsStr) -> bool {
	fingerprint.windows.directory == directory && fingerprint.windows.name == leaf
}

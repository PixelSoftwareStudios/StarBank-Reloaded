//! Bounded fixture authorization and exact-role frames; no handles or pointers cross pipes.

use cap_primitives::fs::{OpenOptions, OpenOptionsExt as _};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
	error::Error,
	ffi::{OsStr, OsString},
	io::{self, Read as _, Write as _},
	path::{Path, PathBuf},
};

use super::{
	BANK_NAME, BEFORE, DirectoryScope, FileSnapshot, Identity, NO_REPARSE_OR_RECALL, TxTarget,
};

pub(super) const ROOT_PREFIX: &str = "starbank-txf-mapping-";
pub(super) const SOURCE_DIRECTORY: &str = "Source";
pub(super) const AUTHORIZATION: &str = "MappedWriterAuthorization.json";
pub(super) const FIXTURE_ENV: &str = "STARBANK_TXF_MAPPING_FIXTURE";
pub(super) const NONCE_ENV: &str = "STARBANK_TXF_MAPPING_NONCE";
pub(super) const FRAME_PREFIX: &str = "STARBANK_TXF_MAPPING ";
pub(super) const START_BYTE: u8 = b'S';
pub(super) const CONTROL_BYTE: u8 = b'C';
pub(super) const RELEASE_BYTE: u8 = b'R';
pub(super) const MAX_FRAME_BYTES: usize = 1_024;
const NONCE_BYTES: usize = 16;
type Nonce = [u8; NONCE_BYTES];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Case {
	Control,
	Trial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct FileId {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
	StarbankOwnedWritableMappingV1,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Authorization {
	kind: Kind,
	pub(super) nonce: Nonce,
	pub(super) case: Case,
	root: FileId,
	parent: FileId,
	source: FileId,
	length: usize,
	sha256: [u8; 32],
}

impl Authorization {
	pub(super) fn create(root: Identity, case: Case, opening: &FileSnapshot) -> io::Result<Self> {
		let mut nonce = [0; NONCE_BYTES];
		getrandom::fill(&mut nonce).map_err(|error| io::Error::other(error.to_string()))?;
		Ok(Self {
			kind: Kind::StarbankOwnedWritableMappingV1,
			nonce,
			case,
			root: root.into(),
			parent: opening.fingerprint().windows.directory.into(),
			source: opening.fingerprint().windows.file.identity.into(),
			length: opening.bytes().len(),
			sha256: *opening.fingerprint().sha256(),
		})
	}
	pub(super) fn target(&self, root: &Path) -> io::Result<TxTarget> {
		let target = TxTarget::open(&root.join(SOURCE_DIRECTORY).join(BANK_NAME))
			.map_err(io::Error::other)?;
		if FileId::from(target.scope.identity) != self.parent
			|| FileId::from(Identity::read(&target.bridge).map_err(io::Error::other)?)
				!= self.source
		{
			return Err(io::Error::other(
				"mapped fixture source/parent identity differs",
			));
		}
		let opening = target.snapshot(&target.bridge).map_err(io::Error::other)?;
		if opening.bytes() != BEFORE
			|| opening.bytes().len() != self.length
			|| opening.fingerprint().sha256() != &self.sha256
		{
			return Err(io::Error::other(
				"mapped fixture source bytes differ from authorization",
			));
		}
		let names = cap_primitives::fs::read_base_dir(&target.scope.parent)?
			.take(2)
			.map(|entry| entry.map(|entry| entry.file_name()))
			.collect::<Result<Vec<_>, _>>()?;
		if names != [OsString::from(BANK_NAME)] {
			return Err(io::Error::other("mapped fixture source entries differ"));
		}
		Ok(target)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Role {
	MappingReady,
	ControlReleased,
	TrialReleased,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Frame {
	pub(super) authorization: Authorization,
	pub(super) role: Role,
}

pub(super) fn environment() -> io::Result<(PathBuf, Nonce)> {
	let root = std::env::var_os(FIXTURE_ENV)
		.map(PathBuf::from)
		.ok_or_else(|| io::Error::other("mapped child requires its owned fixture"))?;
	if !root.is_absolute()
		|| !root
			.file_name()
			.and_then(OsStr::to_str)
			.is_some_and(|name| name.starts_with(ROOT_PREFIX))
	{
		return Err(io::Error::other("mapped child fixture name is invalid"));
	}
	let encoded = std::env::var(NONCE_ENV).map_err(io::Error::other)?;
	if encoded.len() != NONCE_BYTES * 2 {
		return Err(io::Error::other("mapped child nonce length invalid"));
	}
	let mut nonce = [0; NONCE_BYTES];
	hex::decode_to_slice(encoded, &mut nonce)
		.map_err(|error| io::Error::other(error.to_string()))?;
	gate(START_BYTE)?;
	Ok((root, nonce))
}

pub(super) fn admit(root: &Path, nonce: Nonce) -> io::Result<Authorization> {
	if root.canonicalize()? != root {
		return Err(io::Error::other("mapped fixture root must be canonical"));
	}
	let scope = DirectoryScope::open_parent(root).map_err(io::Error::other)?;
	let authorization: Authorization = read_json(&scope)?;
	if authorization.nonce != nonce || FileId::from(scope.identity) != authorization.root {
		return Err(io::Error::other("mapped fixture root/nonce mismatch"));
	}
	let mut entries = cap_primitives::fs::read_base_dir(&scope.parent)?
		.take(3)
		.map(|entry| entry.map(|entry| entry.file_name()))
		.collect::<Result<Vec<_>, _>>()?;
	entries.sort_unstable();
	let mut expected = [
		OsString::from(AUTHORIZATION),
		OsString::from(SOURCE_DIRECTORY),
	];
	expected.sort_unstable();
	if entries != expected {
		return Err(io::Error::other("mapped fixture root entries differ"));
	}
	Ok(authorization)
}

fn read_json<T: DeserializeOwned>(scope: &DirectoryScope) -> io::Result<T> {
	let file = scope
		.open_file(OsStr::new(AUTHORIZATION))
		.map_err(io::Error::other)?;
	let before = crate::windows::Observation::read(&file).map_err(io::Error::other)?;
	let bytes = crate::windows::read_file_bytes(&file, &before, MAX_FRAME_BYTES)
		.map_err(io::Error::other)?;
	serde_json::from_slice(&bytes).map_err(io::Error::other)
}

pub(super) fn write_authorization(root: &Path, authorization: &Authorization) -> io::Result<()> {
	let bytes = serde_json::to_vec(authorization).map_err(io::Error::other)?;
	if bytes.len() > MAX_FRAME_BYTES {
		return Err(io::Error::other(
			"mapped fixture authorization exceeds bound",
		));
	}
	let scope = DirectoryScope::open_parent(root).map_err(io::Error::other)?;
	if FileId::from(scope.identity) != authorization.root {
		return Err(io::Error::other(
			"mapped fixture authorization parent changed",
		));
	}
	let mut options = OpenOptions::new();
	options
		.write(true)
		.create_new(true)
		.custom_flags(NO_REPARSE_OR_RECALL);
	let mut file = cap_primitives::fs::open(&scope.parent, Path::new(AUTHORIZATION), &options)?;
	file.write_all(&bytes)?;
	file.sync_all()
}

pub(super) fn gate(expected: u8) -> io::Result<()> {
	let mut byte = [0];
	io::stdin().lock().read_exact(&mut byte)?;
	if byte != [expected] {
		return Err(io::Error::other(
			"mapped child received the wrong phase gate",
		));
	}
	Ok(())
}

pub(super) fn emit(authorization: &Authorization, role: Role) -> io::Result<()> {
	let json = serde_json::to_string(&Frame {
		authorization: authorization.clone(),
		role,
	})
	.map_err(io::Error::other)?;
	if json.len() > MAX_FRAME_BYTES {
		return Err(io::Error::other("mapped child frame exceeds bound"));
	}
	let mut output = io::stdout().lock();
	writeln!(output, "{FRAME_PREFIX}{json}")?;
	output.flush()
}

pub(super) fn reduced<T: Send>(
	action: impl FnOnce() -> Result<T, Box<dyn Error>> + Send,
) -> io::Result<T> {
	let mut result = None;
	super::with_reduced_token(|| {
		result = Some(action()?);
		Ok(())
	})?;
	result.ok_or_else(|| io::Error::other("mapped fixture reduced actor omitted result"))
}

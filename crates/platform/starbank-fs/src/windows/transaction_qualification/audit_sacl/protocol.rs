//! Bounded exact-role fixture authorization; audit SID/ACL bytes never cross pipes.
use super::{
	BANK_NAME, BEFORE, DirectoryScope, FileSnapshot, Identity, NO_REPARSE_OR_RECALL, TxTarget,
};
use cap_primitives::fs::{OpenOptions, OpenOptionsExt as _};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
	error::Error,
	ffi::{OsStr, OsString},
	io::{self, Read as _, Write as _},
	path::{Path, PathBuf},
};
pub(super) const ROOT_PREFIX: &str = "starbank-txf-sacl-";
pub(super) const SOURCE_DIRECTORY: &str = "Bank";
pub(super) const AUTHORIZATION: &str = "SaclAuthorization.json";
pub(super) const WRITER_AUTHORIZATION: &str = "SaclWriterAuthorization.json";
pub(super) const FIXTURE_ENV: &str = "STARBANK_TXF_SACL_FIXTURE";
pub(super) const NONCE_ENV: &str = "STARBANK_TXF_SACL_NONCE";
pub(super) const FRAME_PREFIX: &str = "STARBANK_TXF_SACL ";
pub(super) const START_BYTE: u8 = b'S';
pub(super) const OBSERVE_BYTE: u8 = b'O';
pub(super) const MAX_FRAME_BYTES: usize = 1_024;
pub(super) const NONCE_BYTES: usize = 16;
pub(super) type Nonce = [u8; NONCE_BYTES];
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Case {
	Commit,
	Rollback,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct FileId {
	volume: u64,
	id: [u8; 16],
}
impl From<Identity> for FileId {
	fn from(id: Identity) -> Self {
		Self {
			volume: id.volume,
			id: id.file_id,
		}
	}
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
	StarbankOwnedAuditSaclV1,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Authorization {
	kind: Kind,
	pub(super) nonce: Nonce,
	pub(super) case: Case,
	root: FileId,
	parent: FileId,
	source: FileId,
}
impl Authorization {
	pub(super) fn new(
		nonce: Nonce,
		case: Case,
		root: Identity,
		target: &TxTarget,
	) -> io::Result<Self> {
		Ok(Self {
			kind: Kind::StarbankOwnedAuditSaclV1,
			nonce,
			case,
			root: root.into(),
			parent: target.scope.identity.into(),
			source: Identity::read(&target.bridge)
				.map_err(io::Error::other)?
				.into(),
		})
	}
	pub(super) fn target(&self, root: &Path) -> io::Result<TxTarget> {
		let target = TxTarget::open(&root.join(SOURCE_DIRECTORY).join(BANK_NAME))
			.map_err(io::Error::other)?;
		if FileId::from(target.scope.identity) != self.parent
			|| FileId::from(Identity::read(&target.bridge).map_err(io::Error::other)?)
				!= self.source
		{
			return Err(io::Error::other("audit source/parent identity changed"));
		}
		let names = cap_primitives::fs::read_base_dir(&target.scope.parent)?
			.take(2)
			.map(|entry| entry.map(|entry| entry.file_name()))
			.collect::<Result<Vec<_>, _>>()?;
		if names != [OsString::from(BANK_NAME)] {
			return Err(io::Error::other("audit source parent differs from fixture"));
		}
		Ok(target)
	}
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Stamp {
	length: u64,
	attributes: u32,
	created: i64,
	modified: i64,
	changed: i64,
	sha256: [u8; 32],
}
impl Stamp {
	pub(super) fn of(snapshot: &FileSnapshot) -> Self {
		let native = &snapshot.fingerprint().windows.file;
		Self {
			length: native.len,
			attributes: native.attributes,
			created: native.created,
			modified: native.modified,
			changed: native.changed,
			sha256: *snapshot.fingerprint().sha256(),
		}
	}
	pub(super) fn require_bytes(&self, bytes: &[u8]) -> io::Result<()> {
		use sha2::{Digest as _, Sha256};
		if self.length != bytes.len() as u64
			|| self.sha256 != <[u8; 32]>::from(Sha256::digest(bytes))
		{
			return Err(io::Error::other("audit frame byte length/digest mismatch"));
		}
		Ok(())
	}
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Role {
	ObserverSeeded,
	WriterCommitted,
	WriterRolledBack,
	ObserverVerified,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Frame {
	pub(super) authorization: Authorization,
	pub(super) role: Role,
	pub(super) stamp: Stamp,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WriterAuthorization {
	pub(super) authorization: Authorization,
	pub(super) opening: Stamp,
}

pub(super) fn environment() -> io::Result<(PathBuf, Nonce)> {
	let root = std::env::var_os(FIXTURE_ENV)
		.map(PathBuf::from)
		.ok_or_else(|| io::Error::other("audit child requires owned fixture"))?;
	if !root
		.file_name()
		.and_then(OsStr::to_str)
		.is_some_and(|name| name.starts_with(ROOT_PREFIX))
	{
		return Err(io::Error::other("audit fixture root prefix invalid"));
	}
	let encoded = std::env::var(NONCE_ENV).map_err(io::Error::other)?;
	if encoded.len() != NONCE_BYTES * 2 {
		return Err(io::Error::other("audit nonce length invalid"));
	}
	let mut nonce = [0; NONCE_BYTES];
	hex::decode_to_slice(encoded, &mut nonce)
		.map_err(|error| io::Error::other(error.to_string()))?;
	gate(START_BYTE)?;
	Ok((root, nonce))
}
pub(super) fn gate(expected: u8) -> io::Result<()> {
	let mut byte = [0];
	io::stdin().lock().read_exact(&mut byte)?;
	if byte != [expected] {
		return Err(io::Error::other("audit child received wrong phase gate"));
	}
	Ok(())
}
pub(super) fn admit(root: &Path, nonce: Nonce) -> io::Result<Authorization> {
	if root.canonicalize()? != root {
		return Err(io::Error::other("audit fixture root must be canonical"));
	}
	let scope = DirectoryScope::open_parent(root).map_err(io::Error::other)?;
	let auth: Authorization = read_json(&scope, AUTHORIZATION)?;
	if auth.nonce != nonce || FileId::from(scope.identity) != auth.root {
		return Err(io::Error::other("audit root/nonce authorization mismatch"));
	}
	let allowed = [AUTHORIZATION, WRITER_AUTHORIZATION, SOURCE_DIRECTORY];
	for (index, entry) in cap_primitives::fs::read_base_dir(&scope.parent)?.enumerate() {
		let name = entry?.file_name();
		if index == allowed.len() || !allowed.iter().any(|allowed| name == OsStr::new(allowed)) {
			return Err(io::Error::other("unexpected audit fixture root entry"));
		}
	}
	Ok(auth)
}
pub(super) fn read_writer(root: &Path, auth: &Authorization) -> io::Result<Stamp> {
	let scope = DirectoryScope::open_parent(root).map_err(io::Error::other)?;
	if FileId::from(scope.identity) != auth.root {
		return Err(io::Error::other("audit writer root identity changed"));
	}
	let writer: WriterAuthorization = read_json(&scope, WRITER_AUTHORIZATION)?;
	if &writer.authorization != auth {
		return Err(io::Error::other("audit writer role authorization mismatch"));
	}
	writer.opening.require_bytes(BEFORE)?;
	Ok(writer.opening)
}
fn read_json<T: DeserializeOwned>(scope: &DirectoryScope, name: &str) -> io::Result<T> {
	let file = scope
		.open_file(OsStr::new(name))
		.map_err(io::Error::other)?;
	let before = crate::windows::Observation::read(&file).map_err(io::Error::other)?;
	let bytes = crate::windows::read_file_bytes(&file, &before, MAX_FRAME_BYTES)
		.map_err(io::Error::other)?;
	serde_json::from_slice(&bytes).map_err(io::Error::other)
}
pub(super) fn write_json(
	root: &Path,
	auth: &Authorization,
	name: &str,
	value: &impl Serialize,
) -> io::Result<()> {
	let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
	if bytes.len() > MAX_FRAME_BYTES {
		return Err(io::Error::other("audit authorization exceeds bound"));
	}
	let scope = DirectoryScope::open_parent(root).map_err(io::Error::other)?;
	if FileId::from(scope.identity) != auth.root {
		return Err(io::Error::other("audit authorization parent changed"));
	}
	let mut options = OpenOptions::new();
	options
		.write(true)
		.create_new(true)
		.custom_flags(NO_REPARSE_OR_RECALL);
	let mut file = cap_primitives::fs::open(&scope.parent, Path::new(name), &options)?;
	file.write_all(&bytes)?;
	file.sync_all()
}
pub(super) fn emit(frame: &Frame) -> io::Result<()> {
	let json = serde_json::to_string(frame).map_err(io::Error::other)?;
	if json.len() > MAX_FRAME_BYTES {
		return Err(io::Error::other("audit child frame exceeds bound"));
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
	result.ok_or_else(|| io::Error::other("audit reduced actor omitted result"))
}

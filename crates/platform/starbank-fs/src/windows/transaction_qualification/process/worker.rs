//! Exact ignored child entry. No writes occur until parent START and fixture admission.
use super::super::{handle, seek_start};
use super::{
	AFTER, Authorization, BANK_NAME, BEFORE, DirectoryScope, FIXTURE_ENV, FRAME_PREFIX, FileId,
	Identity, MARKER, MAX_FRAME_BYTES, NONCE_BYTES, NONCE_ENV, Nonce, OPENING_ARTIFACT,
	PREPARED_ARTIFACT, Phase, ROOT_PREFIX, ReadyFrame, SOURCE_DIRECTORY, START_BYTE, TxTarget, at,
	names, snapshot_file, with_reduced_token,
};
use sha2::{Digest as _, Sha256};
use std::{
	error::Error,
	ffi::OsString,
	io::{self, Read as _, Seek as _, Write as _},
	path::PathBuf,
};

#[test]
#[ignore = "internal child: requires parent-created marker, nonce, assigned job and stdin START gate"]
fn transaction_process_worker() -> Result<(), Box<dyn Error>> {
	let root = std::env::var_os(FIXTURE_ENV)
		.map(PathBuf::from)
		.ok_or_else(|| io::Error::other("transaction worker requires an owned fixture"))?;
	if !root
		.file_name()
		.and_then(|name| name.to_str())
		.is_some_and(|name| name.starts_with(ROOT_PREFIX))
	{
		return Err(io::Error::other("transaction worker fixture prefix is invalid").into());
	}
	let encoded = std::env::var(NONCE_ENV)?;
	if encoded.len() != NONCE_BYTES * 2 {
		return Err(io::Error::other("invalid transaction nonce length").into());
	}
	let mut nonce: Nonce = [0; NONCE_BYTES];
	hex::decode_to_slice(encoded, &mut nonce)
		.map_err(|error| io::Error::other(error.to_string()))?;
	let mut start = [0];
	io::stdin().lock().read_exact(&mut start)?;
	if start != [START_BYTE] {
		return Err(io::Error::other("invalid transaction START gate").into());
	}
	// Process creation does not stand in for reduced-token admission in this new process.
	with_reduced_token(move || {
		if at("child canonicalize owned root", root.canonicalize())? != root {
			return Err(io::Error::other("transaction root must be canonical").into());
		}
		let scope = at("child open held root", DirectoryScope::open_parent(&root))?;
		let marker = at(
			"child relative open marker",
			scope.open_file(std::ffi::OsStr::new(MARKER)),
		)?;
		let marker = snapshot_file(
			&marker,
			&scope,
			std::ffi::OsStr::new(MARKER),
			MAX_FRAME_BYTES,
		)?;
		let authorization: Authorization = serde_json::from_slice(marker.bytes())?;
		let mut expected_names = [
			MARKER,
			SOURCE_DIRECTORY,
			OPENING_ARTIFACT,
			PREPARED_ARTIFACT,
		]
		.map(OsString::from);
		expected_names.sort();
		if authorization.nonce != nonce
			|| at("child enumerate held root", names(&scope))? != expected_names
			|| authorization.original_sha256 != <[u8; 32]>::from(Sha256::digest(BEFORE))
			|| authorization.prepared_sha256 != <[u8; 32]>::from(Sha256::digest(AFTER))
		{
			return Err(io::Error::other("transaction worker authorization failed").into());
		}
		let target = at(
			"child open held source",
			TxTarget::open(&root.join(SOURCE_DIRECTORY).join(BANK_NAME)),
		)?;
		if FileId::from(target.scope.identity) != authorization.parent
			|| FileId::from(Identity::read(&target.bridge)?) != authorization.source
			|| at("child enumerate held source parent", names(&target.scope))?
				!= [OsString::from(BANK_NAME)]
		{
			return Err(io::Error::other("transaction worker source binding failed").into());
		}
		let opening = at(
			"child read opening snapshot",
			target.snapshot(&target.bridge),
		)?;
		if opening.bytes() != BEFORE
			|| opening.fingerprint().sha256() != &authorization.original_sha256
		{
			return Err(io::Error::other("transaction worker opening bytes changed").into());
		}
		let transaction = at(
			"child begin untimed transaction",
			handle::Transaction::begin_process_cut(),
		)?;
		let mut writer = at(
			"child admit transactional writer",
			target.checked_writer(&transaction, opening.fingerprint()),
		)?;
		at("child seek transactional writer", seek_start(&writer))?;
		at("child transactional write", writer.write_all(AFTER))?;
		assert_eq!(writer.stream_position()?, AFTER.len() as u64);
		at("child transactional EOF", handle::finish_at_cursor(&writer))?;
		at("child flush transactional writer", writer.sync_all())?;
		assert_eq!(target.snapshot(&writer)?.bytes(), AFTER);
		assert_eq!(target.snapshot(&target.bridge)?.bytes(), BEFORE);
		drop(writer);
		match authorization.phase {
			Phase::WriterClosedUncommitted => pause(&target, &authorization)?,
			Phase::CommittedBeforeStrictRead => {
				at("child commit transaction", transaction.commit())?;
				pause(&target, &authorization)?;
			}
		}
		Err(io::Error::other("transaction child unexpectedly resumed").into())
	})?;
	Ok(())
}

fn pause(target: &TxTarget, authorization: &Authorization) -> Result<(), Box<dyn Error>> {
	let current = target.snapshot(&target.bridge)?;
	let expected = match authorization.phase {
		Phase::WriterClosedUncommitted => BEFORE,
		Phase::CommittedBeforeStrictRead => AFTER,
	};
	assert_eq!(current.bytes(), expected);
	let frame = ReadyFrame {
		nonce: authorization.nonce,
		phase: authorization.phase,
		parent: FileId::from(target.scope.identity),
		source: FileId::from(Identity::read(&target.bridge)?),
		len: current.bytes().len() as u64,
		sha256: *current.fingerprint().sha256(),
	};
	let encoded = serde_json::to_string(&frame)?;
	if encoded.len() > MAX_FRAME_BYTES {
		return Err(io::Error::other("transaction frame exceeds bound").into());
	}
	let mut output = io::stdout().lock();
	writeln!(output, "{FRAME_PREFIX}{encoded}")?;
	output.flush()?;
	drop(output);
	// The parent keeps stdin open without sending a resume byte until kill and reap.
	let mut unexpected = [0];
	io::stdin().lock().read_exact(&mut unexpected)?;
	Err(io::Error::other("transaction worker checkpoint resumed instead of process death").into())
}

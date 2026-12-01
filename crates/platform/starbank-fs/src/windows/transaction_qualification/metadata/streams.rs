//! Bounded NTFS stream fixture with exact counted names and independent payload checks.

use std::{
	fs::{File, OpenOptions},
	io::{self, Read, Write},
	os::windows::fs::OpenOptionsExt as _,
	path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::windows::{
	Identity, NO_REPARSE_OR_RECALL, Observation,
	stream_qualification::{Stream, query_streams},
};

use super::super::{MAX_BYTES, handle::VolumePath};

const UNNAMED: &str = "::$DATA";
const NAMED: [(&str, &[u8]); 3] = [
	(":Bank Binary:$DATA", b"\0\xffNTFS\0\xa3"),
	(":Bank É 二 🙂:$DATA", b"unicode stream name"),
	(":Bank Empty:$DATA", b""),
];

#[derive(Debug, PartialEq, Eq)]
pub(super) struct StreamSnapshot(Vec<NamedStream>);

#[derive(Debug, PartialEq, Eq)]
struct NamedStream {
	name: Vec<u16>,
	size: u64,
	sha256: [u8; 32],
}

/// Seeds only the listed stream names on the held owned NTFS fixture.
/// The caller retains a no-delete unnamed handle and its whole directory scope.
pub(super) fn seed(source: &File) -> io::Result<()> {
	let identity = Observation::read(source)
		.map_err(io::Error::other)?
		.identity;
	let volume_path = VolumePath::from_handle(source).map_err(io::Error::other)?;
	for (name, bytes) in NAMED {
		let mut stream = open_named(&volume_path.path, identity, name, true)?;
		stream.write_all(bytes)?;
		stream.sync_all()?;
	}
	Ok(())
}

/// Captures every named stream on the held source, with both exact inventory checks.
/// The caller retains the no-delete source and directory scope through the whole read.
pub(super) fn read(source: &File) -> io::Result<StreamSnapshot> {
	let before = Observation::read(source).map_err(io::Error::other)?;
	let source_path = VolumePath::from_handle(source).map_err(io::Error::other)?;
	let observed = inventory(source)?;
	if observed.len() != NAMED.len() + 1 {
		return Err(invalid(
			"fixture stream inventory is incomplete or unexpected",
		));
	}
	check_entry(&observed, UNNAMED, before.len)?;
	let mut streams = Vec::with_capacity(NAMED.len());
	for (name, expected) in NAMED {
		let entry = check_entry(&observed, name, expected.len() as u64)?;
		let mut bytes = Vec::new();
		open_named(&source_path.path, before.identity, name, false)?
			.take(MAX_BYTES as u64 + 1)
			.read_to_end(&mut bytes)?;
		if bytes != expected {
			return Err(invalid("fixture named stream bytes differ"));
		}
		streams.push(NamedStream {
			name: entry.name.clone(),
			size: entry.size,
			sha256: Sha256::digest(&bytes).into(),
		});
	}
	if inventory(source)? != observed
		|| Observation::read(source).map_err(io::Error::other)? != before
	{
		return Err(invalid("fixture streams changed during observation"));
	}
	Ok(StreamSnapshot(streams))
}

fn inventory(source: &File) -> io::Result<Vec<Stream>> {
	let mut entries = query_streams(source)?;
	entries.sort_unstable_by(|left, right| left.name.cmp(&right.name));
	Ok(entries)
}

fn check_entry<'a>(entries: &'a [Stream], name: &str, size: u64) -> io::Result<&'a Stream> {
	let mut matching = entries
		.iter()
		.filter(|entry| entry.name.iter().copied().eq(name.encode_utf16()));
	match (matching.next(), matching.next()) {
		(Some(entry), None) if entry.size == size => Ok(entry),
		_ => Err(invalid(
			"fixture stream inventory differs in name, count, or length",
		)),
	}
}

fn open_named(path: &Path, identity: Identity, name: &str, create: bool) -> io::Result<File> {
	// The volume-GUID spelling originates from the held source. The caller keeps its
	// leaf and all ancestors pinned, and our suffix is one exact synthetic ADS name.
	let mut native = path.as_os_str().to_os_string();
	native.push(name);
	let file = OpenOptions::new()
		.read(!create)
		.write(create)
		.create_new(create)
		.share_mode(FILE_SHARE_READ)
		.custom_flags(NO_REPARSE_OR_RECALL)
		.open(PathBuf::from(native))?;
	if Identity::read(&file).map_err(io::Error::other)? != identity {
		return Err(invalid("fixture stream does not belong to the held bank"));
	}
	Ok(file)
}

fn invalid(reason: &'static str) -> io::Error {
	io::Error::new(io::ErrorKind::InvalidData, reason)
}

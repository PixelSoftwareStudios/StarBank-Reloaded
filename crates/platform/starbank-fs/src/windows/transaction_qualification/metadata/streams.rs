//! Bounded NTFS stream fixture with exact counted names and independent payload checks.

mod transacted;
pub(super) use transacted::read as read_transacted;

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
pub(in crate::windows::transaction_qualification) const BINARY_STREAM_SUFFIX: &str =
	":Bank Binary:$DATA";
pub(in crate::windows::transaction_qualification) const BINARY_STREAM_BYTES: &[u8] =
	b"\0\xffNTFS\0\xa3";
pub(in crate::windows::transaction_qualification) const BINARY_MARKER_BYTE: u8 = b'!';
const MARKED_BINARY_BYTES: &[u8] = b"!\xffNTFS\0\xa3";
const NAMED: [(&str, &[u8]); 3] = [
	(BINARY_STREAM_SUFFIX, BINARY_STREAM_BYTES),
	(":Bank É 二 🙂:$DATA", b"unicode stream name"),
	(":Bank Empty:$DATA", b""),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StreamSnapshot(Vec<NamedStream>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct NamedStream {
	name: Vec<u16>,
	size: u64,
	sha256: [u8; 32],
}

impl StreamSnapshot {
	pub(super) fn with_binary_marker(&self) -> io::Result<Self> {
		let mut expected = self.clone();
		let stream = expected
			.0
			.iter_mut()
			.find(|stream| {
				stream
					.name
					.iter()
					.copied()
					.eq(BINARY_STREAM_SUFFIX.encode_utf16())
			})
			.ok_or_else(|| invalid("the binary fixture stream is absent"))?;
		if stream.size != BINARY_STREAM_BYTES.len() as u64
			|| stream.sha256 != <[u8; 32]>::from(Sha256::digest(BINARY_STREAM_BYTES))
		{
			return Err(invalid("the original binary fixture stream differs"));
		}
		stream.sha256 = Sha256::digest(MARKED_BINARY_BYTES).into();
		Ok(expected)
	}
}

#[derive(Clone, Copy)]
pub(in crate::windows::transaction_qualification) enum BinaryStreamExpectation {
	Original,
	Marked,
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
	read_with_binary_marker(source, BinaryStreamExpectation::Original)
}

/// Changes only the fixed binary fixture's expected first byte, retaining all bounds.
pub(super) fn read_with_binary_marker(
	source: &File,
	binary: BinaryStreamExpectation,
) -> io::Result<StreamSnapshot> {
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
		let expected =
			if name == BINARY_STREAM_SUFFIX && matches!(binary, BinaryStreamExpectation::Marked) {
				MARKED_BINARY_BYTES
			} else {
				expected
			};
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

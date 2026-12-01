//! Exact counted ADS reads through the writer's same owned KTM transaction.

#![forbid(unsafe_code)]

use std::{error::Error, fmt, fs::File, io, io::Read as _};

use sha2::{Digest as _, Sha256};

use super::super::super::handle::Transaction;
use super::{NAMED, NamedStream, StreamSnapshot, UNNAMED, VolumePath, check_entry, inventory};
use crate::StorageError;
use crate::windows::{Identity, Observation};

#[derive(Clone, Copy, Debug)]
enum Stage {
	SourceBefore,
	HeldVolumePath,
	InventoryBefore,
	InventoryShape,
	NamedPath { index: usize },
	NamedOpenWin32 { index: usize },
	NamedIdentity { index: usize },
	NamedRead { index: usize },
	NamedPayload { index: usize },
	InventoryAfter,
	SourceAfter,
}

impl fmt::Display for Stage {
	fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::NamedPath { index } => write!(output, "NamedPath[{index}]"),
			Self::NamedOpenWin32 { index } => write!(output, "NamedOpenWin32[{index}]"),
			Self::NamedIdentity { index } => write!(output, "NamedIdentity[{index}]"),
			Self::NamedRead { index } => write!(output, "NamedRead[{index}]"),
			Self::NamedPayload { index } => write!(output, "NamedPayload[{index}]"),
			stage => write!(output, "{stage:?}"),
		}
	}
}

#[derive(Debug)]
struct ReadError {
	stage: Stage,
	source: io::Error,
}

impl fmt::Display for ReadError {
	fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(output, "same-KTM ADS {}: {}", self.stage, self.source)
	}
}

impl Error for ReadError {
	fn source(&self) -> Option<&(dyn Error + 'static)> {
		Some(&self.source)
	}
}

pub(in crate::windows::transaction_qualification::metadata) fn read(
	source: &File,
	transaction: &Transaction,
) -> io::Result<StreamSnapshot> {
	let before = Observation::read(source)
		.map_err(|error| staged(Stage::SourceBefore, io::Error::other(error)))?;
	let path = VolumePath::from_handle(source)
		.map_err(|error| staged(Stage::HeldVolumePath, io::Error::other(error)))?;
	// Keep the native query's actual ioError, including its existing NTSTATUS text.
	// Inventory errors are never parsed/relabelled as Win32 named-open refusals.
	let observed = inventory(source).map_err(|error| staged(Stage::InventoryBefore, error))?;
	if observed.len() != NAMED.len() + 1 {
		return Err(staged(
			Stage::InventoryShape,
			io::Error::other("unexpected complete stream count"),
		));
	}
	check_entry(&observed, UNNAMED, before.len)
		.map_err(|error| staged(Stage::InventoryShape, error))?;
	let mut streams = Vec::with_capacity(NAMED.len());
	for (index, (name, expected)) in NAMED.into_iter().enumerate() {
		let expected_len = u64::try_from(expected.len())
			.map_err(|error| staged(Stage::NamedPayload { index }, io::Error::other(error)))?;
		let entry = check_entry(&observed, name, expected_len)
			.map_err(|error| staged(Stage::InventoryShape, error))?;
		// Use the actual counted name that matched the complete inventory exactly.
		let mut stream = transaction
			.open_named_reader(&path, &entry.name)
			.map_err(|error| {
				let stage = if matches!(&error, StorageError::Io { .. }) {
					Stage::NamedOpenWin32 { index }
				} else {
					Stage::NamedPath { index }
				};
				staged(stage, io::Error::other(error))
			})?;
		if Identity::read(&stream)
			.map_err(|error| staged(Stage::NamedIdentity { index }, io::Error::other(error)))?
			!= before.identity
		{
			return Err(staged(
				Stage::NamedIdentity { index },
				io::Error::other("ADS belongs to another full file identity"),
			));
		}
		let limit = expected_len.checked_add(1).ok_or_else(|| {
			staged(
				Stage::NamedRead { index },
				io::Error::other("ADS read limit overflow"),
			)
		})?;
		let mut bytes = Vec::new();
		(&mut stream)
			.take(limit)
			.read_to_end(&mut bytes)
			.map_err(|error| staged(Stage::NamedRead { index }, error))?;
		let sha256: [u8; 32] = Sha256::digest(&bytes).into();
		if bytes != expected || sha256 != <[u8; 32]>::from(Sha256::digest(expected)) {
			return Err(staged(
				Stage::NamedPayload { index },
				io::Error::other("ADS exact length/bytes/SHA-256 differ"),
			));
		}
		if Identity::read(&stream)
			.map_err(|error| staged(Stage::NamedIdentity { index }, io::Error::other(error)))?
			!= before.identity
		{
			return Err(staged(
				Stage::NamedIdentity { index },
				io::Error::other("ADS identity changed during read"),
			));
		}
		drop(stream);
		streams.push(NamedStream {
			name: entry.name.clone(),
			size: entry.size,
			sha256,
		});
	}
	if inventory(source).map_err(|error| staged(Stage::InventoryAfter, error))? != observed {
		return Err(staged(
			Stage::InventoryAfter,
			io::Error::other("complete ADS inventory changed"),
		));
	}
	if Observation::read(source)
		.map_err(|error| staged(Stage::SourceAfter, io::Error::other(error)))?
		!= before
	{
		return Err(staged(
			Stage::SourceAfter,
			io::Error::other("source observation changed during ADS read"),
		));
	}
	Ok(StreamSnapshot(streams))
}

fn staged(stage: Stage, source: io::Error) -> io::Error {
	io::Error::new(source.kind(), ReadError { stage, source })
}

//! Ordinary stream handle belongs to its separately reduced actor through explicit close.

use std::{
	fs::{File, OpenOptions},
	io::{self, Read as _, Seek as _, SeekFrom, Write as _},
	os::windows::fs::OpenOptionsExt as _,
	path::Path,
	sync::mpsc::{self, Receiver, SyncSender},
	thread,
	time::Duration,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

use super::{BINARY_MARKER_BYTE, BINARY_STREAM_SUFFIX, StreamKind, TxTarget, conflict_code};
use crate::windows::{Identity, NO_REPARSE_OR_RECALL, rename_qualification::with_reduced_token};

// Shorter than the existing fifteen-second KTM timeout. A timeout never qualifies exclusion.
const GATE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_STREAM_BYTES: usize = super::super::MAX_BYTES;

#[derive(Clone, Copy)]
pub(super) enum Purpose {
	Control,
	Active,
}

#[derive(Debug)]
pub(super) enum WriteResult {
	Written,
	Refused(i32),
}

enum Command {
	Write(Purpose),
	Close,
	Stop,
}
enum Event {
	Opened(Vec<u8>),
	Written(WriteResult),
	Closed,
	Failed(io::Error),
}

pub(super) struct Client {
	commands: SyncSender<Command>,
	events: Receiver<Event>,
}

impl Client {
	pub(super) fn write_marker(&self, purpose: Purpose) -> io::Result<WriteResult> {
		self.send(Command::Write(purpose))?;
		match self.event()? {
			Event::Written(result) => Ok(result),
			_ => Err(io::Error::other("ordinary writer expected write gate")),
		}
	}
	pub(super) fn close(&self) -> io::Result<()> {
		self.send(Command::Close)?;
		match self.event()? {
			Event::Closed => Ok(()),
			_ => Err(io::Error::other("ordinary writer expected close gate")),
		}
	}
	fn send(&self, command: Command) -> io::Result<()> {
		self.commands
			.try_send(command)
			.map_err(|error| io::Error::other(format!("ordinary writer command: {error}")))
	}
	fn event(&self) -> io::Result<Event> {
		match self.events.recv_timeout(GATE_TIMEOUT) {
			Ok(Event::Failed(error)) => Err(error),
			Ok(event) => Ok(event),
			Err(error) => Err(io::Error::other(format!(
				"ordinary writer bounded gate: {error}"
			))),
		}
	}
}

pub(super) fn with_actor<T>(
	target: &TxTarget,
	kind: StreamKind,
	action: impl FnOnce(&Client) -> io::Result<T>,
) -> io::Result<T> {
	let parent = target.scope.parent.try_clone()?;
	let parent_id = target.scope.identity;
	let source_id = Identity::read(&target.bridge).map_err(io::Error::other)?;
	let mut path = target.volume_path.path.clone();
	if matches!(kind, StreamKind::BinaryAds) {
		let mut native = path.into_os_string();
		native.push(BINARY_STREAM_SUFFIX);
		path = native.into();
	}
	let (commands, receiver) = mpsc::sync_channel(1);
	let (sender, events) = mpsc::sync_channel(1);
	thread::scope(|scope| {
		let worker = scope.spawn(move || {
			let failures = sender.clone();
			let result = with_reduced_token(move || {
				run(&parent, parent_id, source_id, &path, receiver, sender)?;
				Ok(())
			});
			if let Err(error) = &result {
				let _ = failures.try_send(Event::Failed(io::Error::other(format!(
					"ordinary writer reduced scope: {error}"
				))));
			}
			result
		});
		let client = Client { commands, events };
		let result = (|| match client.event()? {
			Event::Opened(bytes) if bytes == kind.initial_bytes() => action(&client),
			_ => Err(io::Error::other(
				"ordinary writer preopen differs from exact fixture bytes",
			)),
		})();
		// The controller resolves its transaction before errors return here. Native I/O
		// can block; the owning CI deadline bounds join, with no detached fixture actor.
		let _ = client.commands.try_send(Command::Stop);
		drop(client);
		let joined = worker
			.join()
			.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
		match (result, joined) {
			(Err(error), Err(cleanup)) => Err(io::Error::other(format!(
				"{error}; ordinary writer cleanup: {cleanup}"
			))),
			(Err(error), _) | (_, Err(error)) => Err(error),
			(Ok(value), Ok(())) => Ok(value),
		}
	})
}

fn run(
	parent: &File,
	parent_id: Identity,
	source_id: Identity,
	path: &Path,
	commands: Receiver<Command>,
	events: SyncSender<Event>,
) -> io::Result<()> {
	if Identity::read(parent).map_err(io::Error::other)? != parent_id {
		return Err(io::Error::other(
			"ordinary writer parent changed before open",
		));
	}
	let opened = OpenOptions::new()
		.read(true)
		.write(true)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(NO_REPARSE_OR_RECALL)
		.open(path)?;
	check_ids(parent, parent_id, &opened, source_id)?;
	let bytes = read(&opened)?;
	let mut file = Some(opened);
	if events.send(Event::Opened(bytes)).is_err() {
		return Ok(());
	}
	while let Ok(command) = commands.recv() {
		let event = match command {
			Command::Write(purpose) => {
				let file = file
					.as_ref()
					.ok_or_else(|| io::Error::other("ordinary writer handle already closed"))?;
				check_ids(parent, parent_id, file, source_id)?;
				let result = write_marker(file, purpose)?;
				check_ids(parent, parent_id, file, source_id)?;
				Event::Written(result)
			}
			Command::Close => {
				let file = file
					.take()
					.ok_or_else(|| io::Error::other("ordinary writer close repeated"))?;
				check_ids(parent, parent_id, &file, source_id)?;
				drop(file);
				Event::Closed
			}
			Command::Stop => break,
		};
		if events.send(event).is_err() {
			break;
		}
	}
	Ok(())
}

fn read(mut file: &File) -> io::Result<Vec<u8>> {
	file.seek(SeekFrom::Start(0))?;
	let mut bytes = Vec::new();
	file.take((MAX_STREAM_BYTES + 1) as u64)
		.read_to_end(&mut bytes)?;
	if bytes.is_empty() || bytes.len() > MAX_STREAM_BYTES {
		return Err(io::Error::other(
			"ordinary writer fixture stream outside byte bound",
		));
	}
	Ok(bytes)
}

fn write_marker(mut file: &File, purpose: Purpose) -> io::Result<WriteResult> {
	let before = read(file)?;
	file.seek(SeekFrom::Start(0))?;
	let written = file.write(&[BINARY_MARKER_BYTE]);
	if matches!(written, Ok(1)) && matches!(purpose, Purpose::Active) {
		eprintln!(
			"TxF preexisting ordinary writer: boundary=active_trial_write_accepted qualified=false transaction_liveness=unconfirmed readback=pending"
		);
	}
	let after = read(file).map_err(|error| {
		io::Error::other(format!(
			"ordinary marker write={written:?}; readback failed qualified=false: {error}"
		))
	})?;
	match written {
		Ok(1) => {
			let mut expected = before;
			expected[0] = BINARY_MARKER_BYTE;
			if after != expected {
				return Err(io::Error::other(
					"ordinary write accepted but exact marker differs; qualified=false",
				));
			}
			file.sync_all()?;
			Ok(WriteResult::Written)
		}
		Err(error) => {
			if after != before {
				eprintln!(
					"TxF preexisting ordinary writer: write accepted=false boundary=observed_partial_mutation qualified=false"
				);
				return Err(io::Error::other(format!(
					"ordinary write failed but observed partial mutation; qualified=false: {error}"
				)));
			}
			match error.raw_os_error().filter(|&code| conflict_code(code)) {
				Some(code) => Ok(WriteResult::Refused(code)),
				None => Err(io::Error::other(format!(
					"unexpected ordinary marker write refusal: {error}"
				))),
			}
		}
		Ok(count) => Err(io::Error::other(format!(
			"ordinary marker write returned {count} bytes instead of one; observed_mutation={} qualified=false",
			after != before
		))),
	}
}

fn check_ids(
	parent: &File,
	parent_id: Identity,
	file: &File,
	source_id: Identity,
) -> io::Result<()> {
	if Identity::read(parent).map_err(io::Error::other)? != parent_id
		|| Identity::read(file).map_err(io::Error::other)? != source_id
	{
		return Err(io::Error::other(
			"ordinary writer held parent/file identity changed",
		));
	}
	Ok(())
}

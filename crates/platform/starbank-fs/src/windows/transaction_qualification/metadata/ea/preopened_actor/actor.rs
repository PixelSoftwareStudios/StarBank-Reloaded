//! Bounded gates for the independently reduced, retained EA-only handle.

use std::{
	ffi::OsStr,
	fs::File,
	io,
	path::Path,
	sync::mpsc::{self, Receiver, SyncSender},
	thread,
	time::Duration,
};

use cap_primitives::fs::{OpenOptions, OpenOptionsExt as _};
use windows_sys::Win32::Storage::FileSystem::{
	FILE_READ_EA, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_EA, SYNCHRONIZE,
};

use crate::windows::{Identity, NO_REPARSE_OR_RECALL};

use super::super::set_marker;
use super::{EaSnapshot, SetReport, TxTarget, read, with_reduced_token};

const GATE_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug)]
pub(super) enum Purpose {
	Control,
	Active,
}

enum Command {
	Set(Purpose),
	Stop,
}

enum Event {
	Opened(EaSnapshot),
	Set(SetReport),
	Failed(io::Error),
}

pub(super) struct Client {
	commands: SyncSender<Command>,
	events: Receiver<Event>,
}

impl Client {
	pub(super) fn set(&self, purpose: Purpose) -> io::Result<SetReport> {
		self.commands
			.try_send(Command::Set(purpose))
			.map_err(|error| io::Error::other(format!("EA actor command: {error}")))?;
		match self.event()? {
			Event::Set(report) => Ok(report),
			_ => Err(io::Error::other(
				"EA actor expected its set completion gate",
			)),
		}
	}

	fn opened(&self) -> io::Result<EaSnapshot> {
		match self.event()? {
			Event::Opened(snapshot) => Ok(snapshot),
			_ => Err(io::Error::other("EA actor expected its preopen gate")),
		}
	}

	fn event(&self) -> io::Result<Event> {
		match self.events.recv_timeout(GATE_TIMEOUT) {
			Ok(Event::Failed(error)) => Err(error),
			Ok(event) => Ok(event),
			Err(error) => Err(io::Error::other(format!(
				"EA actor bounded completion gate: {error}"
			))),
		}
	}
}

pub(super) fn with_actor<T>(
	target: &TxTarget,
	baseline: &EaSnapshot,
	action: impl FnOnce(&Client) -> io::Result<T>,
) -> io::Result<T> {
	let parent = target.scope.parent.try_clone()?;
	let parent_id = target.scope.identity;
	let source_id = Identity::read(&target.bridge).map_err(io::Error::other)?;
	let leaf = target.leaf.clone();
	let (commands, receiver) = mpsc::sync_channel(1);
	let (sender, events) = mpsc::sync_channel(1);
	thread::scope(|scope| {
		let worker = scope.spawn(move || {
			let failures = sender.clone();
			let result = with_reduced_token(move || {
				run(&parent, parent_id, source_id, &leaf, receiver, sender)?;
				Ok(())
			});
			if let Err(error) = &result {
				let _ = failures.try_send(Event::Failed(io::Error::other(format!(
					"EA actor reduced scope: {error}"
				))));
			}
			result
		});
		let client = Client { commands, events };
		let result = (|| {
			if &client.opened()? != baseline {
				return Err(io::Error::other(
					"preopened actor EAs differ from the fixture baseline",
				));
			}
			action(&client)
		})();
		// The action resolves its owned transaction before returning to this join.
		// A blocked synchronous kernel call still depends on the CI outer timeout.
		let _ = client.commands.try_send(Command::Stop);
		drop(client);
		let joined = worker
			.join()
			.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
		match (result, joined) {
			(Err(error), Err(cleanup)) => Err(io::Error::other(format!(
				"{error}; EA actor cleanup: {cleanup}"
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
	leaf: &OsStr,
	commands: Receiver<Command>,
	events: SyncSender<Event>,
) -> io::Result<()> {
	if Identity::read(parent).map_err(io::Error::other)? != parent_id {
		return Err(io::Error::other(
			"EA actor parent identity changed before preopen",
		));
	}
	let mut options = OpenOptions::new();
	options
		.access_mode(FILE_READ_EA | FILE_WRITE_EA | SYNCHRONIZE)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(NO_REPARSE_OR_RECALL);
	let file = cap_primitives::fs::open(parent, Path::new(leaf), &options)
		.map_err(|error| io::Error::other(format!("EA actor preopen: {error}")))?;
	check_ids(parent, parent_id, &file, source_id)?;
	if events.send(Event::Opened(read(&file)?)).is_err() {
		return Ok(());
	}
	while let Ok(Command::Set(purpose)) = commands.recv() {
		check_ids(parent, parent_id, &file, source_id)?;
		let report = set_marker(&file)?;
		if matches!(purpose, Purpose::Active) && report.returned_success() {
			eprintln!(
				"TxF preopened EA actor: boundary=unsupported_active_set qualified=false {report}"
			);
		}
		check_ids(parent, parent_id, &file, source_id)?;
		if events.send(Event::Set(report)).is_err() {
			break;
		}
	}
	Ok(())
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
			"EA actor held file or parent identity changed",
		));
	}
	Ok(())
}

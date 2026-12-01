//! Bounded gates for an independently reduced EA-only handle.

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
use windows_sys::Win32::{
	Foundation::{ERROR_SHARING_VIOLATION, ERROR_TRANSACTIONAL_CONFLICT},
	Storage::FileSystem::{
		FILE_READ_EA, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_EA, SYNCHRONIZE,
	},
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
	Open(Purpose),
	Set(Purpose),
	Stop,
}

pub(super) enum OpenResult {
	Opened(EaSnapshot),
	Refused(i32),
}

enum Event {
	Open(OpenResult),
	Set(SetReport),
	Failed(io::Error),
}

pub(super) struct Client {
	commands: SyncSender<Command>,
	events: Receiver<Event>,
}

impl Client {
	pub(super) fn open(&self, purpose: Purpose) -> io::Result<OpenResult> {
		self.commands
			.try_send(Command::Open(purpose))
			.map_err(|error| io::Error::other(format!("EA actor open command: {error}")))?;
		match self.event()? {
			Event::Open(result) => Ok(result),
			_ => Err(io::Error::other(
				"EA actor expected its open completion gate",
			)),
		}
	}

	pub(super) fn require_opened(&self, baseline: &EaSnapshot) -> io::Result<()> {
		match self.open(Purpose::Control)? {
			OpenResult::Opened(snapshot) if &snapshot == baseline => Ok(()),
			OpenResult::Opened(_) => Err(io::Error::other(
				"ordinary actor EAs differ from fixture baseline",
			)),
			OpenResult::Refused(code) => Err(io::Error::other(format!(
				"ordinary EA actor open refused: Win32 {code}"
			))),
		}
	}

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
	with_session(target, |client| {
		client.require_opened(baseline)?;
		action(client)
	})
}

pub(super) fn with_session<T>(
	target: &TxTarget,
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
		let result = action(&client);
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
	let mut file = None;
	while let Ok(command) = commands.recv() {
		let event = match command {
			Command::Open(purpose) => {
				if file.is_some() {
					return Err(io::Error::other("EA actor already holds its admitted file"));
				}
				if Identity::read(parent).map_err(io::Error::other)? != parent_id {
					return Err(io::Error::other(
						"EA actor parent identity changed before open",
					));
				}
				let result = match open(parent, leaf) {
					Ok(opened) => {
						if matches!(purpose, Purpose::Active) {
							eprintln!(
								"TxF post-lock EA actor: ordinary open succeeded; verifying held identity and EAs"
							);
						}
						check_ids(parent, parent_id, &opened, source_id)?;
						let snapshot = read(&opened)?;
						file = Some(opened);
						OpenResult::Opened(snapshot)
					}
					Err(error) => OpenResult::Refused(open_conflict(&error).ok_or_else(|| {
						io::Error::other(format!("unexpected EA actor open: {error}"))
					})?),
				};
				Event::Open(result)
			}
			Command::Set(purpose) => {
				let file = file
					.as_ref()
					.ok_or_else(|| io::Error::other("EA actor has no admitted file"))?;
				check_ids(parent, parent_id, file, source_id)?;
				let report = set_marker(file)?;
				if matches!(purpose, Purpose::Active) && report.returned_success() {
					eprintln!(
						"TxF EA actor: boundary=unsupported_active_set qualified=false {report}"
					);
				}
				check_ids(parent, parent_id, file, source_id)?;
				Event::Set(report)
			}
			Command::Stop => break,
		};
		if events.send(event).is_err() {
			break;
		}
	}
	Ok(())
}

fn open(parent: &File, leaf: &OsStr) -> io::Result<File> {
	let mut options = OpenOptions::new();
	options
		.access_mode(FILE_READ_EA | FILE_WRITE_EA | SYNCHRONIZE)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(NO_REPARSE_OR_RECALL);
	cap_primitives::fs::open(parent, Path::new(leaf), &options)
}

pub(super) fn open_conflict(error: &io::Error) -> Option<i32> {
	error.raw_os_error().filter(|&code| {
		code == ERROR_SHARING_VIOLATION.cast_signed()
			|| code == ERROR_TRANSACTIONAL_CONFLICT.cast_signed()
	})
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

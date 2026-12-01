//! Independently reduced actor owns its security handle until the controller finishes.
use super::{
	TxTarget,
	marker::{self, SetResult},
};
use crate::windows::{
	Identity, NO_REPARSE_OR_RECALL,
	rename_qualification::with_reduced_token,
	transaction_qualification::metadata::security::{self, SecuritySnapshot},
};
use cap_primitives::fs::{OpenOptions, OpenOptionsExt as _};
use std::{
	fs::File,
	io,
	path::Path,
	sync::mpsc::{self, Receiver, SyncSender},
	thread,
	time::Duration,
};
use windows_sys::Win32::{
	Foundation::{ERROR_SHARING_VIOLATION, ERROR_TRANSACTIONAL_CONFLICT},
	Storage::FileSystem::{
		FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL, SYNCHRONIZE,
		WRITE_DAC,
	},
};
// Below KTM's fifteen-second timeout; timeout is never an exclusion result.
const GATE_TIMEOUT: Duration = Duration::from_secs(5);
enum Command {
	Set,
	SetActive,
	Stop,
}
pub(super) enum Admission {
	Opened(SecuritySnapshot),
	Refused(i32),
}
enum Event {
	Opened(Admission),
	Set(SetResult),
	Failed(io::Error),
}
pub(super) struct Client {
	commands: SyncSender<Command>,
	events: Receiver<Event>,
}
impl Client {
	pub(super) fn opened(&self) -> io::Result<Admission> {
		match self.event()? {
			Event::Opened(snapshot) => Ok(snapshot),
			_ => Err(io::Error::other("DACL actor expected opened gate")),
		}
	}
	pub(super) fn set(&self) -> io::Result<SetResult> {
		self.set_command(Command::Set)
	}
	pub(super) fn set_active(&self) -> io::Result<SetResult> {
		self.set_command(Command::SetActive)
	}
	fn set_command(&self, command: Command) -> io::Result<SetResult> {
		self.commands
			.try_send(command)
			.map_err(|error| io::Error::other(format!("DACL actor command: {error}")))?;
		match self.event()? {
			Event::Set(result) => Ok(result),
			_ => Err(io::Error::other("DACL actor expected completed set gate")),
		}
	}
	fn event(&self) -> io::Result<Event> {
		match self.events.recv_timeout(GATE_TIMEOUT) {
			Ok(Event::Failed(error)) => Err(error),
			Ok(event) => Ok(event),
			Err(error) => Err(io::Error::other(format!(
				"DACL actor bounded completion gate: {error}"
			))),
		}
	}
}
pub(super) fn with_actor<T>(
	target: &TxTarget,
	baseline: &SecuritySnapshot,
	action: impl FnOnce(&Client) -> io::Result<T>,
) -> io::Result<T> {
	with_client(target, |client| match client.opened()? {
		Admission::Opened(snapshot) if &snapshot == baseline => action(client),
		Admission::Opened(_) => Err(io::Error::other(
			"preopened actor security differs from fixture baseline",
		)),
		Admission::Refused(code) => Err(io::Error::other(format!(
			"DACL actor required open refused: {}",
			io::Error::from_raw_os_error(code)
		))),
	})
}

/// The controller owns any transaction and resolves it before returning to actor join.
pub(super) fn with_client<T>(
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
					"DACL actor reduced scope: {error}"
				))));
			}
			result
		});
		let client = Client { commands, events };
		let result = action(&client);
		// Action aborts/drops its transaction before returning errors. Closing gates lets
		// idle actors stop; a blocked synchronous native RPC still needs the CI outer bound.
		let _ = client.commands.try_send(Command::Stop);
		drop(client);
		let joined = worker
			.join()
			.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
		match (result, joined) {
			(Err(error), Err(cleanup)) => Err(io::Error::other(format!(
				"{error}; DACL actor cleanup: {cleanup}"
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
	leaf: &std::ffi::OsStr,
	commands: Receiver<Command>,
	events: SyncSender<Event>,
) -> io::Result<()> {
	if Identity::read(parent).map_err(io::Error::other)? != parent_id {
		return Err(io::Error::other(
			"DACL actor parent identity changed before open",
		));
	}
	let mut options = OpenOptions::new();
	options
		.access_mode(READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(NO_REPARSE_OR_RECALL);
	let file = match cap_primitives::fs::open(parent, Path::new(leaf), &options) {
		Ok(file) => file,
		Err(error) => {
			let code = error.raw_os_error();
			if let Some(code) = code.filter(|&code| {
				code == ERROR_SHARING_VIOLATION.cast_signed()
					|| code == ERROR_TRANSACTIONAL_CONFLICT.cast_signed()
			}) {
				if Identity::read(parent).map_err(io::Error::other)? != parent_id {
					return Err(io::Error::other(
						"DACL actor parent identity changed after refused open",
					));
				}
				let _ = events.send(Event::Opened(Admission::Refused(code)));
				return Ok(());
			}
			return Err(io::Error::other(format!(
				"DACL actor ordinary open: {error}"
			)));
		}
	};
	check_ids(parent, parent_id, &file, source_id)?;
	if events
		.send(Event::Opened(Admission::Opened(security::read(&file)?)))
		.is_err()
	{
		return Ok(());
	}
	while let Ok(command) = commands.recv() {
		check_ids(parent, parent_id, &file, source_id)?;
		let result = match command {
			Command::Set => marker::set(&file)?,
			Command::SetActive => marker::set_active(&file)?,
			Command::Stop => break,
		};
		check_ids(parent, parent_id, &file, source_id)?;
		if events.send(Event::Set(result)).is_err() {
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
			"DACL actor held file/parent identity changed",
		));
	}
	Ok(())
}

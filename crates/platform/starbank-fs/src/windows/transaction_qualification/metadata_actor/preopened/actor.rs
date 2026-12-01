//! Preopened metadata handle retained by an independently verified reduced-token actor.
use super::{
	BasicMarker, TxTarget,
	marker::{self, SetResult},
};
use crate::windows::{Identity, NO_REPARSE_OR_RECALL, rename_qualification::with_reduced_token};
use cap_primitives::fs::{OpenOptions, OpenOptionsExt as _};
use std::{
	fs::File,
	io,
	path::Path,
	sync::mpsc::{self, Receiver, SyncSender},
	thread,
	time::Duration,
};
use windows_sys::Win32::Storage::FileSystem::{
	FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, SYNCHRONIZE,
};
// Shorter than KTM's existing fifteen-second timeout; timeouts never qualify exclusion.
const GATE_TIMEOUT: Duration = Duration::from_secs(5);
enum Command {
	Set(BasicMarker),
	Stop,
}
enum Event {
	Opened(BasicMarker),
	Set(SetResult),
	Failed(io::Error),
}
pub(super) struct Client {
	commands: SyncSender<Command>,
	events: Receiver<Event>,
}
impl Client {
	fn opened(&self) -> io::Result<BasicMarker> {
		match self.event()? {
			Event::Opened(marker) => Ok(marker),
			_ => Err(io::Error::other(
				"preopened attribute actor expected opened gate",
			)),
		}
	}
	pub(super) fn set(&self, marker: BasicMarker) -> io::Result<SetResult> {
		self.commands
			.try_send(Command::Set(marker))
			.map_err(|error| {
				io::Error::other(format!("preopened attribute actor command: {error}"))
			})?;
		match self.event()? {
			Event::Set(result) => Ok(result),
			_ => Err(io::Error::other(
				"preopened attribute actor expected set gate",
			)),
		}
	}
	fn event(&self) -> io::Result<Event> {
		match self.events.recv_timeout(GATE_TIMEOUT) {
			Ok(Event::Failed(error)) => Err(error),
			Ok(event) => Ok(event),
			Err(error) => Err(io::Error::other(format!(
				"preopened attribute actor bounded gate: {error}"
			))),
		}
	}
}
pub(super) fn with_actor<T>(
	target: &TxTarget,
	baseline: BasicMarker,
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
			let outcome = with_reduced_token(move || {
				run(&parent, parent_id, source_id, &leaf, receiver, sender)?;
				Ok(())
			});
			if let Err(error) = &outcome {
				let _ = failures.try_send(Event::Failed(io::Error::other(format!(
					"preopened attribute actor reduced scope: {error}"
				))));
			}
			outcome
		});
		let client = Client { commands, events };
		let outcome = (|| {
			if client.opened()? != baseline {
				return Err(io::Error::other(
					"preopened attribute actor differs from baseline",
				));
			}
			action(&client)
		})();
		// Caller ends its transaction before returning an error. Closing gates releases
		// idle actors; native synchronous calls retain the separate CI outer deadline.
		let _ = client.commands.try_send(Command::Stop);
		drop(client);
		let joined = worker
			.join()
			.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
		match (outcome, joined) {
			(Err(error), Err(cleanup)) => Err(io::Error::other(format!(
				"{error}; attribute actor cleanup: {cleanup}"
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
		return Err(io::Error::other("preopened attribute actor parent changed"));
	}
	let mut options = OpenOptions::new();
	options
		.access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES | SYNCHRONIZE)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(NO_REPARSE_OR_RECALL);
	let file = cap_primitives::fs::open(parent, Path::new(leaf), &options)
		.map_err(|error| io::Error::other(format!("attribute actor preopen: {error}")))?;
	check_ids(parent, parent_id, &file, source_id)?;
	if events.send(Event::Opened(marker::read(&file)?)).is_err() {
		return Ok(());
	}
	while let Ok(Command::Set(marker)) = commands.recv() {
		check_ids(parent, parent_id, &file, source_id)?;
		let result = marker::set(&file, marker)?;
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
			"preopened attribute actor held identities changed",
		));
	}
	Ok(())
}

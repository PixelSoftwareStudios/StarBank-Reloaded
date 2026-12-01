//! Create-specific protocol over shared owned test-child lifetime transport.
use super::{
	FIXTURE_ENV, FRAME_PREFIX, MAX_FRAME_BYTES, MAX_STDOUT_BYTES, MAX_STDOUT_LINES, NONCE_ENV,
	Nonce, Phase, ReadyFrame, START_BYTE, WORKER_TEST,
};
use crate::windows::process_test_io::{Launch, Worker as OwnedWorker};
use std::{io, path::Path, process::ExitStatus};
pub(super) struct Worker(OwnedWorker<ReadyFrame>);
impl Worker {
	pub(super) fn spawn(root: &Path, nonce: Nonce, phase: Phase) -> io::Result<Self> {
		let worker = OwnedWorker::spawn(
			root,
			&nonce,
			Launch {
				worker_test: WORKER_TEST,
				fixture_env: FIXTURE_ENV,
				nonce_env: NONCE_ENV,
				frame_prefix: FRAME_PREFIX,
				start_byte: START_BYTE,
				max_frame_bytes: MAX_FRAME_BYTES,
				max_stdout_bytes: MAX_STDOUT_BYTES,
				max_stdout_lines: MAX_STDOUT_LINES,
			},
		)?;
		eprintln!("Create child started for {phase:?}; job assigned before START");
		Ok(Self(worker))
	}
	pub(super) fn ready(&self) -> io::Result<ReadyFrame> {
		self.0.ready()
	}
	pub(super) fn terminate(&mut self) -> io::Result<ExitStatus> {
		self.0.terminate()
	}
}

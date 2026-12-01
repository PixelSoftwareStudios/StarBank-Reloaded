//! Exact bounded frame count plus complete stdout drain for normally exiting test children.
use super::Launch;
use serde::de::DeserializeOwned;
use std::{
	io::{self, BufRead as _, Read},
	sync::mpsc::Sender,
};

#[derive(Clone, Copy)]
pub(in crate::windows) enum Frames {
	One,
	Two,
}
impl Frames {
	fn count(self) -> usize {
		match self {
			Self::One => 1,
			Self::Two => 2,
		}
	}
}

pub(super) fn read_frames<T: DeserializeOwned, R: Read>(
	output: R,
	launch: Launch,
	expected: Frames,
	sender: &Sender<io::Result<T>>,
) -> io::Result<()> {
	let cap = launch
		.max_stdout_bytes
		.checked_add(1)
		.ok_or_else(|| io::Error::other("owned-child stdout bound overflow"))?;
	let mut reader = io::BufReader::new(output.take(u64::try_from(cap).map_err(io::Error::other)?));
	let (mut total, mut lines, mut frames) = (0_usize, 0_usize, 0_usize);
	loop {
		let mut line = Vec::new();
		let read = reader.read_until(b'\n', &mut line)?;
		if read == 0 {
			break;
		}
		total = total
			.checked_add(read)
			.ok_or_else(|| io::Error::other("owned-child stdout size overflow"))?;
		lines += 1;
		if total > launch.max_stdout_bytes || lines > launch.max_stdout_lines {
			return Err(io::Error::other("owned-child total stdout budget exceeded"));
		}
		let line = std::str::from_utf8(&line).map_err(io::Error::other)?;
		if let Some(offset) = line.find(launch.frame_prefix) {
			frames += 1;
			if frames > expected.count() {
				return Err(io::Error::other("owned child emitted an extra frame"));
			}
			let payload = line[offset + launch.frame_prefix.len()..].trim_end();
			if payload.len() > launch.max_frame_bytes {
				return Err(io::Error::other("owned-child frame exceeds bound"));
			}
			sender
				.send(Ok(serde_json::from_str(payload).map_err(io::Error::other)?))
				.map_err(|_| io::Error::other("owned-child frame receiver closed"))?;
		}
	}
	if frames != expected.count() {
		return Err(io::Error::other(
			"owned child exited without its exact frame count",
		));
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::mpsc;
	fn launch() -> Launch {
		Launch {
			worker_test: "unused",
			fixture_env: "unused",
			nonce_env: "unused",
			frame_prefix: "FRAME ",
			start_byte: b'S',
			max_frame_bytes: 16,
			max_stdout_bytes: 128,
			max_stdout_lines: 8,
		}
	}
	#[test]
	fn drains_harness_trailer_after_both_frames_under_one_budget() {
		let (sender, receiver) = mpsc::channel::<io::Result<u8>>();
		read_frames(
			&b"running\ntest FRAME 1\nFRAME 2\nok\nsummary\n"[..],
			launch(),
			Frames::Two,
			&sender,
		)
		.expect("complete stream");
		assert_eq!(
			receiver.try_iter().map(Result::unwrap).collect::<Vec<_>>(),
			[1, 2]
		);
		let mut small = launch();
		small.max_stdout_bytes = 26;
		assert!(
			read_frames(
				&b"FRAME 1\nFRAME 2\ntrailer longer than budget\n"[..],
				small,
				Frames::Two,
				&sender
			)
			.is_err(),
			"frames do not reset the total-byte budget"
		);
	}
	#[test]
	fn rejects_bad_or_extra_frames_and_incomplete_streams() {
		for bytes in [
			b"FRAME 1\nFRAME 2\n".as_slice(),
			b"FRAME nope\n",
			b"no frame\n",
		] {
			let (sender, _receiver) = mpsc::channel::<io::Result<u8>>();
			assert!(read_frames(bytes, launch(), Frames::One, &sender).is_err());
		}
		let (sender, _receiver) = mpsc::channel::<io::Result<u8>>();
		assert!(read_frames(&b"FRAME 1\n"[..], launch(), Frames::Two, &sender).is_err());
	}
}

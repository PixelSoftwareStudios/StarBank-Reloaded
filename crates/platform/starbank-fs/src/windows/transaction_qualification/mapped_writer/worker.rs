//! Independently reduced owned child; original data handle closes before MappingReady.

#![forbid(unsafe_code)]

use std::{error::Error, fs::OpenOptions, io, os::windows::fs::OpenOptionsExt as _, path::Path};
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

use super::{
	Identity, NO_REPARSE_OR_RECALL,
	mapping::Mapping,
	protocol::{self, Authorization, Case, Role},
	with_reduced_token,
};

#[test]
#[ignore = "internal owned mapped child: fixture, nonce, assigned job and START required"]
fn owned_writable_mapping_worker() -> Result<(), Box<dyn Error>> {
	let (root, nonce) = protocol::environment()?;
	with_reduced_token(move || {
		let authorization = protocol::admit(&root, nonce)?;
		let mut mapping = prepare(&root, &authorization)?;
		// Mapping's type contains only view+section+length. prepare has dropped its target,
		// ordinary bridge/ancestors, and Mapping::create consumed/closed its READ|WRITE File.
		protocol::emit(&authorization, Role::MappingReady)?;
		let role = match authorization.case {
			Case::Control => {
				protocol::gate(protocol::CONTROL_BYTE)?;
				mapping.write_control_marker()?;
				Role::ControlReleased
			}
			Case::Trial => {
				protocol::gate(protocol::RELEASE_BYTE)?;
				// No pointer reads, writes, truncation or transaction in the unwritten trial.
				Role::TrialReleased
			}
		};
		mapping.release()?;
		protocol::emit(&authorization, role)?;
		Ok(())
	})?;
	Ok(())
}

fn prepare(root: &Path, authorization: &Authorization) -> io::Result<Mapping> {
	let target = authorization.target(root)?;
	let original = OpenOptions::new()
		.read(true)
		.write(true)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(NO_REPARSE_OR_RECALL)
		.open(&target.volume_path.path)?;
	if Identity::read(&original).map_err(io::Error::other)?
		!= Identity::read(&target.bridge).map_err(io::Error::other)?
	{
		return Err(io::Error::other(
			"mapped original data handle identity differs",
		));
	}
	let opening = target.snapshot(&target.bridge).map_err(io::Error::other)?;
	let independent = target.snapshot(&original).map_err(io::Error::other)?;
	if independent.fingerprint() != opening.fingerprint() || independent.bytes() != opening.bytes()
	{
		return Err(io::Error::other(
			"mapped original data view differs from admitted source",
		));
	}
	Mapping::create(original, independent.bytes().len())
}

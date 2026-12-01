//! Narrow DACL-only mutation on the actor's own verified fixture handle.
//!
//! https://learn.microsoft.com/windows/win32/api/aclapi/nf-aclapi-setsecurityinfo
//! https://learn.microsoft.com/windows/win32/secauthz/security-information

use crate::windows::{
	stage_security::{EffectiveToken, SecurityDescriptor},
	transaction_qualification::metadata::security::{self, SecuritySnapshot},
};
use std::{fs::File, io, os::windows::io::AsRawHandle as _, ptr};
use windows_sys::Win32::{
	Foundation::{ERROR_SHARING_VIOLATION, ERROR_SUCCESS, ERROR_TRANSACTIONAL_CONFLICT},
	Security::{
		Authorization::{SE_FILE_OBJECT, SetSecurityInfo},
		DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, PROTECTED_DACL_SECURITY_INFORMATION,
	},
	Storage::FileSystem::{FILE_APPEND_DATA, FILE_EXECUTE, WRITE_OWNER},
};

const ACTIVE_MARKER_DENIED: u32 = FILE_EXECUTE | FILE_APPEND_DATA;
// Unlike the active marker, this distinct control permits GENERIC_READ|GENERIC_WRITE
// admission afterward. It changes no owner/group and proves no WRITE_OWNER exclusion.
const FRESHNESS_CONTROL_DENIED: u32 = FILE_EXECUTE | WRITE_OWNER;

#[derive(Debug)]
pub(super) enum SetResult {
	Refused(u32),
	Applied(SecuritySnapshot),
}

enum Phase {
	Control,
	Active,
}

pub(super) fn set(file: &File) -> io::Result<SetResult> {
	set_for(file, Phase::Control)
}

pub(super) fn set_active(file: &File) -> io::Result<SetResult> {
	set_for(file, Phase::Active)
}

pub(super) fn set_freshness_control(file: &File) -> io::Result<SetResult> {
	set_with_denied(file, Phase::Control, FRESHNESS_CONTROL_DENIED)
}

fn set_for(file: &File, phase: Phase) -> io::Result<SetResult> {
	set_with_denied(file, phase, ACTIVE_MARKER_DENIED)
}

fn set_with_denied(file: &File, phase: Phase, denied: u32) -> io::Result<SetResult> {
	let before = security::read(file)?;
	let user = EffectiveToken::current()
		.and_then(|token| token.user())
		.map_err(io::Error::other)?;
	// Both marker shapes preserve read, WRITE_DAC and DELETE for observation/cleanup.
	let descriptor =
		SecurityDescriptor::from_sddl(&format!("D:P(D;;{denied:#x};;;WD)(A;;FA;;;{user})"))
			.map_err(io::Error::other)?;
	let (mut present, mut defaulted) = (0, 0);
	let mut dacl = ptr::null_mut();
	// SAFETY: the fixture descriptor is owned and live, with writable SDK output slots.
	if unsafe {
		GetSecurityDescriptorDacl(
			descriptor.fixture_ptr(),
			&mut present,
			&mut dacl,
			&mut defaulted,
		)
	} == 0
	{
		return Err(io::Error::last_os_error());
	}
	if present == 0 || dacl.is_null() {
		return Err(io::Error::other(
			"DACL actor marker must be present and non-null",
		));
	}
	// SAFETY: the actor opened this exact fixture with WRITE_DAC. Only DACL fields are
	// supplied; owner/group/SACL are not set. The borrowed DACL lives through this call.
	let status = unsafe {
		SetSecurityInfo(
			file.as_raw_handle(),
			SE_FILE_OBJECT,
			DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
			ptr::null_mut(),
			ptr::null_mut(),
			dacl,
			ptr::null_mut(),
		)
	};
	if status == ERROR_SUCCESS && matches!(phase, Phase::Active) {
		eprintln!(
			"TxF DACL actor: SetSecurityInfo DWORD={status} boundary=accepted_active_set qualified=false readback=pending"
		);
	}
	let after = security::read(file).map_err(|error| {
		io::Error::other(format!(
			"DACL actor SetSecurityInfo DWORD={status}; security readback failed, qualified=false: {error}"
		))
	})?;
	match status {
		ERROR_SUCCESS => {
			after.require_marker(&before, &descriptor).map_err(|error| io::Error::other(format!(
				"DACL actor SetSecurityInfo DWORD={status}; unexpected security mutation, qualified=false: {error}"
			)))?;
			Ok(SetResult::Applied(after))
		}
		ERROR_SHARING_VIOLATION | ERROR_TRANSACTIONAL_CONFLICT => {
			if after != before {
				return Err(io::Error::other(format!(
					"DACL actor SetSecurityInfo DWORD={status}; observed_security_mutation=true qualified=false despite refusal"
				)));
			}
			Ok(SetResult::Refused(status))
		}
		_ => Err(io::Error::other(format!(
			"DACL actor SetSecurityInfo unexpected DWORD={status}; qualified=false observed_security_mutation={}: {}",
			after != before,
			io::Error::from_raw_os_error(status.cast_signed())
		))),
	}
}

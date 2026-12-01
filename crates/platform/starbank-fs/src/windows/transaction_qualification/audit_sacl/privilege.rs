//! Observer-child-only privilege on a duplicated impersonation token; never process-token adjustment.
//!
//! https://learn.microsoft.com/windows/win32/secauthz/sacl-access-right
//! https://learn.microsoft.com/windows/win32/api/securitybaseapi/nf-securitybaseapi-adjusttokenprivileges
use std::{
	io,
	marker::PhantomData,
	mem::{offset_of, size_of},
	os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle},
	ptr,
	rc::Rc,
};
use windows_sys::Win32::{
	Foundation::{
		ERROR_NO_TOKEN, ERROR_NOT_ALL_ASSIGNED, ERROR_SUCCESS, GetLastError, HANDLE, LUID,
		SetLastError,
	},
	Security::{
		AdjustTokenPrivileges, DuplicateTokenEx, GetTokenInformation, ImpersonateLoggedOnUser,
		LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, RevertToSelf, SE_PRIVILEGE_ENABLED,
		SE_SECURITY_NAME, SecurityImpersonation, TOKEN_ADJUST_PRIVILEGES, TOKEN_DUPLICATE,
		TOKEN_IMPERSONATE, TOKEN_PRIVILEGES, TOKEN_QUERY, TokenImpersonation, TokenPrivileges,
	},
	System::Threading::{GetCurrentProcess, GetCurrentThread, OpenProcessToken, OpenThreadToken},
};

const MAX_TOKEN_BYTES: usize = 64 * 1024;

pub(super) fn observer<T>(action: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
	if thread_token()?.is_some() {
		return Err(io::Error::other(
			"SACL observer requires an unimpersonated child thread",
		));
	}
	let mut raw = ptr::null_mut();
	// SAFETY: current-process pseudohandle is valid and result slot writable; query/duplicate only.
	check(unsafe {
		OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut raw)
	})?;
	let process = owned(raw)?;
	let luid = security_luid()?;
	let baseline = attributes(&process, luid)?.ok_or_else(|| {
		io::Error::other(
			"SACL prerequisite unavailable: SeSecurityPrivilege absent from observer token",
		)
	})?;
	let mut raw = ptr::null_mut();
	// SAFETY: duplicate is a new, non-inherited impersonation token. Only this duplicate can
	// be adjusted; supervisor, process and independently reduced writer tokens are untouched.
	check(unsafe {
		DuplicateTokenEx(
			process.as_raw_handle(),
			TOKEN_QUERY | TOKEN_ADJUST_PRIVILEGES | TOKEN_IMPERSONATE,
			ptr::null(),
			SecurityImpersonation,
			TokenImpersonation,
			&mut raw,
		)
	})?;
	let duplicate = owned(raw)?;
	if attributes(&duplicate, luid)?.is_none() {
		return Err(io::Error::other(
			"SACL duplicate omitted required existing privilege",
		));
	}
	if baseline & SE_PRIVILEGE_ENABLED == 0 {
		let requested = TOKEN_PRIVILEGES {
			PrivilegeCount: 1,
			Privileges: [LUID_AND_ATTRIBUTES {
				Luid: luid,
				Attributes: SE_PRIVILEGE_ENABLED,
			}],
		};
		// SAFETY: resets only this observer thread's last-error before its SDK adjustment.
		unsafe { SetLastError(ERROR_SUCCESS) };
		// SAFETY: live private duplicate and exact one-entry SDK input; no process token is adjusted.
		let accepted = unsafe {
			AdjustTokenPrivileges(
				duplicate.as_raw_handle(),
				0,
				&requested,
				0,
				ptr::null_mut(),
				ptr::null_mut(),
			)
		};
		// Capture even when BOOL succeeds: ERROR_NOT_ALL_ASSIGNED is a failed prerequisite.
		// SAFETY: reads this observer thread's error immediately after AdjustTokenPrivileges.
		let status = unsafe { GetLastError() };
		if accepted == 0 || status != ERROR_SUCCESS {
			let prerequisite = status == ERROR_NOT_ALL_ASSIGNED;
			return Err(io::Error::other(format!(
				"SACL duplicate privilege prerequisite failed BOOL={} DWORD={status} not_all_assigned={prerequisite}",
				accepted != 0
			)));
		}
	}
	if attributes(&process, luid)? != Some(baseline)
		|| !attributes(&duplicate, luid)?.is_some_and(|flags| flags & SE_PRIVILEGE_ENABLED != 0)
	{
		return Err(io::Error::other("SACL privilege isolation/readback failed"));
	}
	// SAFETY: the private live impersonation token has TOKEN_IMPERSONATE. This affects only
	// the observer thread, and the non-Send guard always reverts before caller readiness.
	check(unsafe { ImpersonateLoggedOnUser(duplicate.as_raw_handle()) })?;
	let impersonation = Impersonation {
		active: true,
		_thread: PhantomData,
	};
	let effective = thread_token()?
		.ok_or_else(|| io::Error::other("SACL observer private thread token absent"))?;
	if !attributes(&effective, luid)?.is_some_and(|flags| flags & SE_PRIVILEGE_ENABLED != 0) {
		return Err(io::Error::other(
			"SACL observer effective private privilege not enabled",
		));
	}
	drop(effective);
	eprintln!(
		"SACL observer: required privilege present; original_enabled={} duplicated_thread_enabled=true; process token unchanged",
		baseline & SE_PRIVILEGE_ENABLED != 0
	);
	let result = action();
	impersonation.finish()?;
	if thread_token()?.is_some() || attributes(&process, luid)? != Some(baseline) {
		return Err(io::Error::other(
			"SACL observer did not restore its original token context",
		));
	}
	drop(duplicate);
	drop(process);
	result
}

pub(super) fn require_reduced_security_disabled() -> io::Result<()> {
	let token = thread_token()?
		.ok_or_else(|| io::Error::other("SACL writer requires its own reduced thread token"))?;
	if attributes(&token, security_luid()?)?.is_some_and(|flags| flags & SE_PRIVILEGE_ENABLED != 0)
	{
		return Err(io::Error::other(
			"SACL writer unexpectedly enabled SeSecurityPrivilege",
		));
	}
	Ok(())
}

struct Impersonation {
	active: bool,
	_thread: PhantomData<Rc<()>>,
}
impl Impersonation {
	fn finish(mut self) -> io::Result<()> {
		// SAFETY: this guard owns the current thread's only impersonation context.
		check(unsafe { RevertToSelf() })?;
		self.active = false;
		Ok(())
	}
}
impl Drop for Impersonation {
	fn drop(&mut self) {
		// SAFETY: guard cannot migrate threads and only reverts its own still-active context.
		if self.active && unsafe { RevertToSelf() } == 0 {
			let _ = io::Write::write_all(
				&mut io::stderr().lock(),
				b"SACL observer child failed to revert private impersonation\n",
			);
			std::process::abort();
		}
	}
}

fn security_luid() -> io::Result<LUID> {
	let mut luid = LUID::default();
	// SAFETY: SDK constant is terminated and output matches LUID.
	check(unsafe { LookupPrivilegeValueW(ptr::null(), SE_SECURITY_NAME, &mut luid) })?;
	Ok(luid)
}
fn thread_token() -> io::Result<Option<OwnedHandle>> {
	let mut raw = ptr::null_mut();
	// SAFETY: pseudohandle and output slot are valid. Query only; no token changes.
	if unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut raw) } != 0 {
		return owned(raw).map(Some);
	}
	let error = io::Error::last_os_error();
	if error.raw_os_error() == Some(ERROR_NO_TOKEN.cast_signed()) {
		Ok(None)
	} else {
		Err(error)
	}
}
fn attributes(token: &OwnedHandle, wanted: LUID) -> io::Result<Option<u32>> {
	let mut words = vec![0_u64; MAX_TOKEN_BYTES / size_of::<u64>()];
	let mut returned = 0;
	// SAFETY: bounded aligned initialized storage spans the advertised byte length.
	check(unsafe {
		GetTokenInformation(
			token.as_raw_handle(),
			TokenPrivileges,
			words.as_mut_ptr().cast(),
			MAX_TOKEN_BYTES as u32,
			&mut returned,
		)
	})?;
	let length = usize::try_from(returned).map_err(io::Error::other)?;
	let offset = offset_of!(TOKEN_PRIVILEGES, Privileges);
	if !(offset..=MAX_TOKEN_BYTES).contains(&length) {
		return Err(io::Error::other(
			"SACL token privilege buffer length invalid",
		));
	}
	// SAFETY: the initialized SDK prefix contains its u32 count, aligned by u64 storage.
	let count = unsafe { words.as_ptr().cast::<u32>().read() } as usize;
	let required = count
		.checked_mul(size_of::<LUID_AND_ATTRIBUTES>())
		.and_then(|size| offset.checked_add(size))
		.ok_or_else(|| io::Error::other("SACL token privilege count overflow"))?;
	if required > length {
		return Err(io::Error::other("SACL token privilege array truncated"));
	}
	let mut found = None;
	for index in 0..count {
		// SAFETY: checked arithmetic bounds every initialized SDK entry within returned bytes.
		let value = unsafe {
			words
				.as_ptr()
				.cast::<u8>()
				.add(offset + index * size_of::<LUID_AND_ATTRIBUTES>())
				.cast::<LUID_AND_ATTRIBUTES>()
				.read_unaligned()
		};
		if value.Luid.LowPart == wanted.LowPart
			&& value.Luid.HighPart == wanted.HighPart
			&& found.replace(value.Attributes).is_some()
		{
			return Err(io::Error::other("duplicate SACL token privilege entry"));
		}
	}
	Ok(found)
}
fn owned(raw: HANDLE) -> io::Result<OwnedHandle> {
	if raw.is_null() {
		return Err(io::Error::other("missing SACL token handle"));
	}
	// SAFETY: each successful producer transfers exactly one non-inherited token handle.
	Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}
fn check(accepted: i32) -> io::Result<()> {
	if accepted == 0 {
		Err(io::Error::last_os_error())
	} else {
		Ok(())
	}
}

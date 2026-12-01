//! Protected mixed-ACE DACL fixture and exact owner, group and DACL observations.

use std::{
	ffi::c_void,
	fmt,
	fs::File,
	io,
	mem::size_of,
	os::windows::io::AsRawHandle as _,
	ptr::{self, NonNull},
	slice,
};

use windows_sys::Win32::{
	Foundation::{ERROR_SUCCESS, LocalFree},
	Security::{
		ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
		Authorization::{
			ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
			SE_FILE_OBJECT, SetSecurityInfo,
		},
		DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetAce, GetAclInformation,
		GetLengthSid, GetSecurityDescriptorControl, GetSecurityDescriptorDacl, IsValidAcl,
		IsValidSid, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
		PSECURITY_DESCRIPTOR, PSID, SE_DACL_AUTO_INHERIT_REQ, SE_DACL_AUTO_INHERITED,
		SE_DACL_DEFAULTED, SE_DACL_PRESENT, SE_DACL_PROTECTED, SE_GROUP_DEFAULTED,
		SE_OWNER_DEFAULTED, SE_SELF_RELATIVE, SECURITY_MAX_SID_SIZE,
	},
	Storage::FileSystem::FILE_EXECUTE,
};

use crate::windows::stage_security::EffectiveToken;

const OWNER_GROUP_DACL: u32 =
	OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
// Audit/SACL information is outside the requested descriptor fields.
const CONTROL_MASK: u16 = SE_OWNER_DEFAULTED
	| SE_GROUP_DEFAULTED
	| SE_DACL_PRESENT
	| SE_DACL_DEFAULTED
	| SE_DACL_AUTO_INHERIT_REQ
	| SE_DACL_AUTO_INHERITED
	| SE_DACL_PROTECTED
	| SE_SELF_RELATIVE;
const MAX_ACES: u32 = 32;

#[derive(PartialEq, Eq)]
pub(in crate::windows::transaction_qualification) struct SecuritySnapshot {
	owner: Vec<u8>,
	group: Vec<u8>,
	dacl: DaclSnapshot,
	control: u16,
	revision: u32,
}

impl SecuritySnapshot {
	pub(in crate::windows::transaction_qualification) fn require_marker(
		&self,
		baseline: &Self,
		descriptor: &crate::windows::stage_security::SecurityDescriptor,
	) -> io::Result<()> {
		let (mut present, mut defaulted) = (0, 0);
		let mut dacl = ptr::null_mut();
		// SAFETY: the owned descriptor remains live; all output slots are writable.
		check_bool(unsafe {
			GetSecurityDescriptorDacl(
				descriptor.fixture_ptr(),
				&mut present,
				&mut dacl,
				&mut defaulted,
			)
		})?;
		if present == 0 || dacl.is_null() {
			return Err(invalid("actor marker must contain a non-null DACL"));
		}
		// SAFETY: this SDK DACL borrows the still-live owned descriptor above.
		let expected = unsafe { copy_dacl(dacl) }?;
		if self.owner != baseline.owner
			|| self.group != baseline.group
			|| self.control != baseline.control
			|| self.revision != baseline.revision
			|| self.dacl != expected
			|| self.dacl == baseline.dacl
		{
			return Err(invalid(
				"actor security differs from exact DACL-only marker",
			));
		}
		Ok(())
	}
}

impl fmt::Debug for SecuritySnapshot {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("SecuritySnapshot")
			.field("ace_count", &self.dacl.aces.len())
			.field("control", &self.control)
			.field("revision", &self.revision)
			.finish_non_exhaustive()
	}
}

#[derive(PartialEq, Eq)]
struct DaclSnapshot {
	revision: u8,
	aces: Vec<Vec<u8>>,
}

/// Seeds only the DACL on the owned fixture handle with `WRITE_DAC | READ_CONTROL`.
pub(super) fn seed(file: &File) -> io::Result<()> {
	let before = read(file)?;
	let user = EffectiveToken::current()
		.and_then(|token| token.user())
		.map_err(io::Error::other)?;
	// Deny only FILE_EXECUTE, which is outside GENERIC_READ and GENERIC_WRITE for files.
	// Keep the effective user in control of its test fixture and its eventual cleanup.
	let sddl: Vec<_> = format!("D:P(D;;{FILE_EXECUTE:#x};;;WD)(A;;FA;;;{user})")
		.encode_utf16()
		.chain([0])
		.collect();
	let mut descriptor = ptr::null_mut();
	// SAFETY: the terminated fixture SDDL and its output slot stay live for this call.
	check_bool(unsafe {
		ConvertStringSecurityDescriptorToSecurityDescriptorW(
			sddl.as_ptr(),
			SDDL_REVISION_1,
			&mut descriptor,
			ptr::null_mut(),
		)
	})?;
	let descriptor = LocalDescriptor::new(descriptor)?;
	let (mut present, mut defaulted) = (0, 0);
	let mut dacl = ptr::null_mut();
	// SAFETY: the descriptor is live and all three output slots are writable.
	check_bool(unsafe {
		GetSecurityDescriptorDacl(
			descriptor.0.as_ptr(),
			&mut present,
			&mut dacl,
			&mut defaulted,
		)
	})?;
	if present == 0 {
		return Err(invalid("missing seeded fixture DACL"));
	}
	// SAFETY: the DACL comes from the still-owned fixture descriptor.
	let expected = unsafe { copy_dacl(dacl) }?;
	if expected.aces.len() != 2 {
		return Err(invalid("the fixture must have two ordered ACEs"));
	}
	// SAFETY: the fixture handle has WRITE_DAC and the present non-null DACL remains
	// live. Only DACL information is supplied, leaving owner, group and SACL alone.
	check_code(unsafe {
		SetSecurityInfo(
			file.as_raw_handle(),
			SE_FILE_OBJECT,
			DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
			ptr::null_mut(),
			ptr::null_mut(),
			dacl,
			ptr::null_mut(),
		)
	})?;
	let observed = read(file)?;
	if observed.dacl != expected
		|| observed.control & SE_DACL_PROTECTED == 0
		|| observed.owner != before.owner
		|| observed.group != before.group
	{
		return Err(invalid(
			"the installed protected mixed-ACE DACL did not match",
		));
	}
	Ok(())
}

/// Reads the requested security information through the held `READ_CONTROL` handle.
pub(in crate::windows::transaction_qualification) fn read(
	file: &File,
) -> io::Result<SecuritySnapshot> {
	let (mut owner, mut group, mut dacl, mut descriptor) = (
		ptr::null_mut(),
		ptr::null_mut(),
		ptr::null_mut(),
		ptr::null_mut(),
	);
	// SAFETY: the handle and output slots are live. The field pointers borrow the
	// allocated descriptor. No owner, group, or DACL pointer is freed separately.
	check_code(unsafe {
		GetSecurityInfo(
			file.as_raw_handle(),
			SE_FILE_OBJECT,
			OWNER_GROUP_DACL,
			&mut owner,
			&mut group,
			&mut dacl,
			ptr::null_mut(),
			&mut descriptor,
		)
	})?;
	let descriptor = LocalDescriptor::new(descriptor)?;
	let (mut control, mut revision) = (0, 0);
	// SAFETY: the owned descriptor and both result slots stay live for this call.
	check_bool(unsafe {
		GetSecurityDescriptorControl(descriptor.0.as_ptr(), &mut control, &mut revision)
	})?;
	if control & SE_DACL_PRESENT == 0 {
		return Err(invalid("missing observed fixture DACL"));
	}
	// SAFETY: these fields either are null (checked by the copying helpers) or point
	// into the live security descriptor returned by GetSecurityInfo.
	unsafe {
		Ok(SecuritySnapshot {
			owner: copy_sid(owner)?,
			group: copy_sid(group)?,
			dacl: copy_dacl(dacl)?,
			control: control & CONTROL_MASK,
			revision,
		})
	}
}

struct LocalDescriptor(NonNull<c_void>);

impl LocalDescriptor {
	fn new(descriptor: PSECURITY_DESCRIPTOR) -> io::Result<Self> {
		NonNull::new(descriptor)
			.map(Self)
			.ok_or_else(|| invalid("missing allocated security descriptor"))
	}
}

impl Drop for LocalDescriptor {
	fn drop(&mut self) {
		// SAFETY: both producer APIs transfer their successful allocation to LocalFree.
		unsafe { LocalFree(self.0.as_ptr()) };
	}
}

// SAFETY: a non-null SID must point into a still-live SDK security descriptor.
unsafe fn copy_sid(sid: PSID) -> io::Result<Vec<u8>> {
	// SAFETY: the caller provides the descriptor lifetime; IsValidSid accepts its SID.
	if sid.is_null() || unsafe { IsValidSid(sid) } == 0 {
		return Err(invalid("missing or invalid fixture SID"));
	}
	// SAFETY: IsValidSid confirmed a valid SDK SID.
	let length = unsafe { GetLengthSid(sid) };
	if length == 0 || length > SECURITY_MAX_SID_SIZE {
		return Err(invalid("fixture SID exceeds its SDK length bound"));
	}
	// SAFETY: the validated SID comprises precisely the reported initialized bytes.
	Ok(unsafe { slice::from_raw_parts(sid.cast(), length as usize) }.to_vec())
}

// SAFETY: a non-null ACL must point into a still-live SDK security descriptor.
unsafe fn copy_dacl(acl: *mut ACL) -> io::Result<DaclSnapshot> {
	// SAFETY: a non-null ACL belongs to the caller's live descriptor.
	if acl.is_null() || unsafe { IsValidAcl(acl) } == 0 {
		return Err(invalid("missing or invalid fixture DACL"));
	}
	let mut info = ACL_SIZE_INFORMATION::default();
	// SAFETY: the valid DACL is live. The class and output buffer match the SDK layout.
	check_bool(unsafe {
		GetAclInformation(
			acl,
			(&raw mut info).cast(),
			size_of::<ACL_SIZE_INFORMATION>() as u32,
			AclSizeInformation,
		)
	})?;
	// SAFETY: the SDK validated this non-null ACL, including its fixed header.
	let header = unsafe { acl.read_unaligned() };
	let used = info.AclBytesInUse as usize;
	if info.AceCount != u32::from(header.AceCount)
		|| info.AceCount > MAX_ACES
		|| !(size_of::<ACL>()..=usize::from(header.AclSize)).contains(&used)
	{
		return Err(invalid("fixture DACL exceeds its valid ACE bounds"));
	}
	let mut aces = Vec::with_capacity(info.AceCount as usize);
	for index in 0..info.AceCount {
		let mut ace: *mut c_void = ptr::null_mut();
		// SAFETY: the validated DACL has this index, and the pointer slot is writable.
		check_bool(unsafe { GetAce(acl, index, &mut ace) })?;
		let offset = ace
			.addr()
			.checked_sub(acl.addr())
			.filter(|&offset| (size_of::<ACL>()..used).contains(&offset))
			.ok_or_else(|| invalid("fixture ACE lies outside its DACL"))?;
		let remaining = used - offset;
		if remaining < size_of::<ACE_HEADER>() {
			return Err(invalid("truncated fixture ACE header"));
		}
		// SAFETY: the returned header fits inside the used ACL span. The unaligned
		// read does not assume a particular ACE subtype or layout.
		let header = unsafe { ace.cast::<ACE_HEADER>().read_unaligned() };
		let length = usize::from(header.AceSize);
		if !(size_of::<ACE_HEADER>()..=remaining).contains(&length) {
			return Err(invalid("fixture ACE length exceeds its DACL"));
		}
		// SAFETY: the validated ACE fits entirely inside the used ACL span. Copy
		// its exact entry bytes without interpreting the type or optional payload.
		aces.push(unsafe { slice::from_raw_parts(ace.cast(), length) }.to_vec());
	}
	Ok(DaclSnapshot {
		revision: header.AclRevision,
		aces,
	})
}

fn invalid(reason: &'static str) -> io::Error {
	io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn check_bool(result: i32) -> io::Result<()> {
	if result == 0 {
		return Err(io::Error::last_os_error());
	}
	Ok(())
}

fn check_code(result: u32) -> io::Result<()> {
	if result != ERROR_SUCCESS {
		return Err(io::Error::from_raw_os_error(result.cast_signed()));
	}
	Ok(())
}

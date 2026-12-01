//! Exact audit-ACE/control profile, with SID/descriptor bytes kept private in observer memory.
//! https://learn.microsoft.com/windows/win32/api/aclapi/nf-aclapi-getsecurityinfo
use crate::windows::{
	Identity, NO_REPARSE_OR_RECALL,
	stage_security::{EffectiveToken, SecurityDescriptor},
	transaction_qualification::{TxTarget, metadata::security},
};
use cap_primitives::fs::{OpenOptions, OpenOptionsExt as _};
use std::{
	ffi::c_void,
	fmt,
	fs::File,
	io,
	mem::{offset_of, size_of},
	os::windows::io::AsRawHandle as _,
	ptr::{self, NonNull},
	slice,
};
use windows_sys::Win32::{
	Foundation::{ERROR_SUCCESS, LocalFree},
	Security::{
		ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
		Authorization::{GetSecurityInfo, SE_FILE_OBJECT, SetSecurityInfo},
		FAILED_ACCESS_ACE_FLAG, GetAce, GetAclInformation, GetSecurityDescriptorControl,
		GetSecurityDescriptorSacl, IsValidAcl, PROTECTED_SACL_SECURITY_INFORMATION,
		SACL_SECURITY_INFORMATION, SE_SACL_AUTO_INHERIT_REQ, SE_SACL_AUTO_INHERITED,
		SE_SACL_DEFAULTED, SE_SACL_PRESENT, SE_SACL_PROTECTED, SE_SELF_RELATIVE,
		SUCCESSFUL_ACCESS_ACE_FLAG, SYSTEM_AUDIT_ACE,
	},
	Storage::FileSystem::{
		FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_DATA, READ_CONTROL,
		SYNCHRONIZE,
	},
};
// WinNT ACCESS_SYSTEM_SECURITY; never requested by the writer/product.
const AUDIT_SACL_ACCESS: u32 = 0x0100_0000;
// WinNT SYSTEM_AUDIT_ACE_TYPE; other ACE profiles are outside this fixture.
const AUDIT_ACE_TYPE: u8 = 2;
const MAX_ACL_BYTES: usize = 4_096;
const SID_HEADER_BYTES: usize = 8;
const CONTROL_MASK: u16 = SE_SACL_PRESENT
	| SE_SACL_DEFAULTED
	| SE_SACL_PROTECTED
	| SE_SACL_AUTO_INHERITED
	| SE_SACL_AUTO_INHERIT_REQ
	| SE_SELF_RELATIVE;
#[derive(PartialEq, Eq)]
pub(super) struct Snapshot {
	revision: u32,
	control: u16,
	acl_header: AclHeader,
	aces: Vec<Vec<u8>>,
}

#[derive(Debug, PartialEq, Eq)]
struct AclHeader {
	revision: u8,
	reserved_one: u8,
	size: u16,
	count: u16,
	reserved_two: u16,
}
impl fmt::Debug for Snapshot {
	fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
		out.debug_struct("AuditSaclSnapshot")
			.field("revision", &self.revision)
			.field("control", &self.control)
			.field("ace_count", &self.aces.len())
			.finish_non_exhaustive()
	}
}
pub(super) fn open(target: &TxTarget) -> io::Result<File> {
	let mut options = OpenOptions::new();
	options
		.access_mode(AUDIT_SACL_ACCESS | READ_CONTROL | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(NO_REPARSE_OR_RECALL);
	let file = cap_primitives::fs::open(
		&target.scope.parent,
		std::path::Path::new(&target.leaf),
		&options,
	)?;
	if Identity::read(&file).map_err(io::Error::other)?
		!= Identity::read(&target.bridge).map_err(io::Error::other)?
	{
		return Err(invalid("SACL observer source identity changed"));
	}
	Ok(file)
}
pub(super) fn seed(file: &File) -> io::Result<Snapshot> {
	let before = security::read(file)?;
	let user = EffectiveToken::current()
		.and_then(|token| token.user())
		.map_err(io::Error::other)?;
	let descriptor =
		SecurityDescriptor::from_sddl(&format!("S:P(AU;SAFA;{FILE_WRITE_DATA:#x};;;{user})"))
			.map_err(io::Error::other)?;
	let (mut present, mut defaulted) = (0, 0);
	let mut sacl = ptr::null_mut();
	// SAFETY: owned SDK descriptor remains live, with matching writable output slots.
	check_bool(unsafe {
		GetSecurityDescriptorSacl(
			descriptor.fixture_ptr(),
			&mut present,
			&mut sacl,
			&mut defaulted,
		)
	})?;
	if present == 0 || sacl.is_null() {
		return Err(invalid("seed audit SACL must be non-null"));
	}
	// SAFETY: the ACL borrows the still-live SDK descriptor.
	let expected = unsafe { copy_acl(sacl) }?;
	// SAFETY: isolated observer owns this ACCESS_SYSTEM_SECURITY handle while its private
	// duplicated token enables SeSecurityPrivilege. Only SACL fields are supplied.
	check_code(unsafe {
		SetSecurityInfo(
			file.as_raw_handle(),
			SE_FILE_OBJECT,
			SACL_SECURITY_INFORMATION | PROTECTED_SACL_SECURITY_INFORMATION,
			ptr::null_mut(),
			ptr::null_mut(),
			ptr::null_mut(),
			sacl,
		)
	})?;
	let observed = read(file)?;
	if observed.aces != expected.1
		|| observed.acl_header.revision != expected.0.revision
		|| observed.control & SE_SACL_PROTECTED == 0
	{
		return Err(invalid(
			"actual audit SACL differs from protected nonempty fixture",
		));
	}
	if security::read(file)? != before {
		return Err(invalid("SACL setup changed owner/group/DACL"));
	}
	Ok(observed)
}
pub(super) fn read(file: &File) -> io::Result<Snapshot> {
	let (mut sacl, mut raw) = (ptr::null_mut(), ptr::null_mut());
	// SAFETY: handle was granted ACCESS_SYSTEM_SECURITY. Output pointers borrow one
	// LocalFree-owned descriptor; no field pointer is freed separately.
	check_code(unsafe {
		GetSecurityInfo(
			file.as_raw_handle(),
			SE_FILE_OBJECT,
			SACL_SECURITY_INFORMATION,
			ptr::null_mut(),
			ptr::null_mut(),
			ptr::null_mut(),
			&mut sacl,
			&mut raw,
		)
	})?;
	let descriptor =
		Allocation(NonNull::new(raw).ok_or_else(|| invalid("missing audit descriptor"))?);
	let (mut control, mut revision) = (0, 0);
	// SAFETY: live SDK descriptor and matching writable scalar slots.
	check_bool(unsafe {
		GetSecurityDescriptorControl(descriptor.0.as_ptr(), &mut control, &mut revision)
	})?;
	if control & SE_SACL_PRESENT == 0 || sacl.is_null() {
		return Err(invalid("audit SACL absent/null"));
	}
	// SAFETY: non-null ACL borrows the still-live successful SDK allocation.
	let (acl_header, aces) = unsafe { copy_acl(sacl) }?;
	Ok(Snapshot {
		revision,
		control: control & CONTROL_MASK,
		acl_header,
		aces,
	})
}
struct Allocation(NonNull<c_void>);
impl Drop for Allocation {
	fn drop(&mut self) {
		// SAFETY: GetSecurityInfo transfers ownership of this allocation to LocalFree.
		unsafe { LocalFree(self.0.as_ptr()) };
	}
}
/// # Safety
/// ACL must borrow a live SDK security descriptor throughout this call.
unsafe fn copy_acl(acl: *mut ACL) -> io::Result<(AclHeader, Vec<Vec<u8>>)> {
	// SAFETY: caller provides allocation lifetime; null is checked before native validation.
	if acl.is_null() || unsafe { IsValidAcl(acl) } == 0 {
		return Err(invalid("invalid audit ACL"));
	}
	let mut info = ACL_SIZE_INFORMATION::default();
	// SAFETY: validated live ACL and output structure/class match SDK layout.
	check_bool(unsafe {
		GetAclInformation(
			acl,
			(&raw mut info).cast(),
			u32::try_from(size_of::<ACL_SIZE_INFORMATION>()).map_err(io::Error::other)?,
			AclSizeInformation,
		)
	})?;
	// SAFETY: fixed header belongs to the SDK validated allocation.
	let header = unsafe { acl.read_unaligned() };
	let used = usize::try_from(info.AclBytesInUse).map_err(io::Error::other)?;
	if info.AceCount != 1
		|| header.AceCount != 1
		|| !(size_of::<ACL>()..=MAX_ACL_BYTES).contains(&used)
		|| used > usize::from(header.AclSize)
	{
		return Err(invalid("audit ACL must contain one bounded marker ACE"));
	}
	let mut ace: *mut c_void = ptr::null_mut();
	// SAFETY: SDK validated exactly one ACE at index zero.
	check_bool(unsafe { GetAce(acl, 0, &mut ace) })?;
	let offset = ace
		.addr()
		.checked_sub(acl.addr())
		.filter(|&offset| (size_of::<ACL>()..used).contains(&offset))
		.ok_or_else(|| invalid("audit ACE outside ACL"))?;
	if used - offset < size_of::<ACE_HEADER>() {
		return Err(invalid("truncated audit ACE"));
	}
	// SAFETY: fixed ACE header fits the checked used span.
	let head = unsafe { ace.cast::<ACE_HEADER>().read_unaligned() };
	let length = usize::from(head.AceSize);
	let minimum = offset_of!(SYSTEM_AUDIT_ACE, SidStart) + SID_HEADER_BYTES;
	if !(minimum..=used - offset).contains(&length)
		|| head.AceType != AUDIT_ACE_TYPE
		|| u32::from(head.AceFlags) != SUCCESSFUL_ACCESS_ACE_FLAG | FAILED_ACCESS_ACE_FLAG
	{
		return Err(invalid("audit marker type/flags/length mismatch"));
	}
	// SAFETY: checked length includes the fixed audit structure before its SID bytes.
	if unsafe { ace.cast::<SYSTEM_AUDIT_ACE>().read_unaligned() }.Mask != FILE_WRITE_DATA {
		return Err(invalid("audit marker mask mismatch"));
	}
	// SAFETY: exact ACE extent lies within the checked live native ACL allocation.
	Ok((
		AclHeader {
			revision: header.AclRevision,
			reserved_one: header.Sbz1,
			size: header.AclSize,
			count: header.AceCount,
			reserved_two: header.Sbz2,
		},
		vec![unsafe { slice::from_raw_parts(ace.cast(), length) }.to_vec()],
	))
}
fn check_bool(value: i32) -> io::Result<()> {
	if value == 0 {
		Err(io::Error::last_os_error())
	} else {
		Ok(())
	}
}
fn check_code(value: u32) -> io::Result<()> {
	if value == ERROR_SUCCESS {
		Ok(())
	} else {
		Err(io::Error::other(format!(
			"audit SACL DWORD={value}: {}",
			io::Error::from_raw_os_error(value.cast_signed())
		)))
	}
}
fn invalid(message: &'static str) -> io::Error {
	io::Error::new(io::ErrorKind::InvalidData, message)
}

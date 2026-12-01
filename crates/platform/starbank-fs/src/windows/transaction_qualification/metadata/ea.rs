//! Bounded handle-only EAs for the independently owned NTFS qualification file.
//!
//! Layout: https://learn.microsoft.com/openspecs/windows_protocols/ms-fscc/0eb94f48-6aac-41df-a878-79f4dcfd8989
//! Calls: https://learn.microsoft.com/windows-hardware/drivers/ddi/ntifs/nf-ntifs-zwseteafile
//! Query: https://learn.microsoft.com/previous-versions/ff625894(v=vs.85)

use std::{collections::BTreeMap, fmt, fs::File, io, os::windows::io::AsRawHandle as _, ptr};

use windows_sys::{
	Wdk::Storage::FileSystem::{NtQueryEaFile, NtSetEaFile},
	Win32::{
		Foundation::{
			NTSTATUS, STATUS_NO_EAS_ON_FILE, STATUS_NO_MORE_EAS, STATUS_PENDING,
			STATUS_SHARING_VIOLATION, STATUS_SUCCESS, STATUS_TRANSACTIONAL_CONFLICT,
		},
		System::IO::IO_STATUS_BLOCK,
	},
};

mod query_error;
pub(super) use query_error::QueryError;

const HEADER_BYTES: usize = 8;
const ENTRY_ALIGNMENT: usize = 4;
const FILE_NEED_EA: u8 = 0x80;
const MAX_BYTES: usize = 65_536;
const MAX_ENTRIES: usize = 128;
// At least one entry per successful page, followed by explicit end-of-enumeration.
const MAX_QUERIES: usize = MAX_ENTRIES + 1;
const FIRST_NAME: &[u8] = b"STARBANK_BINARY_ONE";
const SECOND_NAME: &[u8] = b"STARBANK_BINARY_TWO";
const FIRST_VALUE: &[u8] = &[0, 0xff, 0x7f, 1, 0];
const SECOND_VALUE: &[u8] = &[0x80, 0, 2, 0xfe];
const MARKER_VALUE: &[u8] = &[0xa6, 0, 0x2b, 0xff, 9, 1];
const INFORMATION_NOT_REPORTED: usize = usize::MAX;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Value {
	flags: u8,
	bytes: Vec<u8>,
}

/// Exact native names, flags and binary values; independent of enumeration order.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct EaSnapshot(BTreeMap<Vec<u8>, Value>);

#[repr(C, align(4))]
struct Buffer([u8; MAX_BYTES]);

#[derive(Clone, Copy, Debug)]
struct SetReport {
	returned: NTSTATUS,
	completion: Option<NTSTATUS>,
	information: Option<usize>,
}

impl SetReport {
	fn returned_success(self) -> bool {
		self.returned == STATUS_SUCCESS
	}

	fn successful(self) -> bool {
		self.returned_success() && self.completion_agrees()
	}

	fn refused_by_conflict(self) -> bool {
		matches!(
			self.returned,
			STATUS_SHARING_VIOLATION | STATUS_TRANSACTIONAL_CONFLICT
		) && self.completion_agrees()
	}

	fn completion_agrees(self) -> bool {
		self.completion.is_none_or(|status| status == self.returned)
	}
}

impl fmt::Display for SetReport {
	fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(output, "returned={:#010x}", self.returned)?;
		match self.completion {
			Some(status) => write!(output, " completion={status:#010x}")?,
			None => output.write_str(" completion=unreported")?,
		}
		match self.information {
			Some(information) => write!(output, " information={information}"),
			None => output.write_str(" information=unreported"),
		}
	}
}

/// Requires a synchronous owned fixture handle with READ_EA and WRITE_EA access.
pub(super) fn seed(file: &File) -> io::Result<()> {
	if !read(file)?.0.is_empty() {
		return Err(invalid(
			"EA fixture must initially have no extended attributes",
		));
	}
	let (buffer, length) = fixture_buffer()?;
	let report = set(file, &buffer, length)?;
	if !report.successful() {
		return Err(io::Error::other(format!("seed fixture EAs: {report}")));
	}
	if read(file)? != parse(&buffer.0[..length])? {
		return Err(invalid("native EA seed readback differs from fixture"));
	}
	Ok(())
}

fn marked_snapshot(original: &EaSnapshot) -> io::Result<EaSnapshot> {
	let mut values = original.0.clone();
	let value = values
		.get_mut(FIRST_NAME)
		.filter(|value| value.flags == 0 && value.bytes == FIRST_VALUE)
		.ok_or_else(|| invalid("the original seeded EA marker is absent or changed"))?;
	value.bytes = MARKER_VALUE.to_vec();
	Ok(EaSnapshot(values))
}

fn set_marker(file: &File) -> io::Result<SetReport> {
	let mut buffer = Buffer([0; MAX_BYTES]);
	let length = encode_fixture_entry(&mut buffer, 0, 0, FIRST_NAME, MARKER_VALUE)?;
	set(file, &buffer, length)
}

fn set(file: &File, buffer: &Buffer, length: usize) -> io::Result<SetReport> {
	let length = u32::try_from(length).map_err(|_| invalid("EA fixture size overflow"))?;
	let mut completion = IO_STATUS_BLOCK {
		Information: INFORMATION_NOT_REPORTED,
		..Default::default()
	};
	completion.Anonymous.Status = STATUS_PENDING;
	// SAFETY: the caller supplies a synchronous live fixture handle. The aligned,
	// initialized input and status block remain alive until synchronous completion.
	let returned = unsafe {
		NtSetEaFile(
			file.as_raw_handle(),
			&raw mut completion,
			ptr::from_ref(buffer).cast(),
			length,
		)
	};
	pending_fail_stop(returned);
	// SAFETY: Status was initialized and is the active union member for NT I/O completion.
	let completed = unsafe { completion.Anonymous.Status };
	Ok(SetReport {
		returned,
		completion: (completed != STATUS_PENDING).then_some(completed),
		information: (completion.Information != INFORMATION_NOT_REPORTED)
			.then_some(completion.Information),
	})
}
/// Requires a synchronous fixture handle with READ_EA; never changes the data cursor.
pub(super) fn read(file: &File) -> io::Result<EaSnapshot> {
	let mut all = BTreeMap::new();
	let mut total = 0_usize;
	for query in 0..MAX_QUERIES {
		let mut buffer = Buffer([0; MAX_BYTES]);
		let mut completion = IO_STATUS_BLOCK::default();
		// SAFETY: aligned output and IOSB live through the synchronous operation.
		// No list or index restricts enumeration; restart only the first query.
		// EA enumeration has its own cursor and does not seek the file contents.
		let status = unsafe {
			NtQueryEaFile(
				file.as_raw_handle(),
				&raw mut completion,
				ptr::from_mut(&mut buffer).cast(),
				u32::try_from(MAX_BYTES).map_err(|_| invalid("EA buffer size overflow"))?,
				false,
				ptr::null(),
				0,
				ptr::null(),
				query == 0,
			)
		};
		pending_fail_stop(status);
		if status == STATUS_NO_MORE_EAS || (status == STATUS_NO_EAS_ON_FILE && query == 0) {
			if completion.Information != 0 {
				return Err(invalid("terminal EA status returned unexpected bytes"));
			}
			return Ok(EaSnapshot(all));
		}
		// Partial-buffer warnings are errors, never an accepted complete snapshot.
		completed(query, status, &completion)?;
		let bytes = buffer
			.0
			.get(..completion.Information)
			.filter(|bytes| !bytes.is_empty())
			.ok_or_else(|| invalid("invalid successful EA byte count"))?;
		total = total
			.checked_add(bytes.len())
			.filter(|total| *total <= MAX_BYTES)
			.ok_or_else(|| invalid("EA enumeration byte budget exceeded"))?;
		for (name, value) in parse(bytes)?.0 {
			if all.insert(name, value).is_some() {
				return Err(invalid("duplicate EA name across enumeration pages"));
			}
		}
		if all.len() > MAX_ENTRIES {
			return Err(invalid("EA enumeration entry budget exceeded"));
		}
	}
	Err(invalid("EA enumeration did not reach a terminal status"))
}

fn pending_fail_stop(status: NTSTATUS) {
	if status == STATUS_PENDING {
		// A violated synchronous-handle invariant must not free kernel output storage.
		std::process::abort();
	}
}

fn completed(query_index: usize, status: NTSTATUS, completion: &IO_STATUS_BLOCK) -> io::Result<()> {
	pending_fail_stop(status);
	if status != STATUS_SUCCESS {
		return Err(io::Error::other(QueryError::Returned {
			query_index,
			returned_ntstatus: status,
		}));
	}
	// SAFETY: only the Status union member is written for completed NT I/O.
	let final_status = unsafe { completion.Anonymous.Status };
	if final_status != STATUS_SUCCESS {
		return Err(io::Error::other(QueryError::Completion {
			query_index,
			returned_ntstatus: status,
			completion_ntstatus: final_status,
		}));
	}
	Ok(())
}

fn fixture_buffer() -> io::Result<(Buffer, usize)> {
	let mut buffer = Buffer([0; MAX_BYTES]);
	let first_size = HEADER_BYTES + FIRST_NAME.len() + 1 + FIRST_VALUE.len();
	let second = first_size.next_multiple_of(ENTRY_ALIGNMENT);
	encode_fixture_entry(&mut buffer, 0, second, FIRST_NAME, FIRST_VALUE)?;
	let end = encode_fixture_entry(&mut buffer, second, 0, SECOND_NAME, SECOND_VALUE)?;
	Ok((buffer, end))
}

fn encode_fixture_entry(
	buffer: &mut Buffer,
	offset: usize,
	next: usize,
	name: &[u8],
	value: &[u8],
) -> io::Result<usize> {
	buffer.0[offset..offset + 4].copy_from_slice(
		&u32::try_from(next)
			.map_err(|_| invalid("fixture EA offset overflow"))?
			.to_le_bytes(),
	);
	buffer.0[offset + 5] =
		u8::try_from(name.len()).map_err(|_| invalid("fixture EA name overflow"))?;
	buffer.0[offset + 6..offset + 8].copy_from_slice(
		&u16::try_from(value.len())
			.map_err(|_| invalid("fixture EA value overflow"))?
			.to_le_bytes(),
	);
	let start = offset + HEADER_BYTES;
	buffer.0[start..start + name.len()].copy_from_slice(name);
	let value_start = start + name.len() + 1;
	buffer.0[value_start..value_start + value.len()].copy_from_slice(value);
	Ok(value_start + value.len())
}

fn parse(bytes: &[u8]) -> io::Result<EaSnapshot> {
	if bytes.is_empty() || bytes.len() > MAX_BYTES {
		return Err(invalid("empty or oversized EA page"));
	}
	let mut entries = BTreeMap::new();
	let mut offset = 0_usize;
	loop {
		let record = bytes
			.get(offset..)
			.filter(|part| part.len() >= HEADER_BYTES)
			.ok_or_else(|| invalid("truncated EA header"))?;
		let next = u32::from_le_bytes(
			record[..4]
				.try_into()
				.map_err(|_| invalid("EA next offset"))?,
		);
		let next = usize::try_from(next).map_err(|_| invalid("EA next offset overflow"))?;
		let flags = record[4];
		let name_len = usize::from(record[5]);
		let value_len = usize::from(u16::from_le_bytes([record[6], record[7]]));
		if flags != 0 && flags != FILE_NEED_EA {
			return Err(invalid("unknown EA flags"));
		}
		if name_len == 0 || name_len == usize::from(u8::MAX) || value_len == 0 {
			return Err(invalid("invalid EA name or empty/deleted EA value"));
		}
		let terminator = HEADER_BYTES
			.checked_add(name_len)
			.ok_or_else(|| invalid("EA name overflow"))?;
		let value_start = terminator
			.checked_add(1)
			.ok_or_else(|| invalid("EA terminator overflow"))?;
		let end = value_start
			.checked_add(value_len)
			.ok_or_else(|| invalid("EA value overflow"))?;
		let name = record
			.get(HEADER_BYTES..terminator)
			.ok_or_else(|| invalid("truncated EA name"))?;
		if name
			.iter()
			.any(|byte| !byte.is_ascii() || *byte < b' ' || b"\\/:*?\"<>|,+=[];".contains(byte))
			|| record.get(terminator) != Some(&0)
		{
			return Err(invalid("invalid EA name or missing NUL terminator"));
		}
		let value = record
			.get(value_start..end)
			.ok_or_else(|| invalid("truncated EA value"))?;
		if entries
			.insert(
				name.to_vec(),
				Value {
					flags,
					bytes: value.to_vec(),
				},
			)
			.is_some()
		{
			return Err(invalid("duplicate EA name"));
		}
		if entries.len() > MAX_ENTRIES {
			return Err(invalid("EA page entry budget exceeded"));
		}
		if next == 0 {
			if end != record.len() {
				return Err(invalid("unexpected trailing EA bytes"));
			}
			return Ok(EaSnapshot(entries));
		}
		if next % ENTRY_ALIGNMENT != 0 || next < end {
			return Err(invalid("misaligned or overlapping EA next entry"));
		}
		offset = offset
			.checked_add(next)
			.filter(|next| *next < bytes.len())
			.ok_or_else(|| invalid("EA next entry outside page"))?;
	}
}

fn invalid(reason: &'static str) -> io::Error {
	io::Error::new(io::ErrorKind::InvalidData, reason)
}

#[cfg(test)]
#[path = "ea/parser_test.rs"]
mod parser_test;

#[cfg(test)]
#[path = "ea/preopened_actor.rs"]
mod preopened_actor;

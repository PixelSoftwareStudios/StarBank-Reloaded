use std::{io, mem::size_of};

// FILE_NAMES_INFORMATION carries a 12-byte fixed header followed by counted UTF-16.
pub(super) const NEXT_OFFSET: usize = 0;
pub(super) const NAME_LENGTH_OFFSET: usize = 8;
pub(super) const NAME_OFFSET: usize = 12;
pub(super) const RECORD_ALIGNMENT: usize = size_of::<u32>();
// Permit final alignment padding, up to one machine word minus one byte.
const MAX_TAIL_PADDING: usize = size_of::<u64>() - 1;
const MAX_NAME_UNITS: usize = 255;
const UTF16_UNIT_BYTES: usize = size_of::<u16>();
const DOT: u16 = b'.' as u16;
const INVALID_LEAF_UNITS: [u16; 4] = [0, b':' as u16, b'/' as u16, b'\\' as u16];

pub(super) fn parse_names(mut remaining: &[u8]) -> io::Result<Vec<Vec<u16>>> {
	let mut names = Vec::new();
	loop {
		let next = field(remaining, NEXT_OFFSET)?;
		let length = field(remaining, NAME_LENGTH_OFFSET)?;
		if length == 0
			|| length % UTF16_UNIT_BYTES != 0
			|| length / UTF16_UNIT_BYTES > MAX_NAME_UNITS
		{
			return Err(invalid_record());
		}
		let end = NAME_OFFSET + length;
		let encoded = remaining.get(NAME_OFFSET..end).ok_or_else(invalid_record)?;
		let (units, _) = encoded.as_chunks::<UTF16_UNIT_BYTES>();
		let name = units
			.iter()
			.copied()
			.map(u16::from_le_bytes)
			.collect::<Vec<_>>();
		if name.iter().any(|unit| INVALID_LEAF_UNITS.contains(unit)) {
			return Err(invalid_record());
		}
		if name.as_slice() != [DOT] && name.as_slice() != [DOT, DOT] {
			names.push(name);
		}

		if next == 0 {
			if remaining.len() - end > MAX_TAIL_PADDING {
				return Err(invalid_record());
			}
			return Ok(names);
		}
		if next < end || !next.is_multiple_of(RECORD_ALIGNMENT) || next >= remaining.len() {
			return Err(invalid_record());
		}
		remaining = &remaining[next..];
	}
}

fn field(bytes: &[u8], offset: usize) -> io::Result<usize> {
	let encoded = bytes
		.get(offset..offset + size_of::<u32>())
		.ok_or_else(invalid_record)?;
	let encoded = encoded.try_into().map_err(|_| invalid_record())?;
	usize::try_from(u32::from_le_bytes(encoded)).map_err(|_| invalid_record())
}

fn invalid_record() -> io::Error {
	io::Error::new(
		io::ErrorKind::InvalidData,
		"invalid Windows directory record",
	)
}

#[cfg(test)]
mod tests;

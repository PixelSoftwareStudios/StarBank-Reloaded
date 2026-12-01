use super::*;

fn fixture() -> Vec<u8> {
	let (buffer, length) = fixture_buffer().expect("bounded fixture encoding");
	buffer.0[..length].to_vec()
}

#[test]
fn exact_binary_eas_preserve_flags_and_ignore_enumeration_order() {
	let bytes = fixture();
	let parsed = parse(&bytes).expect("two complete records");
	assert_eq!(parsed.0.len(), 2);
	assert_eq!(parsed.0[FIRST_NAME].bytes, FIRST_VALUE);
	assert_eq!(parsed.0[SECOND_NAME].bytes, SECOND_VALUE);
	assert_eq!(parsed.0[FIRST_NAME].flags, 0);
	let second = usize::try_from(u32::from_le_bytes(bytes[..4].try_into().unwrap())).unwrap();
	let mut reverse = bytes[second..].to_vec();
	let next = reverse.len().next_multiple_of(ENTRY_ALIGNMENT);
	reverse.resize(next, 0xa5); // Alignment bytes have no semantic content.
	reverse[..4].copy_from_slice(&u32::try_from(next).unwrap().to_le_bytes());
	reverse.extend_from_slice(&bytes[..second]);
	reverse[next..next + 4].fill(0);
	// Remove only the former first record's alignment padding at the new tail.
	let first_end = HEADER_BYTES + FIRST_NAME.len() + 1 + FIRST_VALUE.len();
	reverse.truncate(next + first_end);
	assert_eq!(parse(&reverse).unwrap(), parsed);
	let mut needed = bytes;
	needed[4] = FILE_NEED_EA;
	assert_ne!(parse(&needed).unwrap(), parsed);
}

#[test]
fn rejects_every_truncated_fixture_prefix() {
	let bytes = fixture();
	for length in 0..bytes.len() {
		assert!(
			parse(&bytes[..length]).is_err(),
			"accepted truncation at {length}"
		);
	}
}

#[test]
fn rejects_misaligned_overlapping_and_out_of_page_chains() {
	let original = fixture();
	for next in [
		1_u32,
		4,
		9,
		10,
		u32::MAX,
		u32::try_from(original.len()).unwrap(),
	] {
		let mut bytes = original.clone();
		bytes[..4].copy_from_slice(&next.to_le_bytes());
		assert!(
			parse(&bytes).is_err(),
			"accepted invalid next offset {next}"
		);
	}
	let mut trailing = original;
	trailing.push(0);
	assert!(parse(&trailing).is_err());
}

#[test]
fn rejects_invalid_names_flags_terminators_and_deleted_values() {
	let original = fixture();
	for (index, value) in [
		(4, 1),
		(4, 0xff),
		(5, 0),
		(5, 255),
		(HEADER_BYTES, 0),
		(HEADER_BYTES, 0x80),
		(HEADER_BYTES, b':'),
		(HEADER_BYTES + FIRST_NAME.len(), b'x'),
	] {
		let mut bytes = original.clone();
		bytes[index] = value;
		assert!(parse(&bytes).is_err(), "accepted invalid byte at {index}");
	}
	let mut deleted = original;
	deleted[6..8].fill(0);
	assert!(
		parse(&deleted).is_err(),
		"zero-length deletion must not become a present EA"
	);
}

#[test]
fn rejects_duplicate_names_and_entry_budget_exhaustion() {
	let original = fixture();
	let mut duplicate = original.clone();
	let second = usize::try_from(u32::from_le_bytes(original[..4].try_into().unwrap())).unwrap();
	duplicate[second + HEADER_BYTES..second + HEADER_BYTES + FIRST_NAME.len()]
		.copy_from_slice(FIRST_NAME);
	assert!(parse(&duplicate).is_err());
	let mut many = Vec::new();
	for index in 0..=MAX_ENTRIES {
		let name = format!("EA_{index:03}");
		let raw = HEADER_BYTES + name.len() + 1 + 1;
		let size = raw.next_multiple_of(ENTRY_ALIGNMENT);
		let start = many.len();
		many.resize(start + size, 0);
		let next = if index == MAX_ENTRIES {
			0
		} else {
			u32::try_from(size).unwrap()
		};
		many[start..start + 4].copy_from_slice(&next.to_le_bytes());
		many[start + 5] = u8::try_from(name.len()).unwrap();
		many[start + 6] = 1;
		many[start + HEADER_BYTES..start + HEADER_BYTES + name.len()]
			.copy_from_slice(name.as_bytes());
		many[start + raw - 1] = 0xff;
		if index == MAX_ENTRIES {
			many.truncate(start + raw);
		}
	}
	assert!(parse(&many).is_err());
}

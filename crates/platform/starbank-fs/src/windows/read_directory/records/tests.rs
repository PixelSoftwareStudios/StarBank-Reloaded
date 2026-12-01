use super::*;

fn record(name: &[u16], followed: bool) -> Vec<u8> {
	let length = name.len() * UTF16_UNIT_BYTES;
	let end = NAME_OFFSET + length;
	let mut bytes = vec![
		0;
		if followed {
			end.next_multiple_of(RECORD_ALIGNMENT)
		} else {
			end
		}
	];
	let next = if followed {
		u32::try_from(bytes.len()).unwrap()
	} else {
		0
	};
	bytes[NEXT_OFFSET..NEXT_OFFSET + 4].copy_from_slice(&next.to_le_bytes());
	bytes[NAME_LENGTH_OFFSET..NAME_LENGTH_OFFSET + 4]
		.copy_from_slice(&u32::try_from(length).unwrap().to_le_bytes());
	let (slots, _) = bytes[NAME_OFFSET..end].as_chunks_mut::<UTF16_UNIT_BYTES>();
	for (unit, slot) in name.iter().zip(slots) {
		*slot = unit.to_le_bytes();
	}
	bytes
}

#[test]
fn parses_counted_native_names_and_skips_only_dot_entries() {
	let unicode: Vec<_> = "É𐀀.sc2bank.bak".encode_utf16().collect();
	let native_surrogate = vec![0xd800, b'x' as u16];
	let mut page = record(&[DOT], true);
	page.extend(record(&[DOT, DOT], true));
	page.extend(record(&unicode, true));
	page.extend(record(&native_surrogate, false));
	assert_eq!(parse_names(&page).unwrap(), [unicode, native_surrogate]);
	assert!(parse_names(&record(&[DOT], false)).unwrap().is_empty());
}

#[test]
fn rejects_every_truncation_before_the_terminal_name_is_complete() {
	let mut page = record(&"Backup".encode_utf16().collect::<Vec<_>>(), true);
	page.extend(record(&"É𐀀".encode_utf16().collect::<Vec<_>>(), false));
	for end in 0..page.len() {
		assert!(
			parse_names(&page[..end]).is_err(),
			"unexpected accepted prefix {end}"
		);
	}
	assert_eq!(parse_names(&page).unwrap().len(), 2);
}

#[test]
fn rejects_invalid_name_width_bounds_and_delimiters() {
	for length in [0_u32, 1, 3, (MAX_NAME_UNITS as u32 + 1) * 2, u32::MAX] {
		let mut bytes = record(&[b'x' as u16], false);
		bytes[NAME_LENGTH_OFFSET..NAME_LENGTH_OFFSET + 4].copy_from_slice(&length.to_le_bytes());
		assert!(
			parse_names(&bytes).is_err(),
			"accepted name length {length}"
		);
	}
	for unit in INVALID_LEAF_UNITS {
		assert!(parse_names(&record(&[b'x' as u16, unit], false)).is_err());
	}
	assert_eq!(
		parse_names(&record(&[b'x' as u16; MAX_NAME_UNITS], false)).unwrap()[0].len(),
		MAX_NAME_UNITS
	);
}

#[test]
fn rejects_cursor_overlap_unaligned_offset_premature_stop_and_terminal_garbage() {
	let first = record(&[b'a' as u16], true);
	let middle = record(&[b'b' as u16], true);
	let last = record(&[b'c' as u16], false);
	let mut page = first.clone();
	page.extend(&middle);
	page.extend(&last);
	assert_eq!(parse_names(&page).unwrap().len(), 3);
	for next in [0, 4, 13, 15, 17, u32::MAX] {
		let mut bad = page.clone();
		bad[NEXT_OFFSET..NEXT_OFFSET + 4].copy_from_slice(&next.to_le_bytes());
		assert!(parse_names(&bad).is_err(), "accepted cursor offset {next}");
	}
	let mut padded = last;
	padded.resize(padded.len() + MAX_TAIL_PADDING, 0);
	assert_eq!(parse_names(&padded).unwrap().len(), 1);
	padded.push(0);
	assert!(parse_names(&padded).is_err());
}

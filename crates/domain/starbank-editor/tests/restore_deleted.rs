use sc2bank::{LimitKind, Limits, ParseErrorKind, ValueKind, XmlEncoding};
use starbank_core::Revision;
use starbank_editor::{
	EditorError, OccurrenceChange, OccurrenceId, Session, StructureChange, ValueChange,
};

fn encode(text: &str, encoding: XmlEncoding) -> Vec<u8> {
	let units = std::iter::once(0xfeff).chain(text.encode_utf16());
	match encoding {
		XmlEncoding::Utf8 => text.as_bytes().to_vec(),
		XmlEncoding::Utf16Le => units.flat_map(u16::to_le_bytes).collect(),
		XmlEncoding::Utf16Be => units.flat_map(u16::to_be_bytes).collect(),
	}
}

fn section(session: &Session, index: usize) -> OccurrenceId {
	session
		.id_of_section(session.document().sections()[index].id())
		.unwrap()
}

fn key(session: &Session, section: usize, index: usize) -> OccurrenceId {
	session
		.id_of_key(session.document().sections()[section].keys()[index].id())
		.unwrap()
}

fn value(session: &Session, section: usize, key: usize, index: usize) -> OccurrenceId {
	session
		.id_of_value(session.document().sections()[section].keys()[key].values()[index].id())
		.unwrap()
}

fn structure(session: &mut Session, edit: StructureChange<'_>) -> Revision {
	session
		.apply_structure(session.revision(), edit)
		.unwrap()
		.revision
}

fn removed_can_revert(session: &Session, id: OccurrenceId) -> bool {
	let diff = session.opening_diff().unwrap();
	let row = diff.changes.iter().find(|row| row.id == id).unwrap();
	assert!(matches!(row.change, OccurrenceChange::Removed(_)));
	row.can_revert
}

#[test]
fn restores_deleted_value_in_all_native_encodings_after_independent_edit() {
	const PREFIX: &str = "<Bank>\r\n<!-- 🌟 retained --><Section name='星'><Key name='K'>";
	const DELETED: &str = "<Part int='&#x30;01'><Opaque chars='𐀀' /></Part >";
	const SUFFIX: &str = "</Key></Section>\r\n</Bank>";
	for encoding in [
		XmlEncoding::Utf8,
		XmlEncoding::Utf16Le,
		XmlEncoding::Utf16Be,
	] {
		let original = encode(
			&format!("{PREFIX}{DELETED}<Part int = '2'/>{SUFFIX}"),
			encoding,
		);
		let edited = encode(&format!("{PREFIX}<Part int = '55'/>{SUFFIX}"), encoding);
		let expected = encode(
			&format!("{PREFIX}{DELETED}<Part int = '55'/>{SUFFIX}"),
			encoding,
		);
		let mut session = Session::open(&original, Limits::default(), None).unwrap();
		let removed = value(&session, 0, 0, 0);
		let surviving = value(&session, 0, 0, 1);
		let parent = key(&session, 0, 0);
		let removal = structure(&mut session, StructureChange::RemoveValue { id: removed });
		let edit = session
			.set_values(
				removal,
				&[ValueChange {
					id: surviving,
					value: "55",
				}],
			)
			.unwrap();
		assert!(removed_can_revert(&session, removed));
		assert!(
			session
				.opening_diff()
				.unwrap()
				.changes
				.iter()
				.any(|row| row.id == surviving && row.can_revert)
		);
		assert!(matches!(
			session.revert_value(removal, removed),
			Err(EditorError::StaleRevision { .. })
		));
		assert!(
			matches!(session.revert_key(edit, removed), Err(EditorError::RevertUnavailable(id)) if id == removed)
		);
		assert_eq!(session.revision(), edit);
		assert_eq!(session.document().source(), edited);

		let restored = session.revert_value(edit, removed).unwrap();
		assert_eq!(restored, edit.checked_next().unwrap());
		assert_eq!(session.document().source(), expected);
		assert_eq!(session.document().encoding(), encoding);
		assert_eq!(value(&session, 0, 0, 0), removed);
		assert_eq!(value(&session, 0, 0, 1), surviving);
		assert_eq!(key(&session, 0, 0), parent);
		let undone = session.undo(restored).unwrap();
		assert_eq!(session.document().source(), edited);
		assert_eq!(value(&session, 0, 0, 0), surviving);
		let _ = session.redo(undone).unwrap();
		assert_eq!(session.document().source(), expected);
		assert_eq!(value(&session, 0, 0, 0), removed);
	}
}

#[test]
fn restores_deleted_keys_in_opening_order_under_a_renamed_parent() {
	const OPENING: &str = "<Bank><Section name='S'><Key name='K'><Part int='1'/></Key><Key name='K'><Part int='2'/></Key><Key name='K'><Part int='3'/></Key></Section><Section name='S'/></Bank>";
	let mut session = Session::open(OPENING.as_bytes(), Limits::default(), None).unwrap();
	let parent = section(&session, 0);
	let first = key(&session, 0, 0);
	let second = key(&session, 0, 1);
	let third = key(&session, 0, 2);
	let second_child = value(&session, 0, 1, 0);
	let third_child = value(&session, 0, 2, 0);

	let _ = structure(&mut session, StructureChange::RemoveKey { id: second });
	let _ = structure(&mut session, StructureChange::RemoveKey { id: third });
	let _ = structure(
		&mut session,
		StructureChange::RenameSection {
			id: parent,
			name: "Renamed",
		},
	);
	assert!(removed_can_revert(&session, second));
	assert!(removed_can_revert(&session, third));
	assert!(!removed_can_revert(&session, second_child));
	assert!(!removed_can_revert(&session, third_child));

	let _ = session.revert_key(session.revision(), third).unwrap();
	assert_eq!(key(&session, 0, 0), first);
	assert_eq!(key(&session, 0, 1), third);
	let _ = session.revert_key(session.revision(), second).unwrap();
	assert_eq!(key(&session, 0, 0), first);
	assert_eq!(key(&session, 0, 1), second);
	assert_eq!(key(&session, 0, 2), third);
	assert_eq!(value(&session, 0, 1, 0), second_child);
	assert_eq!(value(&session, 0, 2, 0), third_child);
	assert_eq!(
		session.document().source(),
		OPENING.replacen("name='S'", "name='Renamed'", 1).as_bytes()
	);
}

#[test]
fn restores_final_section_before_trailing_signature_and_recovers_descendant_ids() {
	const OPENING: &[u8] = b"<Bank><!-- keep --><Section name='Deleted'><Key name='K'><Other str='exact'/></Key></Section><Signature value='opaque'/></Bank >";
	let mut session = Session::open(OPENING, Limits::default(), None).unwrap();
	let removed = section(&session, 0);
	let child_key = key(&session, 0, 0);
	let child_value = value(&session, 0, 0, 0);
	let revision = structure(&mut session, StructureChange::RemoveSection { id: removed });
	assert!(removed_can_revert(&session, removed));
	assert!(!removed_can_revert(&session, child_key));
	assert!(!removed_can_revert(&session, child_value));
	assert!(
		matches!(session.revert_key(revision, child_key), Err(EditorError::RevertUnavailable(id)) if id == child_key)
	);
	assert!(
		matches!(session.revert_value(revision, child_value), Err(EditorError::RevertUnavailable(id)) if id == child_value)
	);
	assert_eq!(session.revision(), revision);
	assert_eq!(
		session.document().source(),
		b"<Bank><!-- keep --><Signature value='opaque'/></Bank >"
	);
	let _ = session.revert_section(revision, removed).unwrap();
	assert_eq!(session.document().source(), OPENING);
	assert_eq!(section(&session, 0), removed);
	assert_eq!(key(&session, 0, 0), child_key);
	assert_eq!(value(&session, 0, 0, 0), child_value);
	assert!(session.opening_diff().unwrap().changes.is_empty());
}

#[test]
fn restores_deleted_values_before_added_siblings_without_guessing_by_name() {
	let mut session = Session::open(
		b"<Bank><Section><Key><Part int='1'/><Part int='2'/></Key></Section></Bank>",
		Limits::default(),
		None,
	)
	.unwrap();
	let original_key = key(&session, 0, 0);
	let first = value(&session, 0, 0, 0);
	let last = value(&session, 0, 0, 1);
	let _ = structure(&mut session, StructureChange::RemoveValue { id: first });
	let _ = structure(&mut session, StructureChange::RemoveValue { id: last });
	let _ = structure(
		&mut session,
		StructureChange::AddValue {
			key: original_key,
			name: "Part",
			kind: &ValueKind::Int,
			value: "3",
		},
	);
	let added = value(&session, 0, 0, 0);
	assert!(removed_can_revert(&session, last));
	let diff = session.opening_diff().unwrap();
	let row = diff.changes.iter().find(|row| row.id == added).unwrap();
	assert!(matches!(row.change, OccurrenceChange::Added(_)));
	assert!(!row.can_revert);
	let _ = session.revert_value(session.revision(), last).unwrap();
	let _ = session.revert_value(session.revision(), first).unwrap();
	assert_eq!(value(&session, 0, 0, 0), first);
	assert_eq!(value(&session, 0, 0, 1), last);
	assert_eq!(value(&session, 0, 0, 2), added);
	assert_eq!(session.document().source(), br#"<Bank><Section><Key><Part int='1'/><Part int='2'/><Part int="3"/></Key></Section></Bank>"#);
}

#[test]
fn raw_replacement_cannot_reinsert_opening_sections_even_with_a_bank_anchor() {
	const OPENING: &[u8] = b"<Bank><Section name='First'/></Bank>";
	let mut session = Session::open(OPENING, Limits::default(), None).unwrap();
	let original = section(&session, 0);
	let removed = structure(
		&mut session,
		StructureChange::RemoveSection { id: original },
	);
	assert!(removed_can_revert(&session, original));
	let raw = b"<Bank><!-- independent raw edit --></Bank>";
	let revision = session.replace_raw(removed, raw).unwrap();
	assert!(!removed_can_revert(&session, original));
	assert!(
		matches!(session.revert_section(revision, original), Err(EditorError::RevertUnavailable(id)) if id == original)
	);
	assert_eq!(session.document().source(), raw);
	assert_eq!(session.revision(), revision);
	let undone = session.undo(revision).unwrap();
	assert_eq!(session.document().source(), b"<Bank></Bank>");
	assert!(session.can_redo());
	assert!(removed_can_revert(&session, original));
	let _ = session.revert_section(undone, original).unwrap();
	assert_eq!(section(&session, 0), original);
	assert_eq!(session.document().source(), OPENING);
	assert!(!session.can_redo());
}

#[test]
fn restoration_obeys_native_byte_and_aggregate_xml_limits_atomically() {
	const OPENING: &[u8] = b"<Bank><Section name='A'><Key name='Old'/></Section></Bank>";
	for limits in [
		Limits {
			document_bytes: OPENING.len(),
			..Limits::default()
		},
		Limits {
			nodes: 3,
			..Limits::default()
		},
	] {
		let mut session = Session::open(OPENING, limits, None).unwrap();
		let deleted = key(&session, 0, 0);
		let parent = section(&session, 0);
		let _ = structure(&mut session, StructureChange::RemoveKey { id: deleted });
		let revision = structure(
			&mut session,
			StructureChange::AddKey {
				section: parent,
				name: "New",
			},
		);
		let source = session.document().source().to_vec();
		let new_id = key(&session, 0, 0);
		let fits = limits.document_bytes != OPENING.len();
		assert_eq!(removed_can_revert(&session, deleted), fits);
		let error = session.revert_key(revision, deleted).unwrap_err();
		if fits {
			assert!(
				matches!(error, EditorError::Parse(error) if error.kind() == ParseErrorKind::LimitExceeded(LimitKind::Nodes))
			);
		} else {
			assert!(matches!(error, EditorError::EditLimit));
		}
		assert_eq!(session.document().source(), source);
		assert_eq!(session.revision(), revision);
		assert_eq!(key(&session, 0, 0), new_id);
		assert!(!session.can_redo());
		let undo = session.undo(revision).unwrap();
		assert!(session.document().sections()[0].keys().is_empty());
		assert!(session.can_redo());
		let _ = session.redo(undo).unwrap();
		assert_eq!(session.document().source(), source);
		assert_eq!(key(&session, 0, 0), new_id);
	}
}

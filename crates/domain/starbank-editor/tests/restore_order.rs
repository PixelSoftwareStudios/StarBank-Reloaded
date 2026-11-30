use sc2bank::{Limits, XmlEncoding};
use starbank_editor::{OccurrenceId, Session, StructureChange, ValueChange};

const ENCODINGS: [XmlEncoding; 3] = [
	XmlEncoding::Utf8,
	XmlEncoding::Utf16Le,
	XmlEncoding::Utf16Be,
];
const PREFIX: &str = "<Bank>\r\n<!-- 🧭 opaque &#x30; --><Section name='星'><Key name='Target'>";
const VALUES: [&str; 4] = [
	"<Value int='&#x30;01'/>",
	"<Value fixed = \"2.050\" />",
	"<Value string='left &amp; right'/>",
	"<Value opaque='𐀀' />",
];
const ALL_VALUES: u8 = (1 << VALUES.len()) - 1;
const ORIGINAL_OTHER: &str = "0007";
const EDITED_OTHER: &str = "9007199254740993";
// Sum of C(4,k) × (k!)² for k = 0, 1, 2, 3, 4.
const SCENARIOS_PER_ENCODING: usize = 749;

#[derive(Debug)]
struct Scenario<'a> {
	encoding: XmlEncoding,
	deletions: &'a [usize],
	restorations: &'a [usize],
}

impl Scenario<'_> {
	fn native_source(&self, active: u8, other: &str) -> Vec<u8> {
		// The expected source follows only fixture order and membership.
		let mut xml = PREFIX.to_owned();
		for (index, fragment) in VALUES.iter().enumerate() {
			if active & (1 << index) != 0 {
				xml.push_str(fragment);
			}
		}
		xml.push_str(&format!(
			"</Key><Key name='Unrelated'><Value int=\"{other}\"/></Key></Section></Bank>"
		));
		let units = std::iter::once(0xfeff).chain(xml.encode_utf16());
		match self.encoding {
			XmlEncoding::Utf8 => xml.into_bytes(),
			XmlEncoding::Utf16Le => units.flat_map(u16::to_le_bytes).collect(),
			XmlEncoding::Utf16Be => units.flat_map(u16::to_be_bytes).collect(),
		}
	}

	fn check(&self) {
		let mut session = Session::open(
			&self.native_source(ALL_VALUES, ORIGINAL_OTHER),
			Limits::default(),
			None,
		)
		.unwrap();
		let keys = session.document().sections()[0].keys();
		let target_key = session.id_of_key(keys[0].id()).unwrap();
		let ids = value_ids(&session, 0);
		let other_key = session.id_of_key(keys[1].id()).unwrap();
		let other_ids = value_ids(&session, 1);
		let mut active = ALL_VALUES;

		for &index in self.deletions {
			let revision = session.revision();
			let outcome = session
				.apply_structure(revision, StructureChange::RemoveValue { id: ids[index] })
				.unwrap_or_else(|error| panic!("{self:?}: delete {index}: {error}"));
			assert_eq!(outcome.revision, revision.checked_next().unwrap());
			active &= !(1 << index);
			self.check_state(&session, &ids, active, ORIGINAL_OTHER);
		}
		let revision = session.revision();
		let edited = session
			.set_values(
				revision,
				&[ValueChange {
					id: other_ids[0],
					value: EDITED_OTHER,
				}],
			)
			.unwrap();
		assert_eq!(edited, revision.checked_next().unwrap());
		self.check_state(&session, &ids, active, EDITED_OTHER);

		for &index in self.restorations {
			let before = active;
			let revision = session.revision();
			let restored = session
				.revert_value(revision, ids[index])
				.unwrap_or_else(|error| panic!("{self:?}: restore {index}: {error}"));
			assert_eq!(restored, revision.checked_next().unwrap());
			active |= 1 << index;
			self.check_state(&session, &ids, active, EDITED_OTHER);

			let undone = session.undo(restored).unwrap();
			self.check_state(&session, &ids, before, EDITED_OTHER);
			let _ = session.redo(undone).unwrap();
			self.check_state(&session, &ids, active, EDITED_OTHER);
		}
		assert_eq!(active, ALL_VALUES, "{self:?}");
		let keys = session.document().sections()[0].keys();
		assert_eq!(
			session.id_of_key(keys[0].id()),
			Some(target_key),
			"{self:?}"
		);
		assert_eq!(session.id_of_key(keys[1].id()), Some(other_key), "{self:?}");
		assert_eq!(value_ids(&session, 1), other_ids, "{self:?}");
	}

	fn check_state(&self, session: &Session, ids: &[OccurrenceId], active: u8, other: &str) {
		assert_eq!(
			session.document().source(),
			self.native_source(active, other),
			"{self:?}, active subset {active:04b}",
		);
		let expected_ids: Vec<_> = ids
			.iter()
			.copied()
			.enumerate()
			.filter_map(|(index, id)| (active & (1 << index) != 0).then_some(id))
			.collect();
		assert_eq!(
			value_ids(session, 0),
			expected_ids,
			"{self:?}, active subset {active:04b}",
		);
	}
}

fn value_ids(session: &Session, key_index: usize) -> Vec<OccurrenceId> {
	session.document().sections()[0].keys()[key_index]
		.values()
		.iter()
		.map(|value| session.id_of_value(value.id()).unwrap())
		.collect()
}

fn collect_orders(remaining: u8, order: &mut Vec<usize>, orders: &mut Vec<Vec<usize>>) {
	if remaining == 0 {
		orders.push(order.clone());
		return;
	}
	for index in 0..VALUES.len() {
		let bit = 1 << index;
		if remaining & bit != 0 {
			order.push(index);
			collect_orders(remaining & !bit, order, orders);
			order.pop();
		}
	}
}

#[test]
fn restores_opening_order_and_identity_for_every_four_sibling_delete_and_restore_order() {
	for encoding in ENCODINGS {
		let mut scenarios = 0;
		for subset in 0..=ALL_VALUES {
			let mut orders = Vec::new();
			collect_orders(subset, &mut Vec::new(), &mut orders);
			for deletions in &orders {
				for restorations in &orders {
					Scenario {
						encoding,
						deletions,
						restorations,
					}
					.check();
					scenarios += 1;
				}
			}
		}
		assert_eq!(scenarios, SCENARIOS_PER_ENCODING, "{encoding:?}");
	}
}

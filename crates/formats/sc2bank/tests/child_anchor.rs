use sc2bank::{
	BankDocument, ChildContainer, Limits, StructuralEdit, StructuralEditError,
	apply_structural_edit, parse,
};

#[derive(Clone, Copy, Debug)]
enum Encoding {
	Utf8,
	Utf8Bom,
	Utf16Le,
	Utf16Be,
}

const ENCODINGS: [Encoding; 4] = [
	Encoding::Utf8,
	Encoding::Utf8Bom,
	Encoding::Utf16Le,
	Encoding::Utf16Be,
];

fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
	match encoding {
		Encoding::Utf8 => text.as_bytes().to_vec(),
		Encoding::Utf8Bom => [b"\xEF\xBB\xBF".as_slice(), text.as_bytes()].concat(),
		Encoding::Utf16Le => [
			b"\xFF\xFE".to_vec(),
			text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
		]
		.concat(),
		Encoding::Utf16Be => [
			b"\xFE\xFF".to_vec(),
			text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
		]
		.concat(),
	}
}

fn assert_anchor(
	document: &BankDocument,
	container: ChildContainer<'_>,
	prefix: &str,
	encoding: Encoding,
) {
	let before = document.source().to_vec();
	assert_eq!(
		document.child_insertion_offset(container).unwrap(),
		encode(prefix, encoding).len(),
		"native byte anchor for {container:?} in {encoding:?}"
	);
	assert_eq!(
		document.source(),
		before,
		"anchor query does not mutate XML"
	);
}

#[test]
fn anchors_use_actual_closing_tags_and_native_offsets_with_unicode_and_comments() {
	let xml = "<Bank><!-- fake </Bank> --><Section name='雪'><Key name='K'><Value string='🙂'/><!-- fake </Key> --></Key \t><!-- fake </Section> --></Section ><!-- tail </Bank> --></Bank><!--outside </Bank> -->";
	for encoding in ENCODINGS {
		let bytes = encode(xml, encoding);
		let document = parse(&bytes, Limits::default()).unwrap();
		let section = &document.sections()[0];
		let key = &section.keys()[0];
		for (container, marker) in [
			(ChildContainer::Bank, "</Bank><!--outside"),
			(ChildContainer::Section(section), "</Section >"),
			(ChildContainer::Key(key), "</Key \t>"),
		] {
			assert_anchor(
				&document,
				container,
				&xml[..xml.find(marker).unwrap()],
				encoding,
			);
		}
		assert_eq!(document.source(), bytes);
	}
}

#[test]
fn explicitly_closed_empty_parents_keep_an_insertion_anchor() {
	for encoding in ENCODINGS {
		let bank_xml = "<Bank></Bank>";
		let bank = parse(&encode(bank_xml, encoding), Limits::default()).unwrap();
		assert_anchor(&bank, ChildContainer::Bank, "<Bank>", encoding);
		let section_xml = "<Bank><Section name='Empty'></Section></Bank>";
		let section = parse(&encode(section_xml, encoding), Limits::default()).unwrap();
		assert_anchor(
			&section,
			ChildContainer::Section(&section.sections()[0]),
			"<Bank><Section name='Empty'>",
			encoding,
		);
		let key_xml = "<Bank><Section><Key name='Empty'></Key></Section></Bank>";
		let key = parse(&encode(key_xml, encoding), Limits::default()).unwrap();
		assert_anchor(
			&key,
			ChildContainer::Key(&key.sections()[0].keys()[0]),
			"<Bank><Section><Key name='Empty'>",
			encoding,
		);
	}
}

#[test]
fn bank_anchor_preserves_the_existing_trailing_signature_convention() {
	for xml in [
		"<Bank><Section name='S'/><!--before--><Signature value='old'/><!--after--></Bank>",
		"<Bank><!--only child--><Signature value='old'/></Bank>",
		"<Bank><Signature value='old'/><Section name='S'/></Bank>",
	] {
		for encoding in ENCODINGS {
			let document = parse(&encode(xml, encoding), Limits::default()).unwrap();
			let offset = document
				.child_insertion_offset(ChildContainer::Bank)
				.unwrap();
			let marker = if xml.ends_with("<Section name='S'/></Bank>") {
				"</Bank>"
			} else {
				"<Signature"
			};
			assert_anchor(
				&document,
				ChildContainer::Bank,
				&xml[..xml.find(marker).unwrap()],
				encoding,
			);
			let added = apply_structural_edit(
				&document,
				StructuralEdit::AddSection { name: "Restored" },
				Limits::default(),
			)
			.unwrap();
			let inserted = added
				.document
				.sections()
				.iter()
				.find(|section| section.name() == Some("Restored"))
				.unwrap();
			assert_eq!(
				inserted.source_range().start,
				offset,
				"same anchor as AddSection"
			);
		}
	}
}

#[test]
fn self_closing_parents_are_rejected_without_changing_their_bytes() {
	for encoding in ENCODINGS {
		let bank = parse(&encode("<Bank/>", encoding), Limits::default()).unwrap();
		let nested = parse(
			&encode("<Bank><Section/><Section><Key/></Section></Bank>", encoding),
			Limits::default(),
		)
		.unwrap();
		for (document, container) in [
			(&bank, ChildContainer::Bank),
			(&nested, ChildContainer::Section(&nested.sections()[0])),
			(
				&nested,
				ChildContainer::Key(&nested.sections()[1].keys()[0]),
			),
		] {
			let before = document.source().to_vec();
			assert!(matches!(
				document.child_insertion_offset(container),
				Err(StructuralEditError::InvalidSourceSpan)
			));
			assert_eq!(document.source(), before);
		}
	}
}

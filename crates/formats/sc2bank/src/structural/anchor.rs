use std::ops::Range;

use crate::{BankDocument, Key, Section};

use super::{BANK, KEY, SECTION, StructuralEditError, source, text_range};

const CLOSING_TAG_OPEN: &str = "</";
const SIGNATURE: &str = "Signature";

/// A parsed parent whose children can receive an exact source insertion.
///
/// Borrowed sections and keys must come from the document receiving the query.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum ChildContainer<'doc> {
	/// The bank's section children.
	Bank,
	/// A section's key children.
	Section(&'doc Section),
	/// A key's value children.
	Key(&'doc Key),
}

impl BankDocument {
	/// Returns the native-byte position for an insertion after the parent's children.
	///
	/// Section and key anchors precede their actual closing tag. Bank anchors follow the
	/// existing add-section convention: they precede a signature following all sections,
	/// or otherwise the bank's closing tag. Comments and other untouched bytes stay in place.
	/// Supplied section/key references must belong to this document; membership is not scanned.
	/// This query neither changes the source nor expands self-closing parents.
	///
	/// # Errors
	///
	/// Rejects self-closing parents, invalid source spans and offsets that cannot be mapped
	/// to the original native encoding. Such parents require a structural replacement.
	pub fn child_insertion_offset<'doc>(
		&'doc self,
		container: ChildContainer<'doc>,
	) -> Result<usize, StructuralEditError> {
		let offset = match container {
			ChildContainer::Bank => {
				let closing = closing_offset(self, self.root_range.clone(), BANK)?;
				let trailing_signature = self.signature().filter(|signature| {
					self.sections().last().is_none_or(|section| {
						section.source_range().end <= signature.source_range().start
					})
				});
				if let Some(signature) = trailing_signature {
					let span = text_range(self, signature.source_range())?;
					if span.start < self.root_range.start || span.end > closing {
						return Err(StructuralEditError::InvalidSourceSpan);
					}
					source::opening_name(&self.source, span.clone(), SIGNATURE)?;
					span.start
				} else {
					closing
				}
			}
			ChildContainer::Section(section) => {
				closing_offset(self, text_range(self, section.source_range())?, SECTION)?
			}
			ChildContainer::Key(key) => {
				closing_offset(self, text_range(self, key.source_range())?, KEY)?
			}
		};
		self.native_range(offset..offset)
			.map(|span| span.start)
			.ok_or(StructuralEditError::InvalidSourceSpan)
	}
}

fn closing_offset(
	document: &BankDocument,
	span: Range<usize>,
	name: &str,
) -> Result<usize, StructuralEditError> {
	if source::is_empty_tag(&document.source, span.clone())? {
		return Err(StructuralEditError::InvalidSourceSpan);
	}
	source::closing_name(&document.source, span, name)?
		.start
		.checked_sub(CLOSING_TAG_OPEN.len())
		.ok_or(StructuralEditError::InvalidSourceSpan)
}

#[cfg(test)]
mod tests {
	use crate::{Limits, parse};

	use super::{ChildContainer, StructuralEditError};

	const SOURCE: &[u8] = b"<Bank><Section><Key></Key></Section></Bank>";

	#[test]
	fn malformed_root_section_and_key_spans_fail_closed() {
		let mut root = parse(SOURCE, Limits::default()).unwrap();
		root.root_range = 0..usize::MAX;
		assert!(matches!(
			root.child_insertion_offset(ChildContainer::Bank),
			Err(StructuralEditError::InvalidSourceSpan)
		));
		let mut section = parse(SOURCE, Limits::default()).unwrap();
		section.sections[0].source_range = 0..usize::MAX;
		assert!(matches!(
			section.child_insertion_offset(ChildContainer::Section(&section.sections[0])),
			Err(StructuralEditError::InvalidSourceSpan)
		));
		let mut key = parse(SOURCE, Limits::default()).unwrap();
		key.sections[0].keys[0].source_range = 0..usize::MAX;
		assert!(matches!(
			key.child_insertion_offset(ChildContainer::Key(&key.sections[0].keys[0])),
			Err(StructuralEditError::InvalidSourceSpan)
		));
		for document in [&root, &section, &key] {
			assert_eq!(document.source(), SOURCE);
		}
	}

	#[test]
	fn invalid_signature_span_cannot_bypass_the_bank_closing_check() {
		let source = b"<Bank><Signature value='old'/></Bank>";
		for span in [0..4, 0..usize::MAX] {
			let mut document = parse(source, Limits::default()).unwrap();
			document.signature.as_mut().unwrap().source_range = span;
			assert!(matches!(
				document.child_insertion_offset(ChildContainer::Bank),
				Err(StructuralEditError::InvalidSourceSpan)
			));
			assert_eq!(document.source(), source);
		}
	}

	#[test]
	fn misaligned_native_span_is_rejected_before_selecting_a_closing_tag() {
		let bytes = [
			b"\xFF\xFE".to_vec(),
			std::str::from_utf8(SOURCE)
				.unwrap()
				.encode_utf16()
				.flat_map(u16::to_le_bytes)
				.collect(),
		]
		.concat();
		let mut document = parse(&bytes, Limits::default()).unwrap();
		document.sections[0].keys[0].source_range.start += 1;
		assert!(matches!(
			document.child_insertion_offset(ChildContainer::Key(&document.sections[0].keys[0])),
			Err(StructuralEditError::InvalidSourceSpan)
		));
		assert_eq!(document.source(), bytes);
	}
}

use std::{collections::BTreeMap, ops::Range};

use sc2bank::{BankDocument, ChildContainer};

use super::{Node, OccurrenceKind, nodes};
use crate::{EditorError, OccurrenceId, Session};

pub(super) struct RestoreAnchors<'session, 'index> {
	session: &'session Session,
	current: &'index BTreeMap<OccurrenceId, Node<'session>>,
	siblings: BTreeMap<Option<OccurrenceId>, SiblingOffsets>,
	empty_offsets: BTreeMap<Option<OccurrenceId>, Option<usize>>,
}

#[derive(Default)]
struct SiblingOffsets {
	first_current: Option<usize>,
	// Opening starts are ordered within a parent, independent of current source offsets.
	surviving: Vec<(usize, Range<usize>)>,
}

impl<'session, 'index> RestoreAnchors<'session, 'index> {
	pub(super) fn new(
		session: &'session Session,
		opening: &BankDocument,
		current: &'index BTreeMap<OccurrenceId, Node<'session>>,
	) -> Result<Self, EditorError> {
		let mut siblings: BTreeMap<_, SiblingOffsets> = BTreeMap::new();
		if session.ids.same_raw_origin(&session.opening_ids) {
			for node in current.values() {
				let parent = node.parent_id(&session.ids)?;
				let first = &mut siblings.entry(parent).or_default().first_current;
				*first = Some(first.map_or(node.range.start, |start| start.min(node.range.start)));
			}
			for before in nodes(opening) {
				let id = before.id(&session.opening_ids)?;
				let Some(after) = current.get(&id) else {
					continue;
				};
				let parent = before.parent_id(&session.opening_ids)?;
				if before.kind() != after.kind() || parent != after.parent_id(&session.ids)? {
					return Err(EditorError::InconsistentProjection);
				}
				siblings
					.entry(parent)
					.or_default()
					.surviving
					.push((before.range.start, after.range.clone()));
			}
		}
		Ok(Self {
			session,
			current,
			siblings,
			empty_offsets: BTreeMap::new(),
		})
	}

	pub(super) fn offset(&mut self, original: &Node<'_>) -> Result<Option<usize>, EditorError> {
		if !self.session.ids.same_raw_origin(&self.session.opening_ids) {
			return Ok(None);
		}
		let parent = original.parent_id(&self.session.opening_ids)?;
		let Some(container) = (match parent {
			Some(id) => self.current.get(&id).and_then(|node| node.container),
			None => Some(ChildContainer::Bank),
		}) else {
			return Ok(None);
		};
		if !matches!(
			(original.kind(), container),
			(OccurrenceKind::Section, ChildContainer::Bank)
				| (OccurrenceKind::Key, ChildContainer::Section(_))
				| (OccurrenceKind::Value, ChildContainer::Key(_))
		) {
			return Err(EditorError::InconsistentProjection);
		}

		if let Some(siblings) = self.siblings.get(&parent) {
			let right = siblings
				.surviving
				.partition_point(|(start, _)| *start < original.range.start);
			if let Some((_, span)) = siblings.surviving.get(right) {
				return Ok(Some(span.start));
			}
			if let Some((_, span)) = siblings.surviving.last() {
				return Ok(Some(span.end));
			}
			return Ok(siblings.first_current);
		}

		// A large deleted sibling set can share one closing anchor. Find it once per parent.
		Ok(*self
			.empty_offsets
			.entry(parent)
			.or_insert_with(|| self.session.document.child_insertion_offset(container).ok()))
	}
}

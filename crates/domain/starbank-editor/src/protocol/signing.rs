//! Explicit manual signing operations never adopt their supplied context.

use starbank_signature::SigningContext;

use super::{
	Engine, ProtocolError, ReplyResult, Scope, WireReply,
	request::{Target, WireContext},
};

pub(super) enum SignatureOperation {
	Check,
	Resign,
}

impl Engine {
	pub(super) fn signing_command(
		&mut self,
		request_id: &str,
		target: Target,
		operation: SignatureOperation,
		context: WireContext,
		bytes: Option<&[u8]>,
	) -> WireReply {
		let Some(active) = self
			.active
			.as_ref()
			.filter(|active| active.id == target.document_id)
		else {
			return WireReply::error(
				Some(request_id),
				Scope::default(),
				ProtocolError::UnknownDocument,
			);
		};
		if active.session.revision() != target.expected {
			return active.error(request_id, ProtocolError::StaleRevision);
		}
		if bytes.is_some() {
			return active.error(request_id, ProtocolError::UnexpectedAttachment);
		}
		let Ok(context) = SigningContext::new(context.author, context.player, context.bank_name)
		else {
			return active.error(request_id, ProtocolError::InvalidContext);
		};
		match operation {
			SignatureOperation::Check => match self.preview_native_active_signature(
				&target.document_id,
				target.expected,
				&context,
			) {
				Ok(status) => WireReply::encode(
					Some(request_id),
					active.scope(),
					ReplyResult::SignatureChecked {
						signature_status: status.into(),
					},
					None,
				),
				Err(error) => active.error(
					request_id,
					ProtocolError::editor(&error, ProtocolError::InvalidEdit),
				),
			},
			SignatureOperation::Resign => {
				let result = self.resign_native_active_for_manual_context(
					&target.document_id,
					target.expected,
					&context,
				);
				let Some(active) = &self.active else {
					return WireReply::error(
						Some(request_id),
						Scope::default(),
						ProtocolError::Internal,
					);
				};
				match result {
					Ok(_) => active.snapshot(request_id),
					Err(error) => active.error(
						request_id,
						ProtocolError::editor(&error, ProtocolError::InvalidEdit),
					),
				}
			}
		}
	}
}

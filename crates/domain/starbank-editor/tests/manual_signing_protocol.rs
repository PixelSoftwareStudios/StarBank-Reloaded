use serde_json::{Value, json};
use starbank_editor::{Engine, PROTOCOL_VERSION};

const EMPTY_SIGNATURE: &str = "0000000000000000000000000000000000000000";
// Independently calculated with Python hashlib.sha1 over these literal ASCII bytes:
// 1-S2-1-1111-S2-1-222StatsScorePointsValueint0042
const EXPECTED_SIGNATURE: &str = "289B6A46503A0BE278636E207F7D375A6BD4A68A";
const BODY: &str = "\r\n<Bank><!--retain--><Section name='Score'><Key name='Points'><Value int='0042'/></Key></Section><Signature value='0000000000000000000000000000000000000000'/></Bank>\r\n";

fn context() -> Value {
	json!({"author":"1-S2-1-111", "player":"1-S2-1-222", "bank_name":"Stats"})
}

struct Session {
	engine: Engine,
	snapshot: Value,
}

impl Session {
	fn open(bytes: &[u8], source_context: Option<Value>) -> Self {
		let mut engine = Engine::default();
		let command = source_context.map_or_else(
			|| json!({"kind":"open"}),
			|context| json!({"kind":"open","payload":{"context":context}}),
		);
		let reply = engine.dispatch(
			&json!({"schema_version": PROTOCOL_VERSION,"request_id":"manual","command":command})
				.to_string(),
			Some(bytes),
		);
		let snapshot: Value = serde_json::from_str(&reply.json).expect("open reply");
		assert_eq!(snapshot["result"]["kind"], "snapshot", "{snapshot}");
		Self { engine, snapshot }
	}

	fn request(&self, command: Value) -> Value {
		json!({"schema_version": PROTOCOL_VERSION,"request_id":"manual","document_id":self.snapshot["document_id"],"expected_revision":self.snapshot["revision"],"command":command})
	}

	fn send(&mut self, request: Value, bytes: Option<&[u8]>) -> (Value, Option<Vec<u8>>) {
		let reply = self.engine.dispatch(&request.to_string(), bytes);
		let control: Value = serde_json::from_str(&reply.json).expect("reply");
		if control["result"]["kind"] == "snapshot" {
			self.snapshot = control.clone();
		}
		(control, reply.bytes)
	}

	fn command(&mut self, command: Value) -> (Value, Option<Vec<u8>>) {
		self.send(self.request(command), None)
	}

	fn signing(&mut self, kind: &str, context: Value) -> Value {
		let (reply, bytes) = self.command(json!({"kind":kind,"payload":{"context":context}}));
		assert!(bytes.is_none(), "manual commands never return attachments");
		reply
	}

	fn raw(&mut self) -> Vec<u8> {
		self.command(json!({"kind":"raw"})).1.expect("raw bytes")
	}
}

fn encoded(text: &str, encoding: &str) -> Vec<u8> {
	match encoding {
		"utf-16le" => std::iter::once(0xfeff)
			.chain(text.encode_utf16())
			.flat_map(u16::to_le_bytes)
			.collect(),
		"utf-16be" => std::iter::once(0xfeff)
			.chain(text.encode_utf16())
			.flat_map(u16::to_be_bytes)
			.collect(),
		_ => [b"\xef\xbb\xbf".as_slice(), text.as_bytes()].concat(),
	}
}

fn assert_error(reply: &Value, code: &str) {
	assert_eq!(reply["result"]["kind"], "error", "{reply}");
	assert_eq!(reply["result"]["payload"]["code"], code, "{reply}");
}

#[test]
fn manual_check_and_resign_preserve_encoding_context_checkpoints_and_one_step_history() {
	for encoding in ["utf-8", "utf-16le", "utf-16be"] {
		let declaration = if encoding == "utf-8" {
			"UTF-8"
		} else {
			"UTF-16"
		};
		let xml = format!("<?xml version='1.0' encoding='{declaration}'?>{BODY}");
		let original = encoded(&xml, encoding);
		let expected = encoded(&xml.replace(EMPTY_SIGNATURE, EXPECTED_SIGNATURE), encoding);
		let mut session = Session::open(&original, None);
		let initial = session.snapshot.clone();
		let checked = session.signing("check_signature", context());
		assert_eq!(checked["result"]["kind"], "signature_checked");
		assert_eq!(checked["result"]["payload"]["signature_status"], "invalid");
		assert_eq!(checked["revision"], initial["revision"]);
		assert_eq!(session.command(json!({"kind":"snapshot"})).0, initial);
		assert_eq!(session.raw(), original);

		let signed = session.signing("resign", context());
		assert_eq!(signed["result"]["kind"], "snapshot");
		assert_ne!(signed["revision"], initial["revision"]);
		assert_eq!(signed["result"]["payload"]["dirty"], true);
		assert_eq!(signed["result"]["payload"]["can_undo"], true);
		assert_eq!(
			signed["result"]["payload"]["signature_status"],
			"missing_context"
		);
		assert_eq!(
			session.raw(),
			expected,
			"only the signature value may change"
		);
		let verified = session.signing("check_signature", context());
		assert_eq!(verified["result"]["payload"]["signature_status"], "valid");
		assert_eq!(verified["revision"], signed["revision"]);
		let mut renamed = context();
		renamed["bank_name"] = json!("Other");
		assert_eq!(
			session.signing("check_signature", renamed)["result"]["payload"]["signature_status"],
			"invalid"
		);
		assert_eq!(
			session.signing("resign", context()),
			signed,
			"identical resign is a no-op"
		);
		assert_eq!(
			session
				.command(json!({"kind":"opening_raw"}))
				.1
				.expect("opening"),
			original
		);
		assert_eq!(
			session
				.command(json!({"kind":"prepare"}))
				.1
				.expect("opt-out preserve export"),
			expected
		);
		assert_eq!(
			session.snapshot["result"]["payload"]["signature_status"],
			"missing_context"
		);
		let undone = session.command(json!({"kind":"undo"})).0;
		assert_eq!(undone["result"]["payload"]["dirty"], false);
		assert_eq!(undone["result"]["payload"]["can_undo"], false);
		assert_eq!(session.raw(), original);
		assert_eq!(
			session.command(json!({"kind":"redo"})).0["result"]["payload"]["dirty"],
			true
		);
		assert_eq!(session.raw(), expected);
		session.command(json!({"kind":"revert_to_saved"}));
		assert_eq!(session.raw(), original);
	}
}

#[test]
fn manual_operations_never_replace_existing_source_context() {
	let signed = BODY.replace(EMPTY_SIGNATURE, EXPECTED_SIGNATURE);
	let mut source = context();
	source["bank_name"] = json!("DifferentSource");
	let mut session = Session::open(signed.as_bytes(), Some(source));
	assert_eq!(
		session.snapshot["result"]["payload"]["signature_status"],
		"invalid"
	);
	assert_eq!(
		session.signing("check_signature", context())["result"]["payload"]["signature_status"],
		"valid"
	);
	let snapshot = session.signing("resign", context());
	assert_eq!(snapshot["result"]["payload"]["signature_status"], "invalid");
	assert_eq!(snapshot["result"]["payload"]["dirty"], false);
	assert_eq!(snapshot["result"]["payload"]["can_undo"], false);
	assert_eq!(session.raw(), signed.as_bytes());
}

#[test]
fn malformed_or_invalid_context_payloads_and_attachments_have_no_effect() {
	for kind in ["check_signature", "resign"] {
		let mut session = Session::open(BODY.as_bytes(), None);
		let before = session.snapshot.clone();
		for command in [
			json!({"kind":kind}),
			json!({"kind":kind,"payload":null}),
			json!({"kind":kind,"payload":{}}),
			json!({"kind":kind,"payload":{"context":null}}),
			json!({"kind":kind,"payload":{"context":[]}}),
			json!({"kind":kind,"payload":{"context":context(),"extra":true}}),
			json!({"kind":kind,"payload":{"context":{"author":1,"player":"1-S2-1-222","bank_name":"Stats"}}}),
			json!({"kind":kind,"payload":{"context":{"author":"1-S2-1-111","player":"1-S2-1-222","bank_name":"Stats","extra":true}}}),
		] {
			let (reply, bytes) = session.command(command);
			assert_error(&reply, "invalid_request");
			assert!(bytes.is_none());
		}
		for (field, value) in [
			("author", "bad"),
			("player", ""),
			("bank_name", "../Stats"),
			("bank_name", "bad\0name"),
		] {
			let mut invalid = context();
			invalid[field] = json!(value);
			assert_error(&session.signing(kind, invalid), "invalid_context");
		}
		let request = session.request(json!({"kind":kind,"payload":{"context":context()}}));
		for bytes in [b"".as_slice(), b"not accepted"] {
			let (reply, attachment) = session.send(request.clone(), Some(bytes));
			assert_error(&reply, "unexpected_attachment");
			assert!(attachment.is_none());
		}
		assert_eq!(session.command(json!({"kind":"snapshot"})).0, before);
		assert_eq!(session.raw(), BODY.as_bytes());
	}
}

#[test]
fn exact_document_and_revision_are_required_before_manual_operations() {
	let mut session = Session::open(BODY.as_bytes(), None);
	let initial = session.snapshot.clone();
	let stale = session.request(json!({"kind":"resign","payload":{"context":context()}}));
	session.signing("resign", context());
	let before = session.snapshot.clone();
	let signed = session.raw();
	for kind in ["check_signature", "resign"] {
		let mut request = stale.clone();
		request["command"]["kind"] = json!(kind);
		assert_error(&session.send(request, None).0, "stale_revision");
		let mut request = session.request(json!({"kind":kind,"payload":{"context":context()}}));
		request["document_id"] = json!("document-unrelated");
		let reply = session.send(request, None).0;
		assert_error(&reply, "unknown_document");
		assert!(reply["document_id"].is_null());
		for field in ["document_id", "expected_revision"] {
			let mut request = session.request(json!({"kind":kind,"payload":{"context":context()}}));
			request.as_object_mut().expect("object").remove(field);
			assert_error(&session.send(request, None).0, "invalid_request");
		}
	}
	assert_ne!(before["revision"], initial["revision"]);
	assert_eq!(session.command(json!({"kind":"snapshot"})).0, before);
	assert_eq!(session.raw(), signed);
}

#[test]
fn unsupported_signing_is_diagnosed_without_mutation() {
	let xml = BODY.replace("<!--retain-->", "<!--retain--><Future/>");
	let mut session = Session::open(xml.as_bytes(), None);
	let before = session.snapshot.clone();
	assert_eq!(
		session.signing("check_signature", context())["result"]["payload"]["signature_status"],
		"unsupported"
	);
	assert_error(&session.signing("resign", context()), "invalid_edit");
	assert_eq!(session.command(json!({"kind":"snapshot"})).0, before);
	assert_eq!(session.raw(), xml.as_bytes());
}

#[test]
fn signature_only_patch_keeps_native_encoding_bom_crlf_and_lexemes() {
	for encoding in ["utf-8-bom", "utf-16le", "utf-16be"] {
		let encode = |text: &str| -> Vec<u8> {
			match encoding {
				"utf-8-bom" => [b"\xef\xbb\xbf".as_slice(), text.as_bytes()].concat(),
				"utf-16le" => std::iter::once(0xfeff)
					.chain(text.encode_utf16())
					.flat_map(u16::to_le_bytes)
					.collect(),
				_ => std::iter::once(0xfeff)
					.chain(text.encode_utf16())
					.flat_map(u16::to_be_bytes)
					.collect(),
			}
		};
		let original = encode(BODY);
		let mut session = Session::open(&original, None);
		session.signing("resign", context());
		assert_eq!(
			session.raw(),
			encode(&BODY.replace(EMPTY_SIGNATURE, EXPECTED_SIGNATURE)),
			"{encoding}"
		);
		assert_eq!(
			session.signing("check_signature", context())["result"]["payload"]["signature_status"],
			"valid"
		);
		session.command(json!({"kind":"revert_to_saved"}));
		assert_eq!(session.raw(), original);
		assert_eq!(session.snapshot["result"]["payload"]["dirty"], false);
	}
}

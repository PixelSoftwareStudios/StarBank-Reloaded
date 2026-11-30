use serde_json::{Value, json};
use starbank_editor::{Engine, WireReply};

const LEGACY: &[u8] = include_bytes!("../../starbank-profiles/tests/fixtures/legacy.yaml");
const BANK: &[u8] = br#"<Bank><Section name="Counts"><Key name="coins"><Value int="0001"/></Key><Key name="hints"><Value int="0"/></Key><Key name="display"><Value string="Synthetic"/></Key></Section></Bank>"#;
// Independently calculated from the exact LEGACY fixture with Python hashlib.
const GENERATED_ID: &str =
	"legacy-ec51724ec3b0dfa41453b72c9806658ef1fe1158ffb3be6de6ff8978e8518b5c";
const PROFILE_BYTE_LIMIT: usize = 64 * 1024;
const PROFILE_ID_BYTE_LIMIT: usize = 128;

fn exchange(
	engine: &mut Engine,
	target: Option<(&str, &str)>,
	command: Value,
	bytes: Option<&[u8]>,
) -> WireReply {
	let mut request = json!({"schema_version":1,"request_id":"legacy-id-test","command":command});
	if let Some((id, revision)) = target {
		request["document_id"] = json!(id);
		request["expected_revision"] = json!(revision);
	}
	engine.dispatch(&request.to_string(), bytes)
}

fn dispatch(
	engine: &mut Engine,
	target: Option<(&str, &str)>,
	command: Value,
	bytes: Option<&[u8]>,
) -> Value {
	let reply = exchange(engine, target, command, bytes);
	assert!(reply.bytes.is_none());
	serde_json::from_str(&reply.json).unwrap()
}

fn open(engine: &mut Engine, context: bool) -> String {
	let mut command = json!({"kind":"open"});
	if context {
		command["payload"] = json!({"context":{
			"author":"9-S2-1-123","player":"9-S2-1-456","bank_name":"legacy-fixture"
		}});
	}
	dispatch(engine, None, command, Some(BANK))["document_id"]
		.as_str()
		.unwrap()
		.to_owned()
}

fn load(id: Option<Value>, manual: bool) -> Value {
	let mut payload = json!({"format":"legacy_yaml"});
	if let Some(id) = id {
		payload["profile_id"] = id;
	}
	if manual {
		payload["identity"] = json!({"author":"9-S2-1-123","bank_name":"legacy-fixture"});
	}
	json!({"kind":"profile_load","payload":payload})
}

fn profile(engine: &mut Engine, id: &str) -> Value {
	dispatch(
		engine,
		Some((id, "0")),
		json!({"kind":"profile_snapshot"}),
		None,
	)
}

fn unchanged(engine: &mut Engine, id: &str) {
	let target = Some((id, "0"));
	let snapshot = dispatch(engine, target, json!({"kind":"snapshot"}), None);
	assert_eq!(snapshot["revision"], "0");
	assert_eq!(snapshot["result"]["payload"]["dirty"], false);
	assert_eq!(snapshot["result"]["payload"]["can_undo"], false);
	let raw = exchange(engine, target, json!({"kind":"raw"}), None);
	assert_eq!(raw.bytes.as_deref(), Some(BANK));
}

#[test]
fn omitted_id_uses_exact_profile_bytes_without_mutating_the_bank() {
	let mut engine = Engine::default();
	let id = open(&mut engine, true);
	let target = Some((id.as_str(), "0"));
	for _ in 0..2 {
		let reply = dispatch(&mut engine, target, load(None, false), Some(LEGACY));
		assert_eq!(reply["result"]["payload"]["status"], "matched");
		assert_eq!(reply["result"]["payload"]["profile_id"], GENERATED_ID);
		assert_eq!(reply["revision"], "0");
		unchanged(&mut engine, &id);
	}
	let different = core::str::from_utf8(LEGACY)
		.unwrap()
		.replace("Coins", "Other coins");
	let reply = dispatch(
		&mut engine,
		target,
		load(None, false),
		Some(different.as_bytes()),
	);
	let generated = reply["result"]["payload"]["profile_id"].as_str().unwrap();
	assert_ne!(generated, GENERATED_ID);
	assert!(generated.starts_with("legacy-"));
	assert_eq!(generated.len(), GENERATED_ID.len());
	assert!(
		generated["legacy-".len()..]
			.bytes()
			.all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
	);
	unchanged(&mut engine, &id);
}

#[test]
fn supplied_ids_remain_strict_and_existing_valid_ids_are_preserved() {
	let mut engine = Engine::default();
	let id = open(&mut engine, true);
	let target = Some((id.as_str(), "0"));
	let valid = dispatch(
		&mut engine,
		target,
		load(Some(json!("legacy")), false),
		Some(LEGACY),
	);
	assert_eq!(valid["result"]["payload"]["profile_id"], "legacy");
	for invalid in [
		"".to_owned(),
		"My profile".into(),
		"銀行".into(),
		"trailing\n".into(),
		"x".repeat(PROFILE_ID_BYTE_LIMIT + 1),
	] {
		let reply = dispatch(
			&mut engine,
			target,
			load(Some(json!(invalid)), false),
			Some(LEGACY),
		);
		assert_eq!(reply["result"]["payload"]["code"], "invalid_profile");
		assert_eq!(
			profile(&mut engine, &id)["result"]["payload"]["profile_id"],
			"legacy"
		);
		unchanged(&mut engine, &id);
	}
	for invalid in [Value::Null, json!(false), json!(7)] {
		let reply = dispatch(
			&mut engine,
			target,
			load(Some(invalid), false),
			Some(LEGACY),
		);
		assert_eq!(reply["result"]["payload"]["code"], "invalid_request");
		assert_eq!(
			profile(&mut engine, &id)["result"]["payload"]["profile_id"],
			"legacy"
		);
		unchanged(&mut engine, &id);
	}
}

#[test]
fn generated_ids_keep_context_size_and_json_format_guards() {
	let mut engine = Engine::default();
	let id = open(&mut engine, false);
	let target = Some((id.as_str(), "0"));
	let no_context = dispatch(&mut engine, target, load(None, false), Some(LEGACY));
	assert_eq!(
		no_context["result"]["payload"]["code"],
		"profile_context_required"
	);
	unchanged(&mut engine, &id);
	let oversize = vec![b' '; PROFILE_BYTE_LIMIT + 1];
	let rejected = dispatch(&mut engine, target, load(None, false), Some(&oversize));
	assert_eq!(
		rejected["result"]["payload"]["code"],
		"attachment_too_large"
	);
	unchanged(&mut engine, &id);
	let loaded = dispatch(&mut engine, target, load(None, true), Some(LEGACY));
	assert_eq!(loaded["result"]["payload"]["profile_id"], GENERATED_ID);
	let mut boundary = LEGACY.to_vec();
	boundary.resize(PROFILE_BYTE_LIMIT, b' ');
	let loaded = dispatch(&mut engine, target, load(None, true), Some(&boundary));
	assert_eq!(loaded["result"]["payload"]["status"], "matched");
	assert_ne!(loaded["result"]["payload"]["profile_id"], GENERATED_ID);
	let rejected = dispatch(
		&mut engine,
		target,
		json!({"kind":"profile_load","payload":{
			"format":"json","identity":{"author":"9-S2-1-123","bank_name":"legacy-fixture"}
		}}),
		Some(LEGACY),
	);
	assert_eq!(rejected["result"]["payload"]["code"], "invalid_profile");
	unchanged(&mut engine, &id);
}

#[test]
fn generated_ids_do_not_reuse_previews_or_bypass_revision_checks() {
	let mut engine = Engine::default();
	let id = open(&mut engine, true);
	let target = Some((id.as_str(), "0"));
	dispatch(&mut engine, target, load(None, false), Some(LEGACY));
	let preview = dispatch(
		&mut engine,
		target,
		json!({"kind":"profile_preview","payload":{
			"profile_id":GENERATED_ID,"field_id":"legacy-0-0","input":{"kind":"text","value":"2"}
		}}),
		None,
	);
	assert_eq!(preview["result"]["kind"], "profile_preview");
	dispatch(&mut engine, target, load(None, false), Some(LEGACY));
	let rejected = dispatch(
		&mut engine,
		target,
		json!({"kind":"profile_apply","payload":{
			"preview_id":preview["result"]["payload"]["preview_id"]
		}}),
		None,
	);
	assert_eq!(
		rejected["result"]["payload"]["code"],
		"stale_profile_preview"
	);
	let stale = dispatch(
		&mut engine,
		Some((&id, "1")),
		load(None, false),
		Some(LEGACY),
	);
	assert_eq!(stale["result"]["payload"]["code"], "stale_revision");
	assert_eq!(
		profile(&mut engine, &id)["result"]["payload"]["profile_id"],
		GENERATED_ID
	);
	unchanged(&mut engine, &id);
}

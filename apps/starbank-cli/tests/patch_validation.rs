#![cfg(any(target_os = "macos", target_os = "linux", windows))]

use std::{collections::BTreeSet, ffi::OsStr, fs};

use serde_json::json as object;

#[path = "support/cli.rs"]
mod cli;
#[path = "support/patch.rs"]
mod patch;

use cli::{Fixture, SOURCE, bank_command, json};
use patch::{digest, edit_patch};

#[test]
fn dry_run_reports_the_planned_effect_without_touching_files() {
	let fixture = Fixture::new();
	let source = fixture.write("Source.sc2bank", SOURCE);
	let current_digest = digest(&source);
	let patch = edit_patch(
		object!({"op": "set_value", "section": 0, "key": 1, "value": 0, "lexeme": "7"}),
		&current_digest,
		&fixture,
	);
	let unchanged_patch = fixture.write(
		"unchanged.json",
		object!({
			"schema_version": 1,
			"expected_sha256": current_digest,
			"operations": [
				{"op": "set_value", "section": 0, "key": 1, "value": 0, "lexeme": "00065"}
			]
		})
		.to_string(),
	);
	let original_files = [&source, &patch, &unchanged_patch]
		.map(|path| (path, fs::read(path).expect("read fixture bytes")));
	let names = original_files
		.iter()
		.map(|(path, _)| path.file_name().expect("fixture filename").to_owned())
		.collect::<BTreeSet<_>>();
	let in_place = OsStr::new("--in-place");
	let cases = [
		(&patch, &[][..], object!({"kind": "preview_only"}), true),
		(
			&patch,
			&[OsStr::new("--output"), source.as_os_str()][..],
			object!({"kind": "create_new"}),
			true,
		),
		(
			&patch,
			&[in_place][..],
			object!({"kind": "replace_with_adjacent_backup", "backup_policy": "automatic"}),
			true,
		),
		(
			&patch,
			&[in_place, OsStr::new("--backup")][..],
			object!({"kind": "replace_with_adjacent_backup", "backup_policy": "requested"}),
			true,
		),
		(
			&unchanged_patch,
			&[in_place][..],
			object!({"kind": "unchanged"}),
			false,
		),
	];
	for (patch, target_args, effect, source_changed) in cases {
		let preview = bank_command("edit", &source)
			.args(["--dry-run", "--patch"])
			.arg(patch)
			.args(target_args)
			.output()
			.expect("preview edit");
		let body = json(&preview, 0);
		let result = &body["result"];
		assert_eq!(result["effect"], effect);
		assert_eq!(result["outcome"], "prepared");
		assert_eq!(result["signature"], "unsigned");
		assert_eq!(result["diff"]["source_changed"], source_changed);
		assert_eq!(result["diff"]["before_sha256"], current_digest);
		assert!(result["backup"].is_null());
		assert!(result["recovery"].is_null());
		for (path, bytes) in &original_files {
			assert_eq!(
				&fs::read(path).expect("read unchanged fixture bytes"),
				bytes
			);
		}
		assert_eq!(
			fs::read_dir(&fixture.path)
				.expect("read fixture directory")
				.map(|entry| entry.expect("read fixture entry").file_name())
				.collect::<BTreeSet<_>>(),
			names
		);
	}
}

#[test]
fn numeric_patch_errors_report_the_original_operation_without_effects() {
	let fixture = Fixture::new();
	let source = fixture.write("PrivateSource.sc2bank", SOURCE);
	let destination = fixture.path.join("PrivateDestination.sc2bank");
	let current_digest = digest(&source);
	let rejected = "Private numeric input";
	let rename_section = object!({"op":"rename_section","section":0,"name":"Private section"});
	let remove_key = object!({"op":"remove_key","section":0,"key":0});
	for (valid_key, prior_structure, invalid_operation, code) in [
		(
			1,
			rename_section.clone(),
			object!({"op":"set_value","section":0,"key":0,"value":0,"lexeme":rejected}),
			"invalid_fixed",
		),
		(
			0,
			rename_section,
			object!({"op":"set_value","section":0,"key":1,"value":0,"lexeme":rejected}),
			"invalid_integer",
		),
		(
			1,
			remove_key.clone(),
			object!({"op":"add_value","section":0,"key":1,"name":"Private value","kind":"int","lexeme":rejected}),
			"invalid_integer",
		),
		(
			1,
			remove_key,
			object!({"op":"set_value_type","section":0,"key":1,"value":0,"kind":"fixed","lexeme":rejected}),
			"invalid_fixed",
		),
	] {
		let patch = object!({
			"schema_version": 1,
			"expected_sha256": current_digest,
			"operations": [
				{"op":"set_value","section":0,"key":valid_key,"value":0,"lexeme":"7"},
				prior_structure,
				invalid_operation
			]
		});
		let patch_bytes = serde_json::to_vec(&patch).expect("serialize numeric patch");
		let patch = fixture.write("PrivatePatch.json", &patch_bytes);
		for flags in [&[][..], &["--dry-run"][..]] {
			let output = bank_command("edit", &source)
				.arg("--patch")
				.arg(&patch)
				.arg("--output")
				.arg(&destination)
				.args(flags)
				.output()
				.expect("run numeric patch");
			let body = json(&output, 3);
			assert_eq!(body["error"]["code"], "invalid_edit");
			assert_eq!(
				body["error"]["edit_issue"],
				object!({"operation_index":2,"code":code})
			);
			assert!(!String::from_utf8_lossy(&output.stdout).contains("Private"));
			assert_eq!(fs::read(&source).expect("read source"), SOURCE.as_bytes());
			assert_eq!(fs::read(&patch).expect("read patch"), patch_bytes);
			assert!(!destination.exists());
			assert_eq!(
				fs::read_dir(&fixture.path)
					.expect("read fixture directory")
					.count(),
				2
			);
		}
	}
}

#[test]
fn patches_require_the_current_digest_and_known_fields_and_fail_atomically() {
	let fixture = Fixture::new();
	let source = fixture.write("Source.sc2bank", SOURCE);
	let destination = fixture.path.join("Destination.sc2bank");
	let bad_operation = object!({
		"op":"set_value","section":0,"key":1,"value":0,"lexeme":"7",
	});
	let patch = edit_patch(bad_operation.clone(), &"0".repeat(64), &fixture);
	let args = || {
		let mut command = bank_command("edit", &source);
		command
			.arg("--patch")
			.arg(&patch)
			.arg("--output")
			.arg(&destination);
		command
	};
	let stale = args().output().expect("run stale patch");
	assert_eq!(json(&stale, 5)["error"]["code"], "input_changed");

	let current_digest = digest(&source);
	let unsupported = r#"{"schema_version":2,"expected_sha256":"CURRENT_DIGEST","operations":[{"op":"future_operation"}],"future_field":true}"#;
	let malformed = [
		r#"{"schema_version":1,"expected_sha256":"CURRENT_DIGEST","operations":[{"op":"future_operation"}]}"#,
		r#"{"schema_version":2,"operations":[}"#,
		r#"{"operations":[]}"#,
		r#"{"schema_version":2.5}"#,
		r#"{"schema_version":2,"schema_version":1}"#,
		"[2]",
	]
	.map(|body| (body, 3, "invalid_patch"));
	for (body, status, code) in [(unsupported, 7, "unsupported_patch_version")]
		.into_iter()
		.chain(malformed)
	{
		fixture.write(
			"patch.json",
			body.replace("CURRENT_DIGEST", &current_digest),
		);
		for flags in [&[][..], &["--dry-run"][..]] {
			let output = args().args(flags).output().expect("run versioned patch");
			assert_eq!(json(&output, status)["error"]["code"], code);
		}
	}

	let mut unknown_field = bad_operation.clone();
	unknown_field["section_name"] = object!("must be rejected");
	edit_patch(unknown_field, &current_digest, &fixture);
	let unknown_field = args().output().expect("run patch with unknown field");
	assert_eq!(json(&unknown_field, 3)["error"]["code"], "invalid_patch");

	let invalid_batch = object!({
		"schema_version": 1,
		"expected_sha256": current_digest,
		"operations": [
			bad_operation,
			{"op":"set_value","section":0,"key":0,"value":0,"lexeme":"12,34"}
		]
	});
	fixture.write("patch.json", invalid_batch.to_string());
	let invalid_batch = args().output().expect("run invalid batch");
	assert_eq!(json(&invalid_batch, 3)["error"]["code"], "invalid_edit");
	let positional = object!([1, current_digest, [bad_operation]]);
	fixture.write("patch.json", positional.to_string());
	let preview = args()
		.arg("--dry-run")
		.output()
		.expect("preview positional patch");
	assert_eq!(json(&preview, 0)["result"]["outcome"], "prepared");
	assert!(!destination.exists());
	let entries = fs::read_dir(&fixture.path).expect("read fixture directory");
	assert_eq!(entries.count(), 2);
	assert_eq!(fs::read_to_string(&source).expect("read source"), SOURCE);
}

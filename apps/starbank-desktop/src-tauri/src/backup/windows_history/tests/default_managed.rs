use super::*;

#[test]
#[ignore = "requires a native Windows host with an ordinary local NTFS temporary directory"]
fn local_ntfs_default_managed_history_preserves_adjacent_history_and_source() -> io::Result<()> {
	let mut fixture = Fixture::new()?;
	let editor_bytes = fixture.raw();
	let source_before = read_snapshot(&fixture.source, MAX_BYTES).map_err(io::Error::other)?;
	let host_base = fixture.root.join("HostData");
	fs::create_dir(&host_base)?;
	let host_app_data = host_base.join("org.starbank.history-fixture");
	let target = fixture.target();

	let missing = app_result(list(
		&mut fixture.session,
		&target,
		&fixture.inventory,
		DefaultHistory::AppData(&host_app_data),
	))?;
	assert_only_adjacent(missing, 0)?;
	assert!(fs::read_dir(&host_base)?.next().is_none());

	const OCCUPANT: &[u8] = b"synthetic host-data collision";
	fs::write(&host_app_data, OCCUPANT)?;
	let refused = app_result(list(
		&mut fixture.session,
		&target,
		&fixture.inventory,
		DefaultHistory::AppData(&host_app_data),
	))?;
	assert_only_adjacent(refused, 1)?;
	assert_eq!(fs::read(&host_app_data)?, OCCUPANT);
	fs::remove_file(&host_app_data)?;

	let unavailable = app_result(list(
		&mut fixture.session,
		&target,
		&fixture.inventory,
		DefaultHistory::Unavailable,
	))?;
	assert_only_adjacent(unavailable, 1)?;

	let directory =
		WindowsDefaultBackupDirectory::prepare(&host_app_data).map_err(io::Error::other)?;
	let directory_id = directory.identity();
	let guard = app_result(hold_source(&fixture.session, &target, &fixture.inventory))?;
	let source = backup_source(&fixture.source).map_err(io::Error::other)?;
	let id = app_result(fresh_catalog())?
		.create_guarded_default(&source, &guard, &directory)
		.map_err(io::Error::other)?;
	let managed_before = read_snapshot(id.path(), MAX_BYTES).map_err(io::Error::other)?;
	let managed_sidecar = id.path().with_extension("bak.json");
	let sidecar_before = fs::read(&managed_sidecar)?;
	drop((guard, directory));

	let listed = app_result(list(
		&mut fixture.session,
		&target,
		&fixture.inventory,
		DefaultHistory::AppData(&host_app_data),
	))?;
	assert_eq!(listed.records.len(), 2);
	assert_eq!(listed.rejected_metadata, 0);
	assert_eq!(listed.unavailable_locations, 0);
	let view = serde_json::to_value(listed)?;
	assert_eq!(view["scope"], "adjacent_and_default_managed");
	let records = view["records"].as_array().expect("history records");
	assert!(records.iter().all(|record| record["health"] == "verified"));
	let managed_index = records
		.iter()
		.position(|record| record["placement"] == "managed")
		.expect("managed history row");
	assert_eq!(records[1 - managed_index]["placement"], "adjacent");
	let revision = app_result(target.expected())?;
	let selected = app_result(take_backup(
		&mut fixture.session,
		&target,
		revision,
		managed_index,
	))?;
	assert_eq!(selected.record.id(), &id);
	assert!(matches!(
		selected.location,
		Location::WindowsDefaultManaged { directory_id: selected_id } if selected_id == directory_id
	));
	assert!(take_backup(&mut fixture.session, &target, revision, managed_index).is_err());

	assert_eq!(fixture.raw(), editor_bytes);
	assert_eq!(
		read_snapshot(&fixture.source, MAX_BYTES)
			.map_err(io::Error::other)?
			.fingerprint(),
		source_before.fingerprint()
	);
	assert_eq!(fs::read(&fixture.stream)?, STREAM_BYTES);
	assert_eq!(fs::read(&fixture.backup)?, utf16(ORIGINAL_XML));
	assert_eq!(fs::read(&fixture.sidecar)?, fixture.sidecar_bytes);
	assert_eq!(
		read_snapshot(id.path(), MAX_BYTES)
			.map_err(io::Error::other)?
			.fingerprint(),
		managed_before.fingerprint()
	);
	assert_eq!(fs::read(managed_sidecar)?, sidecar_before);
	Ok(())
}

fn assert_only_adjacent(listed: BackupChoices, unavailable_locations: usize) -> io::Result<()> {
	assert_eq!(listed.records.len(), 1);
	assert_eq!(listed.rejected_metadata, 0);
	assert_eq!(listed.unavailable_locations, unavailable_locations);
	let view = serde_json::to_value(listed)?;
	assert_eq!(view["scope"], "adjacent_and_default_managed");
	assert_eq!(view["records"][0]["placement"], "adjacent");
	assert_eq!(view["records"][0]["health"], "verified");
	Ok(())
}

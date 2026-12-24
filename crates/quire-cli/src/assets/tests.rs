use super::system_fonts::BUNDLED_LIBERATION_SERIF;
use super::*;
use quire_core::archive::export_project_archive;
use quire_core::library_rules::{extract_font_upload_zip, font_upload_name};
use quire_core::model::{AssetId, AssetStore, LiteraryNode, NodeId, NodeKind, Project, Work};

pub(super) fn session_with_project() -> QuireSession {
    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: Vec::new(),
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let mut s = QuireSession::new();
    let bytes = export_project_archive(&Project::from_work(work)).unwrap();
    s.load_project_archive(&bytes).unwrap();
    s
}

#[test]
fn craft_assets_keyed_by_asset_id_reusable_across_sessions_and_removable() {
    let tmp = std::env::temp_dir().join(format!("quire-assets-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(FontRegistry::new()));

    let mut s1 = session_with_project();
    let mut s1_ids = HashSet::new();
    let svg_a =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>A</text></svg>"#;
    let svg_b =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>B</text></svg>"#;

    // Corrupt non-image bytes must be rejected cleanly before touching session or disk.
    let bad_err = lib
        .install_craft_asset_bytes(
            &mut s1,
            &mut s1_ids,
            "initials",
            "bad-img",
            "broken.png",
            b"NOT_A_VALID_PNG".to_vec(),
            false,
            None,
        )
        .expect_err("corrupt image bytes must be rejected");
    assert!(bad_err.contains("invalid image asset"));
    assert!(
        s1.project()
            .unwrap()
            .custom_assets
            .get(&AssetId("bad-img".into()))
            .is_none()
    );

    // Two distinct asset_ids uploaded with the SAME raw filename must NOT collide!
    lib.install_craft_asset_bytes(
        &mut s1,
        &mut s1_ids,
        "initials",
        "init-a",
        "same.svg",
        svg_a.to_vec(),
        false,
        None,
    )
    .unwrap();
    lib.install_craft_asset_bytes(
        &mut s1,
        &mut s1_ids,
        "initials",
        "init-b",
        "same.svg",
        svg_b.to_vec(),
        false,
        None,
    )
    .unwrap();

    // Cross-category ID collision must be rejected cleanly so sessions never diverge.
    let cross_err = lib
        .install_craft_asset_bytes(
            &mut s1,
            &mut s1_ids,
            "ornaments",
            "init-a",
            "other.svg",
            svg_b.to_vec(),
            true,
            None,
        )
        .expect_err("cross-category asset_id collision must be rejected");
    assert!(cross_err.contains("already exists in initials"));

    // Orphan temp dot-files must never show up in `list()` or load into sessions.
    fs::write(tmp.join("initials/.orphan.svg.tmp-1-1"), svg_a).unwrap();
    assert_eq!(lib.list().initials, vec!["init-a", "init-b"]);

    // Extension in craft asset_id must be rejected cleanly so double extensions never occur.
    let dot_err = lib
        .install_craft_asset_bytes(
            &mut s1,
            &mut s1_ids,
            "ornaments",
            "fleuron.svg",
            "fleuron.svg",
            svg_a.to_vec(),
            false,
            None,
        )
        .expect_err("dotted craft asset_id must be rejected");
    assert!(dot_err.contains("without a file extension"));

    // Duplicate asset_id without overwrite=true is rejected cleanly.
    assert!(
        lib.install_craft_asset_bytes(
            &mut s1,
            &mut s1_ids,
            "initials",
            "init-a",
            "same.svg",
            svg_b.to_vec(),
            false,
            None,
        )
        .is_err()
    );

    // Fresh session loads both saved initials automatically by asset_id!
    let mut s2 = session_with_project();
    let mut s2_ids = HashSet::new();
    let (loaded, rev_s2) = lib.load_craft_assets_into(&mut s2, &mut s2_ids);
    assert_eq!(loaded, 2);
    assert_eq!(rev_s2, lib.craft_revision());
    let p2 = s2.project().unwrap();
    assert_eq!(
        p2.custom_assets
            .get(&AssetId("init-a".into()))
            .unwrap()
            .bytes,
        svg_a
    );
    assert_eq!(
        p2.custom_assets
            .get(&AssetId("init-b".into()))
            .unwrap()
            .bytes,
        svg_b
    );

    // Overwrite + removal in s1 propagate cleanly into s2 via sync_craft_assets_into.
    lib.install_craft_asset_bytes(
        &mut s1,
        &mut s1_ids,
        "initials",
        "init-b",
        "same.svg",
        svg_a.to_vec(),
        true,
        None,
    )
    .unwrap();
    assert!(
        lib.remove_asset(&mut s1, &mut s1_ids, "initials", "init-a", None)
            .unwrap()
            .0
    );
    assert!(
        !lib.remove_asset(&mut s1, &mut s1_ids, "initials", "init-a", None)
            .unwrap()
            .0
    );

    let (synced_rev, changed) = lib.sync_craft_assets_into(&mut s2, &mut s2_ids, rev_s2);
    assert!(!changed);
    assert_eq!(synced_rev, lib.craft_revision());
    let p2 = s2.project().unwrap();
    assert!(p2.custom_assets.get(&AssetId("init-a".into())).is_none());
    assert_eq!(
        p2.custom_assets
            .get(&AssetId("init-b".into()))
            .unwrap()
            .bytes,
        svg_a
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn craft_history_floor_rescan_applies_removals_and_preserves_archive_assets() {
    let tmp = std::env::temp_dir().join(format!("quire-assets-floor-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    // Tiny history cap of 2 forces `craft_history_floor` to advance quickly.
    let lib = AssetLibrary::with_config(
        tmp.clone(),
        Arc::new(FontRegistry::new()),
        default_quarantine_path(&tmp),
        2,
    );

    let svg_archive =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>E</text></svg>"#;
    let svg_lib =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>L</text></svg>"#;

    let mut s1 = session_with_project();
    let mut s1_ids = HashSet::new();
    lib.install_craft_asset_bytes(
        &mut s1,
        &mut s1_ids,
        "ornaments",
        "to-delete",
        "a.svg",
        svg_lib.to_vec(),
        false,
        None,
    )
    .unwrap();

    // Session B opens a book containing an archive-embedded `shared-id` plus loads `to-delete`.
    let mut s2 = session_with_project();
    s2.add_custom_asset("shared-id", "image/svg+xml", svg_archive.to_vec())
        .unwrap();
    let mut s2_ids = HashSet::new();
    let (loaded, rev_s2) = lib.load_craft_assets_into(&mut s2, &mut s2_ids);
    assert_eq!(loaded, 1);
    assert!(s2_ids.contains("to-delete"));
    assert!(!s2_ids.contains("shared-id"));

    // Mutate >2 distinct IDs (including removing `to-delete` and installing `shared-id`) so
    // `craft_history_floor` exceeds `rev_s2` and forces the rescan path.
    lib.remove_asset(&mut s1, &mut s1_ids, "ornaments", "to-delete", None)
        .unwrap();
    lib.install_craft_asset_bytes(
        &mut s1,
        &mut s1_ids,
        "ornaments",
        "shared-id",
        "s.svg",
        svg_lib.to_vec(),
        false,
        None,
    )
    .unwrap();
    lib.install_craft_asset_bytes(
        &mut s1,
        &mut s1_ids,
        "ornaments",
        "extra-1",
        "e1.svg",
        svg_lib.to_vec(),
        false,
        None,
    )
    .unwrap();
    lib.install_craft_asset_bytes(
        &mut s1,
        &mut s1_ids,
        "ornaments",
        "extra-2",
        "e2.svg",
        svg_lib.to_vec(),
        false,
        None,
    )
    .unwrap();

    let (synced, changed) = lib.sync_craft_assets_into(&mut s2, &mut s2_ids, rev_s2);
    assert!(!changed);
    assert_eq!(synced, lib.craft_revision());
    // Removed library asset is gone, new library assets appeared, archive asset survived!
    assert!(s2.get_asset(&AssetId("to-delete".into())).is_none());
    assert!(s2.get_asset(&AssetId("extra-2".into())).is_some());
    assert_eq!(
        s2.get_asset(&AssetId("shared-id".into())).map(|(_, b)| b),
        Some(svg_archive.as_slice()),
        "floor rescan must never overwrite archive-embedded same-ID asset"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn font_registration_normalizes_extensions_caps_80_chars_dedups_and_reloads_on_remove() {
    let font_bytes = [
        "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ]
    .iter()
    .find_map(|p| fs::read(p).ok())
    .unwrap_or_else(|| BUNDLED_LIBERATION_SERIF[0].to_vec());

    let tmp = std::env::temp_dir().join(format!("quire-font-assets-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(FontRegistry::new()));

    let mut session = QuireSession::new();
    let mut dummy_ids = HashSet::new();
    let initial_rev = lib.load_fonts_into(&mut session).unwrap();
    assert_eq!(initial_rev, 1);

    // A name with no stem left after sanitizing is rejected cleanly.
    assert!(
        lib.install_font_bytes(&mut session, "-.ttf", font_bytes.clone(), false)
            .is_err()
    );

    // 200-char upload with bogus `.woff2` extension normalizes to <= 80 chars + `.ttf` and is removable!
    let long_name = format!("{}.woff2", "a".repeat(200));
    let (saved_path, faces, rev1) = lib
        .install_font_bytes(&mut session, &long_name, font_bytes.clone(), false)
        .expect("install normalized font");
    assert!(faces >= 1);
    assert_eq!(rev1, 2);
    let stored_fname = Path::new(&saved_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap()
        .to_string();
    assert!(stored_fname.len() <= 80);
    assert!(stored_fname.ends_with(".ttf"));

    // Identical font bytes under a second filename do not grow FontRegistry face count.
    let before_fams = session.font_families();
    let (_, faces2, _) = lib
        .install_font_bytes(&mut session, "dup.ttf", font_bytes, false)
        .unwrap();
    assert_eq!(faces2, faces);
    assert_eq!(session.font_families(), before_fams);

    // Remove both font files and verify the session drops the removed font family.
    assert!(
        lib.remove_asset(&mut session, &mut dummy_ids, "fonts", &stored_fname, None)
            .unwrap()
            .0
    );
    assert!(
        lib.remove_asset(&mut session, &mut dummy_ids, "fonts", "dup.ttf", None)
            .unwrap()
            .0
    );
    assert!(lib.list().fonts.is_empty());
    assert!(session.font_families().is_empty());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn asset_library_supports_concurrent_readers_and_writers() {
    let tmp = std::env::temp_dir().join(format!(
        "quire-assets-concurrent-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    let lib = Arc::new(AssetLibrary::with_system_fonts(
        tmp.clone(),
        Arc::new(FontRegistry::new()),
    ));

    let mut handles = Vec::new();
    for t in 0..4 {
        let lib_c = Arc::clone(&lib);
        handles.push(std::thread::spawn(move || {
            let mut s = session_with_project();
            let mut ids = HashSet::new();
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>{t}</text></svg>"#
            );
            let id = format!("thread-orn-{t}");
            lib_c
                .install_craft_asset_bytes(
                    &mut s,
                    &mut ids,
                    "ornaments",
                    &id,
                    "t.svg",
                    svg.into_bytes(),
                    false, None,
                )
                .unwrap();
            let _ = lib_c.list();
            let _ = lib_c.load_fonts_into(&mut s).unwrap();
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(lib.list().ornaments.len(), 4);
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn validate_asset_id_rejects_windows_drive_and_ads_colons_and_remove_preserves_embedded() {
    for bad in [
        "C:notes.txt",
        "D:evil.ttf",
        "orn:stream",
        "../escape",
        "bad\x00id",
        "CON",
        "con.png",
        "nul",
        "PRN",
        "AUX.svg",
        "COM1",
        "lpt9.ttf",
        "COM\u{00B9}",
        "lpt\u{00B3}.svg",
        "foo*bar",
        "a<b",
        "a>b",
        "a\"b",
        "a|b",
        "a?b",
        "trailing.",
    ] {
        assert!(
            validate_asset_id(bad).is_err(),
            "expected validate_asset_id to reject {bad:?}"
        );
    }

    // 4-byte UTF-8 stems where byte index 3 falls inside a multi-byte char must never panic.
    for valid_utf8 in ["Noé", "éé", "üö", "a中", "🎉"] {
        assert!(
            validate_asset_id(valid_utf8).is_ok(),
            "expected validate_asset_id to accept non-reserved UTF-8 {valid_utf8:?}"
        );
    }

    // Font uploads with Windows reserved stems are safely prefixed or rejected.
    let font_bytes = BUNDLED_LIBERATION_SERIF[0];
    let safe_con = font_upload_name("CON.ttf", font_bytes).expect("CON.ttf sanitized");
    assert_eq!(safe_con, "file_CON.ttf");
    assert!(
        font_upload_name("-CON.ttf", font_bytes).is_err(),
        "leading-dash reserved stem must not produce bare CON.ttf"
    );

    let tmp = std::env::temp_dir().join(format!("quire-assets-embed-guard-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(FontRegistry::new()));
    let mut s = session_with_project();
    let mut library_ids = HashSet::new();

    // Seed an archive-embedded custom asset directly in the session (not tracked in library_ids).
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"></svg>"#.to_vec();
    s.add_custom_asset("embedded-orn", "image/svg+xml", svg)
        .unwrap();

    let (removed, _) = lib
        .remove_asset(&mut s, &mut library_ids, "ornaments", "embedded-orn", None)
        .unwrap();
    assert!(!removed);
    assert!(
        s.get_asset(&AssetId("embedded-orn".to_string())).is_some(),
        "removing a missing local library ID must never delete a same-ID archive-embedded asset"
    );

    // Wrong-category removal must return false and leave the live session asset intact.
    let orn_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12"></svg>"#.to_vec();
    lib.install_craft_asset_bytes(
        &mut s,
        &mut library_ids,
        "ornaments",
        "fleuron",
        "f.svg",
        orn_svg,
        false,
        None,
    )
    .unwrap();
    let (wrong_cat_removed, _) = lib
        .remove_asset(&mut s, &mut library_ids, "initials", "fleuron", None)
        .unwrap();
    assert!(!wrong_cat_removed);
    assert!(
        s.get_asset(&AssetId("fleuron".to_string())).is_some(),
        "wrong-category remove must not strip live session asset from another category"
    );
    let _ = fs::remove_dir_all(&tmp);
}

pub(crate) fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                if crc & 1 != 0 {
                    crc = (crc >> 1) ^ 0xEDB8_8320;
                } else {
                    crc >>= 1;
                }
            }
        }
        !crc
    }

    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let size = data.len() as u32;
        let local_offset = out.len() as u32;

        // Local file header
        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method = Stored
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header
        central.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0u16.to_le_bytes()); // flags
        central.extend_from_slice(&0u16.to_le_bytes()); // method = Stored
        central.extend_from_slice(&0u16.to_le_bytes()); // mod time
        central.extend_from_slice(&0u16.to_le_bytes()); // mod date
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central.extend_from_slice(&0u16.to_le_bytes()); // disk start
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attr
        central.extend_from_slice(&0u32.to_le_bytes()); // external attr
        central.extend_from_slice(&local_offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    let count = entries.len() as u16;
    out.extend_from_slice(&central);

    // End of central directory record
    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    out
}

#[test]
fn install_font_upload_extracts_zip_enforces_conflicts_and_supports_overwrite() {
    let regular = BUNDLED_LIBERATION_SERIF[0];
    let bold = BUNDLED_LIBERATION_SERIF[2];
    let italic = BUNDLED_LIBERATION_SERIF[1];

    let tmp = std::env::temp_dir().join(format!("quire-font-zip-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(FontRegistry::new()));
    let mut session = QuireSession::new();
    assert_eq!(lib.load_fonts_into(&mut session).unwrap(), 1);

    let pack_zip = build_stored_zip(&[
        ("OFL.txt", b"SIL Open Font License"),
        ("__MACOSX/static/._Pack-Regular.ttf", regular),
        ("Pack-VariableFont_wght.ttf", regular),
        ("static/Pack-Regular.ttf", regular),
        ("static/Pack-Bold.ttf", bold),
    ]);

    let report = lib
        .install_font_upload(&mut session, "Pack.zip", pack_zip.clone(), false, None)
        .expect("install font zip");
    assert_eq!(report.filenames, vec!["Pack-Bold.ttf", "Pack-Regular.ttf"]);
    assert_eq!(report.saved_paths.len(), 2);
    assert_eq!(report.faces_added, 2);
    assert_eq!(report.skipped_variable_count, 1);
    assert_eq!(report.font_rev, 2);
    assert_eq!(lib.list().fonts, vec!["Pack-Bold.ttf", "Pack-Regular.ttf"]);
    assert!(
        session
            .font_families()
            .iter()
            .any(|f| f.eq_ignore_ascii_case("Liberation Serif"))
    );

    // Multi-file conflict when overwrite=false fails cleanly and lists all conflicts.
    let multi_err = lib
        .install_font_upload(&mut session, "Pack.zip", pack_zip.clone(), false, None)
        .expect_err("duplicate font zip must fail without overwrite");
    assert!(
        multi_err.contains("already exist")
            && multi_err.contains("Pack-Bold.ttf")
            && multi_err.contains("Pack-Regular.ttf"),
        "unexpected conflict error: {multi_err}"
    );
    assert_eq!(lib.font_revision(), 2);

    // Partial conflict (1 existing + 1 brand-new file) must reject BEFORE writing ANY file.
    let partial_zip = build_stored_zip(&[
        ("static/Pack-Regular.ttf", regular),
        ("static/Pack-Italic.ttf", italic),
    ]);
    let single_err = lib
        .install_font_upload(&mut session, "Partial.zip", partial_zip, false, None)
        .expect_err("partial conflict must fail without overwrite");
    assert!(
        single_err.contains("already exists in local library")
            && single_err.contains("Pack-Regular.ttf"),
        "unexpected single-conflict error: {single_err}"
    );
    assert!(
        !tmp.join("fonts/Pack-Italic.ttf").exists(),
        "non-conflicting file must not be written when another entry conflicts"
    );
    assert_eq!(lib.font_revision(), 2);

    // Overwrite=true replaces cleanly, bumps font_rev once, and reloads session fonts.
    let overwrite_report = lib
        .install_font_upload(&mut session, "Pack.zip", pack_zip.clone(), true, None)
        .expect("overwrite font zip");
    assert_eq!(overwrite_report.font_rev, 3);
    assert_eq!(overwrite_report.skipped_variable_count, 1);
    assert_eq!(
        overwrite_report.filenames,
        vec!["Pack-Bold.ttf", "Pack-Regular.ttf"]
    );

    // A full host path as the filename (what a stdio `path` input passes) installs the same way.
    let zip_disk = tmp.join("italic-only.zip");
    let disk_report = lib
        .install_font_upload(
            &mut session,
            zip_disk.to_str().unwrap(),
            build_stored_zip(&[("Pack-Italic.ttf", italic)]),
            false,
            None,
        )
        .expect("install font zip named by a host path");
    assert_eq!(disk_report.filenames, vec!["Pack-Italic.ttf"]);
    assert_eq!(disk_report.font_rev, 4);
    assert_eq!(
        lib.list().fonts,
        vec!["Pack-Bold.ttf", "Pack-Italic.ttf", "Pack-Regular.ttf"]
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn failed_font_zip_staging_or_rename_preserves_library_and_session() {
    let regular = BUNDLED_LIBERATION_SERIF[0];
    let bold = BUNDLED_LIBERATION_SERIF[2];
    let zip = build_stored_zip(&[
        ("A.ttf", bold),
        ("B.ttf", bold),
        ("C.ttf", bold),
        ("D.ttf", bold),
    ]);
    let tmp = std::env::temp_dir().join(format!("quire-font-zip-rollback-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(FontRegistry::new()));
    let mut session = session_with_project();
    let dir = tmp.join("fonts");

    // Grow the same library from empty to mixed to fully populated.
    for additions in [&[][..], &["A.ttf", "b.ttf"][..], &["C.ttf", "D.ttf"][..]] {
        for name in additions {
            lib.install_font_bytes(&mut session, name, regular.to_vec(), false)
                .unwrap();
        }
        let before = lib.list();
        let rev = lib.font_revision();
        let version = session.state_version();
        let key = session.archive_font_key();
        for fail_stage in [true, false] {
            let err = lib
                .install_fonts(
                    &mut session,
                    extract_font_upload_zip(&zip).unwrap(),
                    true,
                    None,
                    |dst, bytes| {
                        if fail_stage && dst.ends_with("B.ttf") {
                            return Err(HostOpError::io("stage second font"));
                        }
                        if !fail_stage && dst.ends_with("D.ttf") {
                            // A real rename onto a directory fails on Windows and Unix.
                            return PendingFile::write(&dir, bytes);
                        }
                        PendingFile::write(dst, bytes)
                    },
                )
                .unwrap_err();
            assert!(err.contains(if fail_stage {
                "stage second font"
            } else {
                "commit file"
            }));
            assert_eq!(fs::read_dir(&dir).unwrap().count(), before.fonts.len());
            for name in &before.fonts {
                assert_eq!(fs::read(dir.join(name)).unwrap(), regular);
            }
            let after = lib.list();
            assert_eq!(after.library_revision, before.library_revision);
            assert_eq!(after.fonts, before.fonts);
            assert_eq!(after.font_digests, before.font_digests);
            assert_eq!(lib.font_revision(), rev);
            assert_eq!(session.state_version(), version);
            assert_eq!(session.archive_font_key(), key);
        }
    }
    let installed = lib
        .install_font_upload(&mut session, "fonts.zip", zip, true, None)
        .unwrap();
    assert_eq!(installed.filenames.len(), 4);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 4);
    for name in installed.filenames {
        assert_eq!(fs::read(dir.join(name)).unwrap(), bold);
    }
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn list_reports_parsed_font_families_even_when_filename_differs_from_family() {
    let tmp = std::env::temp_dir().join(format!(
        "quire-font-families-listing-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(FontRegistry::new()));
    let mut session = QuireSession::new();
    let mut dummy_ids = HashSet::new();

    let regular = BUNDLED_LIBERATION_SERIF[0].to_vec();
    lib.install_font_bytes(&mut session, "mystery-font.ttf", regular, false)
        .expect("install font with non-matching filename");

    // Corrupt font files dropped directly into fonts/ must not fail listing.
    fs::write(tmp.join("fonts/corrupt.ttf"), b"not-a-font").unwrap();

    let listing = lib.list();
    assert_eq!(listing.fonts, vec!["corrupt.ttf", "mystery-font.ttf"]);
    assert_eq!(
        listing.font_families.get("mystery-font.ttf"),
        Some(&vec!["Liberation Serif".to_string()])
    );
    assert_eq!(listing.font_families.get("corrupt.ttf"), Some(&Vec::new()));

    assert!(
        lib.remove_asset(
            &mut session,
            &mut dummy_ids,
            "fonts",
            "mystery-font.ttf",
            None
        )
        .unwrap()
        .0
    );
    let after = lib.list();
    assert!(!after.font_families.contains_key("mystery-font.ttf"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn install_craft_asset_rejects_embedded_session_collision_until_overwrite() {
    let tmp = std::env::temp_dir().join(format!(
        "quire-embedded-collision-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(FontRegistry::new()));
    let mut session = session_with_project();
    let mut lib_ids = HashSet::new();

    let svg_embedded = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#111"/></svg>"##;
    let svg_new = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><circle cx="5" cy="5" r="4" fill="#900"/></svg>"##;
    session
        .add_custom_asset("init-a", "image/svg+xml", svg_embedded.to_vec())
        .unwrap();

    // Not in local library, but present in the open book: overwrite=false must return Conflict.
    let err = lib
        .install_craft_asset_bytes(
            &mut session,
            &mut lib_ids,
            "initials",
            "init-a",
            "A.svg",
            svg_new.to_vec(),
            false,
            None,
        )
        .expect_err("embedded session asset collision must fail without overwrite");
    assert!(
        matches!(err, HostOpError::Conflict(_)),
        "expected HostOpError::Conflict, got {err:?}"
    );
    assert!(err.contains("already exists in the open book"));
    assert_eq!(
        session.get_asset(&AssetId("init-a".into())).unwrap().1,
        svg_embedded
    );

    // With overwrite=true it replaces cleanly and enters the local library.
    lib.install_craft_asset_bytes(
        &mut session,
        &mut lib_ids,
        "initials",
        "init-a",
        "A.svg",
        svg_new.to_vec(),
        true,
        None,
    )
    .expect("overwrite embedded session asset");
    assert_eq!(
        session.get_asset(&AssetId("init-a".into())).unwrap().1,
        svg_new
    );
    assert_eq!(lib.list().initials, vec!["init-a"]);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn craft_asset_and_font_collisions_fold_case_and_unicode_normalization() {
    let tmp = std::env::temp_dir().join(format!(
        "quire-ntfs-apfs-collision-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(FontRegistry::new()));
    let mut session = session_with_project();
    let mut lib_ids = HashSet::new();

    let svg_a = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#111"/></svg>"##;
    let svg_b = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><circle cx="5" cy="5" r="4" fill="#900"/></svg>"##;

    // Install NFC "café" in ornaments.
    lib.install_craft_asset_bytes(
        &mut session,
        &mut lib_ids,
        "ornaments",
        "caf\u{00E9}",
        "cafe.svg",
        svg_a.to_vec(),
        false,
        None,
    )
    .expect("install NFC craft asset");

    // NFD + uppercase "CAFE\u{0301}" in the SAME category must collide without overwrite.
    let same_cat_err = lib
        .install_craft_asset_bytes(
            &mut session,
            &mut lib_ids,
            "ornaments",
            "CAFE\u{0301}",
            "cafe.svg",
            svg_b.to_vec(),
            false,
            None,
        )
        .expect_err("case/NFD variant in same category must conflict");
    assert!(
        matches!(same_cat_err, HostOpError::Conflict(_)),
        "{same_cat_err:?}"
    );

    // Case/NFD variant in a DIFFERENT category must also collide across the shared craft namespace.
    let cross_cat_err = lib
        .install_craft_asset_bytes(
            &mut session,
            &mut lib_ids,
            "pages",
            "Cafe\u{0301}",
            "cafe.svg",
            svg_b.to_vec(),
            false,
            None,
        )
        .expect_err("case/NFD variant across categories must fail");
    assert!(
        matches!(cross_cat_err, HostOpError::InvalidInput(_)),
        "{cross_cat_err:?}"
    );

    // Overwriting with a new case variant replaces cleanly without leaving duplicate files or
    // deleting the newly written file, AND sibling sessions drop the superseded case ID.
    let mut sibling = session_with_project();
    let mut sibling_ids = HashSet::new();
    let (rev1, _) = lib.sync_craft_assets_into(&mut sibling, &mut sibling_ids, 0);
    assert!(
        sibling
            .get_asset(&AssetId("caf\u{00E9}".to_string()))
            .is_some()
    );

    lib.install_craft_asset_bytes(
        &mut session,
        &mut lib_ids,
        "ornaments",
        "Caf\u{00E9}",
        "cafe.svg",
        svg_b.to_vec(),
        true,
        None,
    )
    .expect("overwrite case variant cleanly");
    assert_eq!(lib.list().ornaments, vec!["Caf\u{00E9}"]);
    let (rev2, _) = lib.sync_craft_assets_into(&mut sibling, &mut sibling_ids, rev1);
    assert!(
        sibling
            .get_asset(&AssetId("caf\u{00E9}".to_string()))
            .is_none(),
        "sibling session must drop superseded case ID after overwrite"
    );
    assert_eq!(
        sibling
            .get_asset(&AssetId("Caf\u{00E9}".to_string()))
            .map(|(_, b)| b),
        Some(svg_b.as_slice()),
        "sibling session must receive the new canonical ID"
    );
    assert!(
        session
            .get_asset(&AssetId("caf\u{00E9}".to_string()))
            .is_none(),
        "installing session must not retain superseded case ID"
    );

    // Removing the new ID cleans both sessions completely.
    lib.remove_asset(&mut session, &mut lib_ids, "ornaments", "Caf\u{00E9}", None)
        .expect("remove overwritten craft asset");
    let _ = lib.sync_craft_assets_into(&mut sibling, &mut sibling_ids, rev2);
    assert!(
        sibling
            .get_asset(&AssetId("Caf\u{00E9}".to_string()))
            .is_none()
    );
    assert!(
        sibling
            .get_asset(&AssetId("caf\u{00E9}".to_string()))
            .is_none()
    );

    // Fonts fold case + NFC collisions, name the stored file on conflict, and remove symmetrically.
    let regular = BUNDLED_LIBERATION_SERIF[0].to_vec();
    lib.install_font_bytes(&mut session, "Caf\u{00E9}.TTF", regular.clone(), false)
        .expect("install NFC font");
    let font_err = lib
        .install_font_bytes(&mut session, "cafe\u{0301}.ttf", regular.clone(), false)
        .expect_err("NFD lowercase font must conflict");
    assert!(font_err.contains("already exists"), "{font_err:?}");
    let stored_font_name = lib.list().fonts[0].clone();
    assert!(
        font_err.contains(&stored_font_name),
        "font collision error should name the existing file {stored_font_name:?}: {font_err:?}"
    );
    // Overwriting with another spelling leaves one file, listed under the name the report gives.
    let (saved_path, ..) = lib
        .install_font_bytes(&mut session, "CAF\u{00C9}.ttf", regular, true)
        .expect("overwrite font case variant");
    let listed = lib.list().fonts;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(
        Path::new(&saved_path).file_name(),
        Some(listed[0].as_ref()),
        "the library must list the name it reported"
    );
    let (removed, _) = lib
        .remove_asset(
            &mut session,
            &mut lib_ids,
            "fonts",
            "cafe\u{0301}.ttf",
            None,
        )
        .expect("case-folded font removal");
    assert!(removed, "font removal must fold case + NFC symmetrically");
    assert!(lib.list().fonts.is_empty());

    // ThemeCssStore::delete maps non-regular files to InvalidInput, matching write.
    let dir_as_css = tmp.join("theme-dir");
    fs::create_dir_all(&dir_as_css).unwrap();
    let theme_store = ThemeCssStore::new(dir_as_css);
    assert!(matches!(
        theme_store.delete(),
        Err(ThemeCssError::InvalidInput(_))
    ));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn install_font_rejects_ttc_bombs_with_invalid_input_and_preserves_session() {
    let tmp = std::env::temp_dir().join(format!("quire-ttc-bomb-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(FontRegistry::new()));
    let mut session = session_with_project();

    let bomb = b"ttcf\x00\x01\x00\x00\xff\xff\xff\xff".to_vec();
    let err = lib
        .install_font_upload(&mut session, "x.ttc", bomb, false, None)
        .expect_err("12-byte numFonts=0xFFFFFFFF .ttc must fail with InvalidInput");
    assert!(
        matches!(
            err,
            HostOpError::FontAdmission {
                admission_code: quire_core::typeset::FontAdmissionErrorCode::TooManyCollectionFaces,
                ..
            }
        ),
        "expected FontAdmission(TooManyCollectionFaces) for TTC bomb, got {err:?}"
    );
    assert!(session.has_project());
    assert!(lib.list().fonts.is_empty());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn remove_referenced_library_ornament_keeps_open_and_sibling_books_compilable_and_saveable() {
    use quire_core::model::PageOrnamentPatch;
    use quire_core::session::TypographyPatch;

    let tmp = std::env::temp_dir().join(format!("quire-orn-pin-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let mut bundled = FontRegistry::new();
    for f in BUNDLED_LIBERATION_SERIF {
        bundled.add_font_bytes(f.to_vec());
    }
    let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(bundled));

    let mut s1 = session_with_project();
    let _ = lib.load_fonts_into(&mut s1);
    let mut s1_ids = HashSet::new();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 8"><rect width="24" height="8"/></svg>"#;
    let (_, rev1) = lib
        .install_craft_asset_bytes(
            &mut s1,
            &mut s1_ids,
            "ornaments",
            "fleuron",
            "fleuron.svg",
            svg.to_vec(),
            false,
            None,
        )
        .unwrap();
    s1.set_typography(
        1,
        TypographyPatch {
            chapter_heading_ornament_asset: Some(Some(AssetId("fleuron".into()))),
            ..Default::default()
        },
    )
    .unwrap();

    // Sibling session also loads `fleuron` and prints it on its divider pages.
    let mut s2 = session_with_project();
    let _ = lib.load_fonts_into(&mut s2);
    let mut s2_ids = HashSet::new();
    let (_, rev_s2) = lib.load_craft_assets_into(&mut s2, &mut s2_ids);
    assert_eq!(rev_s2, rev1);
    s2.set_typography(
        1,
        TypographyPatch {
            divider_ornament: Some(PageOrnamentPatch {
                asset: Some(Some(AssetId("fleuron".into()))),
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .unwrap();

    // Removing from host library deletes disk copy but keeps both open sessions valid.
    let (removed, _) = lib
        .remove_asset(&mut s1, &mut s1_ids, "ornaments", "fleuron", None)
        .unwrap();
    assert!(removed);
    let _ = lib.sync_craft_assets_into(&mut s2, &mut s2_ids, rev_s2);

    for (label, sess) in [("owning session", &mut s1), ("sibling session", &mut s2)] {
        sess.compile_and_inspect(1)
            .unwrap_or_else(|e| panic!("{label} must compile after library remove: {e}"));
        let saved = sess
            .export_project_archive()
            .unwrap_or_else(|e| panic!("{label} must export archive after library remove: {e}"));
        let mut reopened = QuireSession::new();
        reopened
            .load_project_archive(&saved)
            .unwrap_or_else(|e| panic!("{label} saved archive must reopen cleanly: {e}"));
    }

    let _ = fs::remove_dir_all(&tmp);
}

fn font_with_renamed_family(base: &[u8], new_family_16: &str) -> Vec<u8> {
    assert_eq!(new_family_16.len(), "Liberation Serif".len());
    let mut out = base.to_vec();
    let old_ascii = b"Liberation Serif";
    let new_ascii = new_family_16.as_bytes();
    for i in 0..=out.len().saturating_sub(old_ascii.len()) {
        if &out[i..i + old_ascii.len()] == old_ascii {
            out[i..i + new_ascii.len()].copy_from_slice(new_ascii);
        }
    }
    let old_u16: Vec<u8> = "Liberation Serif"
        .encode_utf16()
        .flat_map(|u| u.to_be_bytes())
        .collect();
    let new_u16: Vec<u8> = new_family_16
        .encode_utf16()
        .flat_map(|u| u.to_be_bytes())
        .collect();
    for i in 0..=out.len().saturating_sub(old_u16.len()) {
        if &out[i..i + old_u16.len()] == old_u16.as_slice() {
            out[i..i + new_u16.len()].copy_from_slice(&new_u16);
        }
    }
    out
}

#[test]
fn font_quarantine_promotes_dead_owners_preserves_live_siblings_and_scopes_to_referenced_fonts() {
    let regular = BUNDLED_LIBERATION_SERIF[0];
    let bold = BUNDLED_LIBERATION_SERIF[2];
    let unreferenced_bytes = font_with_renamed_family(regular, "UnreferencedFont");
    let unreferenced_digest = quire_core::typeset::font_bytes_digest(&unreferenced_bytes);
    let digest = quire_core::typeset::font_bytes_digest(regular);
    let tmp =
        std::env::temp_dir().join(format!("quire-font-quarantine-boot-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let assets_dir = tmp.join("assets");
    let qpath = tmp.join("font-quarantine.json");

    // 1. Install a referenced user font and an unreferenced distinct-family user font alongside a
    //    bundled primary face; verify clean guard, live-sibling preservation, referenced-only
    //    attribution, dry-run extra_families attribution, and dead-owner crash promotion.
    {
        let mut bundled_reg = FontRegistry::new();
        bundled_reg.add_font_bytes(regular.to_vec());
        let lib = AssetLibrary::with_quarantine_path(
            assets_dir.clone(),
            Arc::new(bundled_reg),
            qpath.clone(),
        );
        let mut session = session_with_project();
        lib.load_fonts_into(&mut session).unwrap();
        lib.install_font_bytes(&mut session, "CrashFont.ttf", regular.to_vec(), false)
            .unwrap();
        lib.install_font_bytes(
            &mut session,
            "UnusedDisplay.ttf",
            unreferenced_bytes.clone(),
            false,
        )
        .unwrap();
        assert!(
            session
                .font_families()
                .iter()
                .any(|f| f.eq_ignore_ascii_case("UnreferencedFont"))
        );

        // Clean compile guard records the referenced "Liberation Serif" user font while excluding
        // the unreferenced "UnreferencedFont" user font, and clears on normal drop.
        {
            let _guard = lib.begin_compile_guard(&session, Some(1), &[]);
            let live_raw = fs::read_to_string(&qpath).expect("sentinel written during compile");
            assert!(live_raw.contains(&digest));
            assert!(
                !live_raw.contains(&unreferenced_digest),
                "unreferenced user font must not be recorded in compile sentinel"
            );

            // A sibling host starting while `lib` is live must NOT promote `lib`'s fonts.
            let sibling = AssetLibrary::with_quarantine_path(
                assets_dir.clone(),
                Arc::new(FontRegistry::new()),
                qpath.clone(),
            );
            assert!(
                sibling.list().quarantined_fonts.is_empty(),
                "live sibling compile must not be promoted as a crash"
            );
        }
        let after_clean: quire_core::typeset::FontQuarantineState =
            serde_json::from_str(&fs::read_to_string(&qpath).unwrap()).unwrap();
        assert!(after_clean.in_flight_by_owner.is_empty());
        assert!(after_clean.quarantined.is_empty());

        // Dry-run extra_families includes the candidate family in the compile sentinel.
        {
            let _guard = lib.begin_compile_guard(&session, Some(1), &["UnreferencedFont"]);
            let live_raw = fs::read_to_string(&qpath).expect("sentinel written during dry run");
            assert!(
                live_raw.contains(&unreferenced_digest),
                "dry-run extra family must be recorded in compile sentinel"
            );
        }

        // Remove the unreferenced helper font before simulating CrashFont.ttf's crash so the
        // remaining quarantine checks focus cleanly on CrashFont.ttf.
        let mut craft_ids = HashSet::new();
        lib.remove_asset(
            &mut session,
            &mut craft_ids,
            "fonts",
            "UnusedDisplay.ttf",
            None,
        )
        .unwrap();

        // Simulate an unrecovered crash (SIGABRT): forget live guard and release the OS owner lock.
        let guard = lib.begin_compile_guard(&session, Some(1), &[]);
        std::mem::forget(guard);
        lib.simulate_crash_release_owner_lock();
    }

    // 2. Fresh startup promotes the dead owner's sentinel into `quarantined` and skips the font.
    let lib = AssetLibrary::with_quarantine_path(
        assets_dir.clone(),
        Arc::new(FontRegistry::new()),
        qpath.clone(),
    );
    let listing = lib.list();
    assert_eq!(listing.fonts, vec!["CrashFont.ttf"]);
    assert_eq!(listing.font_digests.get("CrashFont.ttf"), Some(&digest));
    assert_eq!(listing.quarantined_fonts.len(), 1);
    assert_eq!(listing.quarantined_fonts[0].digest, digest);
    assert_eq!(listing.quarantined_fonts[0].name, "CrashFont.ttf");
    assert!(!listing.quarantined_fonts[0].is_system_font);

    let mut session = session_with_project();
    lib.load_fonts_into(&mut session).unwrap();
    assert!(
        session.font_families().is_empty(),
        "quarantined user font must be skipped on startup load: {:?}",
        session.font_families()
    );

    // 3. Re-enabling restores the font immediately into the session and clears quarantine.
    let (reenabled, rev_after_reenable) = lib
        .reenable_quarantined_font(&mut session, &digest, None)
        .unwrap();
    assert!(reenabled);
    assert!(rev_after_reenable > 1);
    assert!(lib.list().quarantined_fonts.is_empty());
    assert!(
        session
            .font_families()
            .iter()
            .any(|f| f.eq_ignore_ascii_case("Liberation Serif"))
    );

    // 4. Caught unwind panic inside CompileFontGuard promotes immediately and bumps font_rev.
    let rev_before_panic = lib.font_revision();
    let panic_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = lib.begin_compile_guard(&session, Some(1), &[]);
        panic!("simulated render panic");
    }));
    assert!(panic_res.is_err());
    assert!(lib.font_revision() > rev_before_panic);
    assert_eq!(lib.list().quarantined_fonts.len(), 1);

    // 5. Removing by digest deletes BOTH the disk font file and the quarantine record.
    let mut craft_ids = HashSet::new();
    let (removed, _) = lib
        .remove_asset(&mut session, &mut craft_ids, "fonts", &digest, None)
        .unwrap();
    assert!(removed);
    assert!(lib.list().fonts.is_empty());
    assert!(lib.list().quarantined_fonts.is_empty());
    assert!(session.font_families().is_empty());

    // 6. Referenced OS system font is attributed on panic, skipped on reload, never un-quarantined
    //    by `remove_asset`, and restored cleanly by `reenable_quarantined_font`.
    let sys_digest = quire_core::typeset::font_bytes_digest(bold);
    let mut sys_reg = FontRegistry::new();
    sys_reg.add_system_font_bytes("HostSystemSerif.ttf", bold.to_vec());
    let sys_lib = AssetLibrary::with_quarantine_path(assets_dir, Arc::new(sys_reg), qpath);
    let mut sys_session = session_with_project();
    sys_lib.load_fonts_into(&mut sys_session).unwrap();
    assert!(
        sys_session
            .font_families()
            .iter()
            .any(|f| f.eq_ignore_ascii_case("Liberation Serif"))
    );
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = sys_lib.begin_compile_guard(&sys_session, Some(1), &[]);
        panic!("simulated system font panic");
    }));
    let q_list = sys_lib.list().quarantined_fonts;
    assert_eq!(q_list.len(), 1);
    assert_eq!(q_list[0].digest, sys_digest);
    assert!(q_list[0].is_system_font);

    sys_lib.reload_fonts_into(&mut sys_session).unwrap();
    assert!(sys_session.font_families().is_empty());

    let (sys_removed, _) = sys_lib
        .remove_asset(&mut sys_session, &mut craft_ids, "fonts", &sys_digest, None)
        .unwrap();
    assert!(!sys_removed);
    assert_eq!(sys_lib.list().quarantined_fonts.len(), 1);

    let (sys_reenabled, _) = sys_lib
        .reenable_quarantined_font(&mut sys_session, &sys_digest, None)
        .unwrap();
    assert!(sys_reenabled);
    assert!(
        sys_session
            .font_families()
            .iter()
            .any(|f| f.eq_ignore_ascii_case("Liberation Serif"))
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn font_quarantine_deliberate_shutdown_clears_sentinel_and_startup_sweeps_stale_owner_locks() {
    let regular = BUNDLED_LIBERATION_SERIF[0];
    let tmp = std::env::temp_dir().join(format!(
        "quire-font-quarantine-shutdown-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    let assets_dir = tmp.join("assets");
    let qpath = tmp.join("font-quarantine.json");

    // Seed a stale unlocked owner lock file left behind by an earlier exited process.
    fs::create_dir_all(&tmp).unwrap();
    let stale_lock = tmp.join(".font-quarantine-owner-p999999-1.lock");
    fs::write(&stale_lock, b"").unwrap();
    assert!(stale_lock.exists());

    // 1. Opening AssetLibrary sweeps stale unlocked owner lock files automatically.
    {
        let lib = AssetLibrary::with_quarantine_path(
            assets_dir.clone(),
            Arc::new(FontRegistry::new()),
            qpath.clone(),
        );
        assert!(
            !stale_lock.exists(),
            "stale unlocked owner lock file must be swept on startup"
        );

        let mut session = session_with_project();
        lib.load_fonts_into(&mut session).unwrap();
        lib.install_font_bytes(&mut session, "Healthy.ttf", regular.to_vec(), false)
            .unwrap();

        // Simulate a slow compile still running when deliberate shutdown fires (guard never drops).
        let guard = lib.begin_compile_guard(&session, Some(1), &[]);
        std::mem::forget(guard);
        lib.abandon_font_quarantine_on_shutdown();

        // Late compile guards after shutdown begins must be no-ops.
        let late_guard = lib.begin_compile_guard(&session, Some(1), &[]);
        std::mem::forget(late_guard);
    }

    // 2. Fresh startup after deliberate shutdown must NOT quarantine the healthy font.
    let reopened =
        AssetLibrary::with_quarantine_path(assets_dir, Arc::new(FontRegistry::new()), qpath);
    assert!(
        reopened.list().quarantined_fonts.is_empty(),
        "deliberate shutdown mid-compile must never quarantine healthy fonts"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn font_listing_cache_stays_consistent_across_install_overwrite_and_remove() {
    let regular = BUNDLED_LIBERATION_SERIF[0];
    let bold = BUNDLED_LIBERATION_SERIF[2];
    let tmp = std::env::temp_dir().join(format!("quire-asset-list-cache-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(FontRegistry::new()));
    let mut session = session_with_project();
    let mut craft_ids = HashSet::new();

    lib.install_font_bytes(&mut session, "BookFace.ttf", regular.to_vec(), false)
        .unwrap();
    let first = lib.list();
    let second = lib.list();
    assert_eq!(first.fonts, vec!["BookFace.ttf"]);
    assert_eq!(second.fonts, first.fonts);
    assert_eq!(second.font_families, first.font_families);
    assert_eq!(second.font_digests, first.font_digests);
    let regular_digest = first.font_digests["BookFace.ttf"].clone();

    // Overwriting with different bytes must invalidate cached digest immediately.
    lib.install_font_bytes(&mut session, "BookFace.ttf", bold.to_vec(), true)
        .unwrap();
    let overwritten = lib.list();
    assert_ne!(overwritten.font_digests["BookFace.ttf"], regular_digest);

    // Removing the font must prune it from the listing and cache.
    let (removed, _) = lib
        .remove_asset(&mut session, &mut craft_ids, "fonts", "BookFace.ttf", None)
        .unwrap();
    assert!(removed);
    assert!(lib.list().fonts.is_empty());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn cross_process_quarantine_changes_bump_live_font_rev_and_skip_parsing_quarantined_bytes() {
    use quire_core::typeset::{ActiveFontRef, FontQuarantineState};

    let regular = BUNDLED_LIBERATION_SERIF[0];
    let tmp = std::env::temp_dir().join(format!(
        "quire-cross-proc-quarantine-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    let assets_dir = tmp.join("assets");
    let qpath = tmp.join("font-quarantine.json");

    let live_server = AssetLibrary::with_quarantine_path(
        assets_dir.clone(),
        Arc::new(FontRegistry::new()),
        qpath.clone(),
    );
    let sibling_cli = AssetLibrary::with_quarantine_path(
        assets_dir.clone(),
        Arc::new(FontRegistry::new()),
        qpath.clone(),
    );

    let mut live_session = session_with_project();
    let mut sibling_session = session_with_project();
    let rev0 = live_server.load_fonts_into(&mut live_session).unwrap();
    sibling_cli.load_fonts_into(&mut sibling_session).unwrap();

    live_server
        .install_font_bytes(&mut live_session, "SharedFace.ttf", regular.to_vec(), false)
        .unwrap();
    let rev_installed = live_server.sync_from_disk();
    assert!(rev_installed > rev0);
    assert!(
        !live_session.font_families().is_empty(),
        "installed font must be active before sibling quarantine"
    );

    // 1. Sibling process quarantines the font via a panicking compile guard.
    sibling_cli.reload_fonts_into(&mut sibling_session).unwrap();
    let panic_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = sibling_cli.begin_compile_guard(&sibling_session, Some(1), &[]);
        panic!("simulated font render panic in sibling process");
    }));
    assert!(panic_res.is_err());

    // Live server detects the on-disk quarantine change immediately and bumps font_rev.
    let rev_quarantined = live_server.sync_from_disk();
    assert!(
        rev_quarantined > rev_installed,
        "live server must bump font_rev after sibling quarantine"
    );
    live_server
        .reload_fonts_into(&mut live_session)
        .expect("reload after sibling quarantine");
    assert!(
        live_session.font_families().is_empty(),
        "quarantined font must be unloaded in live session"
    );
    let listed_quarantined = live_server.list();
    assert_eq!(
        listed_quarantined
            .font_families
            .get("SharedFace.ttf")
            .map(Vec::as_slice),
        Some(&[][..]),
        "listing a quarantined font must skip parsing and report empty families"
    );

    // 2. Sibling process re-enables the font -> live server sees the re-enable immediately.
    let (reenabled, _) = sibling_cli
        .reenable_quarantined_font(&mut sibling_session, "SharedFace.ttf", None)
        .unwrap();
    assert!(reenabled);
    for key in [
        "SharedFace.ttf",
        listed_quarantined.font_digests["SharedFace.ttf"].as_str(),
    ] {
        let reviewed = Some(listed_quarantined.library_revision.as_str());
        assert_eq!(
            live_server.reenable_quarantined_font(&mut live_session, key, reviewed),
            Err(HostOpError::AssetLibraryChanged)
        );
        assert_eq!(
            live_server.remove_asset(
                &mut live_session,
                &mut HashSet::new(),
                "fonts",
                key,
                reviewed
            ),
            Err(HostOpError::AssetLibraryChanged)
        );
    }
    let rev_reenabled = live_server.sync_from_disk();
    assert!(
        rev_reenabled > rev_quarantined,
        "live server must bump font_rev after sibling re-enable"
    );
    live_server
        .reload_fonts_into(&mut live_session)
        .expect("reload after sibling re-enable");
    assert!(
        !live_session.font_families().is_empty(),
        "re-enabled font must be active again"
    );
    let listed_restored = live_server.list();
    assert!(
        !listed_restored.font_families["SharedFace.ttf"].is_empty(),
        "listing a re-enabled font must parse its family names again"
    );

    // 3. Uploading unparseable bytes with valid SFNT magic whose digest is already quarantined
    //    must skip `validate_font_upload` completely (never parse quarantined bytes).
    let corrupt_sfnt = b"\x00\x01\x00\x00not-a-valid-table-directory".to_vec();
    let corrupt_digest = font_bytes_digest(&corrupt_sfnt);
    let mut state = FontQuarantineState::default();
    state.promote_refs(&[ActiveFontRef {
        digest: corrupt_digest.clone(),
        name: "Poisoned.ttf".into(),
        is_system_font: false,
    }]);
    fs::write(&qpath, serde_json::to_vec_pretty(&state).unwrap()).unwrap();

    let report = live_server
        .install_font_upload(&mut live_session, "Poisoned.ttf", corrupt_sfnt, false, None)
        .expect("pre-quarantined font upload must skip validation/parsing");
    assert_eq!(report.faces_added, 0);
    assert!(report.admission_records.is_empty());
    let listed = live_server.list();
    assert_eq!(
        listed.font_digests.get("Poisoned.ttf"),
        Some(&corrupt_digest)
    );
    assert_eq!(
        listed.font_families.get("Poisoned.ttf").map(Vec::as_slice),
        Some(&[][..])
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn independent_libraries_choose_one_writer_per_name_and_preserve_disjoint_edits() {
    let root = std::env::temp_dir().join(format!("quire-asset-race-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let open = || AssetLibrary::with_system_fonts(root.clone(), Arc::new(FontRegistry::new()));
    let hosts = [open(), open()];
    let svg = |id: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>{id}</text></svg>"#
        )
        .into_bytes()
    };
    fn write(
        lib: &AssetLibrary,
        id: &str,
        bytes: Vec<u8>,
        token: &str,
    ) -> Result<(String, u64), HostOpError> {
        lib.install_craft_asset_bytes(
            &mut QuireSession::new(),
            &mut HashSet::new(),
            "ornaments",
            id,
            "art.svg",
            bytes,
            true,
            Some(token),
        )
    }
    for turn in 0..4 {
        let barrier = std::sync::Barrier::new(2);
        let outcomes = std::thread::scope(|scope| {
            let barrier = &barrier;
            let writes = [(&hosts[0], "Rose"), (&hosts[1], "rose")].map(|(lib, id)| {
                scope.spawn(move || {
                    let listed = lib.list().library_revision;
                    let bytes = svg(&format!("{turn}-{id}"));
                    barrier.wait();
                    let result = write(lib, id, bytes.clone(), &listed);
                    (bytes, result)
                })
            });
            writes.map(|writer| writer.join().unwrap())
        });
        let winners: Vec<_> = outcomes
            .iter()
            .filter(|(_, result)| result.is_ok())
            .collect();
        assert_eq!(winners.len(), 1);
        assert!(
            outcomes
                .iter()
                .any(|(_, result)| *result == Err(HostOpError::AssetLibraryChanged))
        );
        assert_eq!(
            hosts[0].read_craft_asset(None, "rose").unwrap().1,
            winners[0].0
        );
    }
    let observed = hosts[0].list().library_revision;
    let prior = hosts[0].read_craft_asset(None, "rose").unwrap().1;
    hosts[1]
        .remove_asset(
            &mut QuireSession::new(),
            &mut HashSet::new(),
            "ornaments",
            "rose",
            None,
        )
        .unwrap();
    write(&hosts[1], "Rose", prior, &hosts[1].list().library_revision).unwrap();
    assert_eq!(
        write(&hosts[0], "rose", svg("again"), &observed),
        Err(HostOpError::AssetLibraryChanged)
    );
    write(&hosts[0], "iris", svg("other"), &observed).unwrap();
    let _ = fs::remove_dir_all(root);
}

#[test]
fn an_incomplete_font_rollback_keeps_peer_tokens_invalid() {
    let root = std::env::temp_dir().join(format!("quire-asset-rollback-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let original = BUNDLED_LIBERATION_SERIF[0];
    let replacement = BUNDLED_LIBERATION_SERIF[2];
    let first = AssetLibrary::with_system_fonts(root.clone(), Arc::new(FontRegistry::new()));
    let other = AssetLibrary::with_system_fonts(root.clone(), Arc::new(FontRegistry::new()));
    let mut session = QuireSession::new();
    first
        .install_font_bytes(&mut session, "A.ttf", original.to_vec(), false)
        .unwrap();
    let observed = other.list().library_revision;
    let dir = root.join("fonts");
    let zip = build_stored_zip(&[("A.ttf", replacement), ("B.ttf", replacement)]);
    let error = first
        .install_fonts(
            &mut session,
            extract_font_upload_zip(&zip).unwrap(),
            true,
            None,
            |dst, bytes| {
                if dst.ends_with("B.ttf") {
                    // Lose the staged backup of A, then force the second rename to fail.
                    for file in fs::read_dir(&dir).unwrap() {
                        let path = file.unwrap().path();
                        if is_dotfile(&path) && fs::read(&path).unwrap() == original {
                            fs::remove_file(path).unwrap();
                        }
                    }
                    return PendingFile::write(&dir, bytes);
                }
                PendingFile::write(dst, bytes)
            },
        )
        .unwrap_err();
    assert!(error.contains("rollback failed"));
    assert_eq!(fs::read(dir.join("A.ttf")).unwrap(), replacement);
    assert_eq!(
        other.remove_asset(
            &mut QuireSession::new(),
            &mut HashSet::new(),
            "fonts",
            "A.ttf",
            Some(&observed)
        ),
        Err(HostOpError::AssetLibraryChanged)
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_disabled_font_action_addresses_only_the_reviewed_bytes_across_library_and_book() {
    let root = std::env::temp_dir().join(format!("quire-disabled-target-{}", std::process::id()));
    let regular = BUNDLED_LIBERATION_SERIF[0];
    let italic = BUNDLED_LIBERATION_SERIF[1];
    let digest = font_bytes_digest(regular);
    let name = "Body.ttf";
    let selected = QuarantinedFontEntry {
        name: name.into(),
        digest: digest.clone(),
        is_system_font: false,
    };
    let alias = QuarantinedFontEntry {
        name: digest.to_ascii_uppercase(),
        digest: font_bytes_digest(italic),
        is_system_font: false,
    };
    for book_only in [false, true] {
        for approve in [false, true] {
            let _ = fs::remove_dir_all(&root);
            let lib = AssetLibrary::with_system_fonts(root.clone(), Arc::new(FontRegistry::new()));
            let mut session = session_with_project();
            lib.install_font_bytes(&mut session, name, regular.to_vec(), false)
                .unwrap();
            lib.install_font_bytes(&mut session, "Italic.ttf", italic.to_vec(), false)
                .unwrap();
            let archive = session.export_project_archive().unwrap();
            session.load_project_archive(&archive).unwrap();
            lib.quarantine
                .replace_quarantined(&[alias.clone(), selected.clone()])
                .unwrap();
            lib.reload_fonts_into(&mut session).unwrap();
            if book_only {
                lib.remove_asset(
                    &mut session_with_project(),
                    &mut HashSet::new(),
                    "fonts",
                    &digest,
                    None,
                )
                .unwrap();
                lib.reload_fonts_into(&mut session).unwrap();
                assert_eq!(lib.list().quarantined_fonts, std::slice::from_ref(&alias));
            }
            let reviewed = lib.list_for_session(&session);
            assert_eq!(reviewed.quarantined_fonts.len(), 2);
            let revision = Some(reviewed.library_revision.as_str());
            let query = if book_only {
                alias.name.as_str()
            } else {
                &digest
            };
            let changed = if approve {
                lib.reenable_quarantined_font(&mut session, query, revision)
            } else {
                lib.remove_asset(&mut session, &mut HashSet::new(), "fonts", query, revision)
            };
            assert!(changed.unwrap().0);
            assert_eq!(
                lib.list_for_session(&session).quarantined_fonts,
                std::slice::from_ref(&alias)
            );
            assert_eq!(fs::read(root.join("fonts/Italic.ttf")).unwrap(), italic);
            assert_eq!(
                root.join("fonts").join(name).exists(),
                approve && !book_only
            );
            assert_eq!(
                session
                    .archive_font_key()
                    .iter()
                    .any(|(_, id)| id == &digest),
                approve
            );
            assert_eq!(session.quarantined_book_fonts()[0].digest, alias.digest);
            drop(lib);
            fs::remove_dir_all(&root).unwrap();
        }
    }
}

#[test]
fn only_a_quarantined_digest_can_purge_an_embedded_face() {
    let root =
        std::env::temp_dir().join(format!("quire-archive-quarantine-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let lib = AssetLibrary::with_system_fonts(root.clone(), Arc::new(FontRegistry::new()));
    let mut session = session_with_project();
    let name = "Book.ttf";
    let regular = BUNDLED_LIBERATION_SERIF[0];
    let digest = quire_core::typeset::font_bytes_digest(regular);
    lib.install_font_bytes(&mut session, name, regular.to_vec(), false)
        .unwrap();
    let archive = session.export_project_archive().unwrap();
    session.load_project_archive(&archive).unwrap();
    let key = vec![(name.to_string(), digest.clone())];
    let remove = |session: &mut QuireSession, query: &str| {
        lib.remove_asset(session, &mut HashSet::new(), "fonts", query, None)
            .unwrap()
            .0
    };
    assert!(!remove(&mut session, &digest));
    assert!(remove(&mut session, name));
    assert_eq!(session.archive_font_key(), key);
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = lib.begin_compile_guard(&session, Some(1), &[]);
        panic!("font crash");
    }));
    assert!(panic.is_err());
    assert_eq!(lib.list().quarantined_fonts[0].digest, digest);
    assert!(remove(&mut session, &digest));
    assert!(session.archive_font_key().is_empty());
    assert!(lib.list().quarantined_fonts.is_empty());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn removing_a_file_preserves_fallback_ink_only_in_books_that_use_it() {
    let root = std::env::temp_dir().join(format!("quire-open-books-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let lib = AssetLibrary::with_system_fonts(root.clone(), Arc::new(FontRegistry::new()));
    let mut editor = session_with_project();
    let file = "Café.ttf";
    let bytes = font_with_renamed_family(BUNDLED_LIBERATION_SERIF[0], "Library Fallback");
    lib.install_font_bytes(&mut editor, file, bytes, false)
        .unwrap();
    let mut reader = session_with_project();
    let mut idle = QuireSession::new();
    lib.load_fonts_into(&mut reader).unwrap();
    lib.load_fonts_into(&mut idle).unwrap();
    let expected = editor.archive_font_key();
    assert_eq!(expected.len(), 1);
    assert_eq!(reader.archive_font_key(), expected);

    let listing = lib.list();
    let (removed, revision) = lib
        .remove_asset(
            &mut editor,
            &mut HashSet::new(),
            "fonts",
            "CAFE\u{301}.TTF",
            Some(&listing.library_revision),
        )
        .unwrap();
    assert!(removed);
    for session in [&mut reader, &mut idle] {
        assert_eq!(lib.reload_fonts_into(session).unwrap(), revision);
    }
    assert!(lib.list().fonts.is_empty());
    assert!(idle.font_families().is_empty());
    for session in [&mut editor, &mut reader] {
        assert_eq!(session.archive_font_key(), expected);
        let mut fresh = QuireSession::new();
        fresh
            .load_project_archive(&session.export_project_archive().unwrap())
            .unwrap();
        assert_eq!(fresh.archive_font_key(), expected);
        session.close_project();
        assert!(session.font_families().is_empty());
    }
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_peer_purge_leaves_only_prior_book_copies_disabled_and_recoverable() {
    let root = std::env::temp_dir().join(format!("quire-archive-peers-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let new_library = || {
        AssetLibrary::with_config(
            root.clone(),
            Arc::new(FontRegistry::new()),
            default_quarantine_path(&root),
            1,
        )
    };
    let lib = new_library();
    let mut editor = session_with_project();
    let regular = BUNDLED_LIBERATION_SERIF[0];
    let digest = font_bytes_digest(regular);
    for name in ["Book.ttf", "Alias.ttf"] {
        lib.install_font_bytes(&mut editor, name, regular.to_vec(), false)
            .unwrap();
    }
    let archive = editor.export_project_archive().unwrap();
    editor.load_project_archive(&archive).unwrap();
    let key = editor.archive_font_key();
    let peer = new_library();
    let reader = |embedded| {
        let mut session = session_with_project();
        peer.load_fonts_into(&mut session).unwrap();
        if embedded {
            session.load_project_archive(&archive).unwrap();
        }
        session
    };
    let mut raw = reader(false);
    let mut seen = reader(true);
    let mut missed = reader(true);
    let mut stale = reader(false);
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = lib.begin_compile_guard(&editor, Some(1), &[]);
        panic!("font crash");
    }));
    assert!(panic.is_err());
    peer.sync_from_disk();
    peer.reload_fonts_into(&mut seen).unwrap();
    assert!(seen.font_families().is_empty());
    let observed = peer.list().library_revision;
    lib.remove_asset(&mut editor, &mut HashSet::new(), "fonts", &digest, None)
        .unwrap();
    assert!(lib.list().fonts.is_empty());
    assert!(lib.list().quarantined_fonts.is_empty());
    assert!(editor.archive_font_key().is_empty());
    peer.sync_from_disk();
    peer.reload_fonts_into(&mut raw).unwrap();
    assert!(raw.archive_font_key().is_empty());
    assert!(raw.font_families().is_empty());
    for reader in [&mut seen, &mut missed] {
        peer.reload_fonts_into(reader).unwrap();
        assert!(reader.font_families().is_empty());
        assert_eq!(reader.archive_font_key(), key);
        assert_eq!(
            peer.list_for_session(reader).quarantined_fonts[0].digest,
            digest
        );
    }
    // A one-entry journal drops even the purge on the next unrelated edit.
    let replacement = BUNDLED_LIBERATION_SERIF[1];
    lib.install_font_bytes(&mut editor, "Other.ttf", replacement.to_vec(), false)
        .unwrap();
    peer.sync_from_disk();
    let version = stale.state_version();
    assert_eq!(
        peer.reload_fonts_into(&mut stale),
        Err(HostOpError::AssetLibraryChanged)
    );
    assert_eq!(stale.state_version(), version);
    assert_eq!(stale.archive_font_key(), key);
    for reader in [&mut seen, &mut missed] {
        peer.reload_fonts_into(reader).unwrap();
        assert_eq!(reader.quarantined_book_fonts()[0].digest, digest);
    }
    assert_eq!(
        peer.reenable_quarantined_font(&mut seen, &digest, Some(&observed)),
        Err(HostOpError::AssetLibraryChanged)
    );
    let revision = peer.list_for_session(&seen).library_revision;
    assert!(
        peer.reenable_quarantined_font(&mut seen, &digest, Some(&revision))
            .unwrap()
            .0
    );
    peer.reload_fonts_into(&mut missed).unwrap();
    for reader in [&seen, &missed] {
        assert!(reader.quarantined_book_fonts().is_empty());
        assert!(
            reader
                .archive_font_key()
                .iter()
                .any(|(_, hash)| *hash == digest)
        );
    }
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_quarantined_digest_owns_all_identical_files_but_not_a_replacement() {
    let root = std::env::temp_dir().join(format!("quire-quarantine-files-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let lib = AssetLibrary::with_system_fonts(root.clone(), Arc::new(FontRegistry::new()));
    let mut session = session_with_project();
    let regular = BUNDLED_LIBERATION_SERIF[0];
    let other = BUNDLED_LIBERATION_SERIF[1];
    let digest = font_bytes_digest(regular);
    for name in ["Book.ttf", "Alias.ttf", "Copy.ttf"] {
        lib.install_font_bytes(&mut session, name, regular.to_vec(), false)
            .unwrap();
    }
    let archive = session.export_project_archive().unwrap();
    session.load_project_archive(&archive).unwrap();
    lib.quarantine
        .replace_quarantined(&[QuarantinedFontEntry {
            name: "Book.ttf".into(),
            digest: digest.clone(),
            is_system_font: false,
        }])
        .unwrap();
    lib.install_font_bytes(&mut session, "Book.ttf", other.to_vec(), true)
        .unwrap();
    assert_eq!(lib.list().quarantined_fonts[0].digest, digest);
    assert!(lib.list().font_families["Alias.ttf"].is_empty());
    let remove = |s: &mut QuireSession, query: &str| {
        let revision = lib.list_for_session(s).library_revision;
        assert!(
            lib.remove_asset(s, &mut HashSet::new(), "fonts", query, Some(&revision))
                .unwrap()
                .0
        );
    };
    remove(&mut session, "Alias.ttf");
    assert_eq!(lib.list().fonts, ["Book.ttf", "Copy.ttf"]);
    assert_eq!(session.quarantined_book_fonts()[0].digest, digest);
    let mut peer = session_with_project();
    lib.load_fonts_into(&mut peer).unwrap();
    peer.load_project_archive(&archive).unwrap();
    assert_eq!(peer.quarantined_book_fonts()[0].digest, digest);
    remove(&mut session, &digest.to_ascii_uppercase());
    assert_eq!(lib.list().fonts, ["Book.ttf"]);
    assert_eq!(fs::read(root.join("fonts/Book.ttf")).unwrap(), other);
    assert!(session.quarantined_book_fonts().is_empty());
    // Deliberate reinstallation after a complete purge is a new admission.
    // It cannot approve a disabled copy already owned by another book.
    let mut fresh = QuireSession::new();
    lib.load_fonts_into(&mut fresh).unwrap();
    let (_, count, _) = lib
        .install_font_bytes(&mut fresh, "New.ttf", regular.to_vec(), false)
        .unwrap();
    assert!(count > 0);
    assert!(lib.list().quarantined_fonts.is_empty());
    assert!(!lib.list().font_families["New.ttf"].is_empty());
    lib.reload_fonts_into(&mut peer).unwrap();
    assert_eq!(peer.quarantined_book_fonts()[0].digest, digest);
    assert!(
        lib.reenable_quarantined_font(&mut peer, &digest, None)
            .unwrap()
            .0
    );
    assert!(peer.quarantined_book_fonts().is_empty());
    let _ = fs::remove_dir_all(root);
}

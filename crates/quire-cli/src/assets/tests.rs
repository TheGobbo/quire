use super::system_fonts::BUNDLED_LIBERATION_SERIF;
use super::*;
use quire_core::archive::export_project_archive;
use quire_core::model::{AssetId, AssetStore, LiteraryNode, NodeId, NodeKind, Project, Work};

fn session_with_project() -> QuireSession {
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
    )
    .unwrap();
    assert!(
        lib.remove_asset(&mut s1, &mut s1_ids, "initials", "init-a")
            .unwrap()
            .0
    );
    assert!(
        !lib.remove_asset(&mut s1, &mut s1_ids, "initials", "init-a")
            .unwrap()
            .0
    );

    let synced_rev = lib.sync_craft_assets_into(&mut s2, &mut s2_ids, rev_s2);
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
    let lib = AssetLibrary::with_config(tmp.clone(), Arc::new(FontRegistry::new()), 2);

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
    lib.remove_asset(&mut s1, &mut s1_ids, "ornaments", "to-delete")
        .unwrap();
    lib.install_craft_asset_bytes(
        &mut s1,
        &mut s1_ids,
        "ornaments",
        "shared-id",
        "s.svg",
        svg_lib.to_vec(),
        false,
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
    )
    .unwrap();

    let synced = lib.sync_craft_assets_into(&mut s2, &mut s2_ids, rev_s2);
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

    // Bare `.ttf` is rejected cleanly.
    assert!(
        lib.install_font_bytes(&mut session, ".ttf", font_bytes.clone(), false)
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
        lib.remove_asset(&mut session, &mut dummy_ids, "fonts", &stored_fname)
            .unwrap()
            .0
    );
    assert!(
        lib.remove_asset(&mut session, &mut dummy_ids, "fonts", "dup.ttf")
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
                    false,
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
    let safe_con = normalize_font_filename("CON.ttf", font_bytes).expect("CON.ttf sanitized");
    assert_eq!(safe_con, "file_CON.ttf");
    assert!(
        normalize_font_filename("-CON.ttf", font_bytes).is_err(),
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
        .remove_asset(&mut s, &mut library_ids, "ornaments", "embedded-orn")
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
    )
    .unwrap();
    let (wrong_cat_removed, _) = lib
        .remove_asset(&mut s, &mut library_ids, "initials", "fleuron")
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
        .install_font_upload(&mut session, "Pack.zip", pack_zip.clone(), false)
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
        .install_font_upload(&mut session, "Pack.zip", pack_zip.clone(), false)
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
        .install_font_upload(&mut session, "Partial.zip", partial_zip, false)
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
        .install_font_upload(&mut session, "Pack.zip", pack_zip.clone(), true)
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
        lib.remove_asset(&mut session, &mut dummy_ids, "fonts", "mystery-font.ttf")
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
        )
        .expect_err("case/NFD variant across categories must fail");
    assert!(
        matches!(cross_cat_err, HostOpError::InvalidInput(_)),
        "{cross_cat_err:?}"
    );

    // Overwriting with a new case variant replaces cleanly without leaving duplicate files or
    // deleting the newly written file, AND sibling sessions drop the superseded case ID (M2).
    let mut sibling = session_with_project();
    let mut sibling_ids = HashSet::new();
    let rev1 = lib.sync_craft_assets_into(&mut sibling, &mut sibling_ids, 0);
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
    )
    .expect("overwrite case variant cleanly");
    assert_eq!(lib.list().ornaments, vec!["Caf\u{00E9}"]);
    let rev2 = lib.sync_craft_assets_into(&mut sibling, &mut sibling_ids, rev1);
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
    lib.remove_asset(&mut session, &mut lib_ids, "ornaments", "Caf\u{00E9}")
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

    // Fonts fold case + NFC collisions, name the stored file on conflict, and remove symmetrically (L5).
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
    let (removed, _) = lib
        .remove_asset(&mut session, &mut lib_ids, "fonts", "cafe\u{0301}.ttf")
        .expect("case-folded font removal");
    assert!(removed, "font removal must fold case + NFC symmetrically");
    assert!(lib.list().fonts.is_empty());

    // ThemeCssStore::delete maps non-regular files to InvalidInput, matching write (L6).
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
        .install_font_upload(&mut session, "x.ttc", bomb, false)
        .expect_err("12-byte numFonts=0xFFFFFFFF .ttc must fail with InvalidInput");
    assert!(
        matches!(err, HostOpError::InvalidInput(_)),
        "expected InvalidInput for TTC bomb, got {err:?}"
    );
    assert!(session.has_project());
    assert!(lib.list().fonts.is_empty());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn remove_referenced_library_ornament_keeps_open_and_sibling_books_compilable_and_saveable() {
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

    // Sibling session also loads and references `fleuron`.
    let mut s2 = session_with_project();
    let _ = lib.load_fonts_into(&mut s2);
    let mut s2_ids = HashSet::new();
    let (_, rev_s2) = lib.load_craft_assets_into(&mut s2, &mut s2_ids);
    assert_eq!(rev_s2, rev1);
    s2.set_typography(
        1,
        TypographyPatch {
            chapter_heading_ornament_asset: Some(Some(AssetId("fleuron".into()))),
            ..Default::default()
        },
    )
    .unwrap();

    // Removing from host library deletes disk copy but keeps both open sessions valid.
    let (removed, _) = lib
        .remove_asset(&mut s1, &mut s1_ids, "ornaments", "fleuron")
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

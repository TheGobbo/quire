use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::files::FileStore;
use crate::mcp::io::slug_download_name;
use crate::mcp::schema::tool_definitions;
use crate::mcp::validate::sanitize_serde_error;
use crate::mcp::{HttpContext, McpServer, McpToolError, McpTransport};

use super::schema::minimal_valid_value;
use super::temp_mcp_host;

#[test]
fn download_names_retain_both_ends_and_the_export_suffix_at_the_unicode_limit() {
    assert_eq!(
        slug_download_name(
            "Atlas des îles du golfe / édition spéciale / annexe Est",
            "project.quire"
        ),
        "atlas-des-îles-du-golfe-ion-spéciale-annexe-est-project.quire"
    );
    assert_eq!(
        slug_download_name(
            "12345678901234567890123 // cropped // 1234567890123456789012",
            "vol2-reading.pdf"
        ),
        "12345678901234567890123-1234567890123456789012-vol2-reading.pdf"
    );
    for suffix in ["project.quire", "vol1-reading.pdf", "vol3-signatures.zip"] {
        for ascii in 0..=49 {
            for wide in [1, 23, 48, 120] {
                let title = format!("{}{}", "A".repeat(ascii), "𐐀".repeat(wide));
                let normalized = title.to_lowercase();
                let name = slug_download_name(&title, suffix);
                let stem = name.strip_suffix(&format!("-{suffix}")).unwrap();
                if ascii + wide <= 48 {
                    assert_eq!(stem, normalized);
                } else {
                    let (head, tail) = stem.split_once('-').unwrap();
                    assert_eq!(stem.chars().count(), 48);
                    assert_eq!(head.chars().count(), tail.chars().count() + 1);
                    assert!(normalized.starts_with(head) && normalized.ends_with(tail));
                }
            }
        }
    }
}

#[test]
fn mcp_strict_arg_validation_batch_rejection_and_http_path_guards() {
    let (tmp, host) = temp_mcp_host("strict-args");
    let mut srv = McpServer::with_host(host, false);

    // JSON-RPC batch arrays return explicit -32600 error rather than silent None.
    let batch = srv
        .handle_message(r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#, None)
        .expect("batch must return error response");
    assert_eq!(batch["error"]["code"], -32600);

    // Wrong type on top-level volume_id ("1" or -1) is strictly rejected with invalid_input code.
    let bad_type = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_volume_settings","arguments":{"volume_id":"1"}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(bad_type["result"]["isError"], true);
    let bad_type_msg = bad_type["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        bad_type_msg.contains("volume_id") && bad_type_msg.contains("expected integer"),
        "expected field-qualified type error, got: {bad_type_msg}"
    );
    assert_eq!(
        bad_type["result"]["_meta"]["quire_error"]["code"],
        "invalid_input"
    );

    let neg_id = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_volume_settings","arguments":{"volume_id":-1}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(neg_id["result"]["isError"], true);

    // Unknown top-level argument is strictly rejected with invalid_input code.
    let unknown = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"inspect_structure","arguments":{"bogus_flag":true}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(unknown["result"]["isError"], true);
    assert!(
        unknown["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("bogus_flag")
    );
    assert_eq!(
        unknown["result"]["_meta"]["quire_error"]["code"],
        "invalid_input"
    );

    // Over HTTP, host filesystem paths are refused BEFORE doing any work.
    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-test".into(),
        files,
        skip_file_output: false,
    };
    let import_path = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"import_source","arguments":{"path":"/etc/passwd"}}}"#,
            Some(&http_ctx),
        )
        .unwrap();
    assert_eq!(import_path["result"]["isError"], true);
    assert!(
        import_path["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("disabled over HTTP")
    );

    let compile_path = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"compile_book","arguments":{"output_path":"/tmp/x.pdf"}}}"#,
            Some(&http_ctx),
        )
        .unwrap();
    assert_eq!(compile_path["result"]["isError"], true);
    assert!(
        compile_path["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("disabled over HTTP")
    );

    let replace_img_path = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":601,"method":"tools/call","params":{"name":"replace_book_asset","arguments":{"asset_id":"OEBPS/fig-1.png","path":"/etc/passwd"}}}"#,
            Some(&http_ctx),
        )
        .unwrap();
    assert_eq!(replace_img_path["result"]["isError"], true);
    assert!(
        replace_img_path["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("disabled over HTTP")
    );

    let export_zip_path = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":602,"method":"tools/call","params":{"name":"export_book_assets_zip","arguments":{"output_path":"/tmp/out.zip"}}}"#,
            Some(&http_ctx),
        )
        .unwrap();
    assert_eq!(export_zip_path["result"]["isError"], true);
    assert!(
        export_zip_path["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("disabled over HTTP")
    );

    // Explicit `null` on non-nullable defaulted args (like `dry_run: null`) is strictly rejected.
    let null_bool = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"nudge_trailing_pages","arguments":{"volume_id":1,"dry_run":null}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(null_bool["result"]["isError"], true);
    assert!(
        null_bool["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("boolean")
    );

    // `redo` returns a clean structured tool error when no project is loaded.
    let empty_redo = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"redo","arguments":{}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(empty_redo["result"]["isError"], true);
    assert_eq!(
        empty_redo["result"]["_meta"]["quire_error"]["code"],
        "no_project"
    );

    // Bookshelf tools validate their required fields.
    let bad_shelf = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"open_from_bookshelf","arguments":{}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(bad_shelf["result"]["isError"], true);

    // volume_id 0 is rejected as < 1 with structured error code `invalid_input`.
    let vol0 = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"get_volume_settings","arguments":{"volume_id":0}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(vol0["result"]["isError"], true);
    let vol0_msg = vol0["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        vol0_msg.contains("volume_id") && vol0_msg.contains("at least 1"),
        "expected field-qualified range error, got: {vol0_msg}"
    );
    assert_eq!(
        vol0["result"]["_meta"]["quire_error"]["code"],
        "invalid_input"
    );

    let empty_b64 = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"import_source","arguments":{"base64_data":""}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(empty_b64["result"]["isError"], true);
    assert!(
        empty_b64["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("base64_data must not be empty")
    );

    let data_uri_b64 = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"import_source","arguments":{"base64_data":"data:application/epub+zip;base64,UEs="}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(data_uri_b64["result"]["isError"], true);
    assert!(
        data_uri_b64["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("URI prefix")
    );

    // Slug helper preserves Unicode letters/digits matching Browser WASM `slugFile`.
    assert_eq!(
        slug_download_name("Lord of the Mysteries: Vol. 1!", "imposed-a4.pdf"),
        "lord-of-the-mysteries-vol-1-imposed-a4.pdf"
    );
    assert_eq!(
        slug_download_name("كتاب التجليد", "manuscript.epub"),
        "كتاب-التجليد-manuscript.epub"
    );
    assert_eq!(
        slug_download_name("製本の物語", "manuscript.epub"),
        "製本の物語-manuscript.epub"
    );
    assert_eq!(
        slug_download_name("Café Résumé", "manuscript.md"),
        "café-résumé-manuscript.md"
    );
    assert_eq!(
        slug_download_name("CON", "manuscript.epub"),
        "file-con-manuscript.epub"
    );
    assert_eq!(
        slug_download_name(
            "Book\u{202E}fdp\u{2066}\u{2028}\u{200F}\u{061C}",
            "manuscript\u{202E}.epub"
        ),
        "bookfdp-manuscript.epub"
    );

    // Missing or non-object `params` on `tools/call` returns JSON-RPC -32602.
    let bad_params = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":[]}"#,
            None,
        )
        .unwrap();
    assert_eq!(bad_params["error"]["code"], -32602);
    let missing_params = srv
        .handle_message(r#"{"jsonrpc":"2.0","id":14,"method":"tools/call"}"#, None)
        .unwrap();
    assert_eq!(missing_params["error"]["code"], -32602);

    // Each split tool owns one field set: explicit splits take `splits`, never `node_ids`.
    let missing_splits = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"set_explicit_splits","arguments":{}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(missing_splits["result"]["isError"], true);
    let missing_splits_msg = missing_splits["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(
        missing_splits_msg.contains("missing required argument 'splits'"),
        "expected missing splits error, got: {missing_splits_msg}"
    );

    let stray_node_ids = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":150,"method":"tools/call","params":{"name":"set_explicit_splits","arguments":{"splits":[],"node_ids":[1,2]}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(stray_node_ids["result"]["isError"], true);
    assert!(
        stray_node_ids["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("unknown argument 'node_ids'")
    );

    // `register_font` has no category; fonts are its only category.
    let bad_cat = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"register_font","arguments":{"category":"ornaments","base64_data":"AAAA"}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(bad_cat["result"]["isError"], true);
    assert!(
        bad_cat["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("unknown argument 'category'")
    );

    // `set_session_limits` patches: absent leaves a field, `null` resets the page limit to the
    // profile default, `0` lifts it, and an empty call only reports. Same over stdio and HTTP.
    let mem = srv
        .dispatch_tool(
            "set_session_limits",
            &json!({ "memory_profile": "low_memory" }),
            None,
        )
        .expect("set memory profile");
    assert_eq!(mem["memory_profile"], "low_memory");
    assert!(mem["max_compile_pages"].is_null());
    let default_pages = mem["effective_max_pages"]
        .as_u64()
        .expect("profile page limit");

    let lim = srv
        .dispatch_tool(
            "set_session_limits",
            &json!({ "max_compile_pages": 1200 }),
            Some(&http_ctx),
        )
        .expect("set compile limit over HTTP");
    assert_eq!(lim["memory_profile"], "low_memory");
    assert_eq!(lim["max_compile_pages"], 1200);
    assert_eq!(lim["effective_max_pages"], 1200);

    let report = srv
        .dispatch_tool("set_session_limits", &json!({}), None)
        .expect("report limits");
    assert_eq!(report, lim);

    let lifted = srv
        .dispatch_tool(
            "set_session_limits",
            &json!({ "max_compile_pages": 0 }),
            None,
        )
        .expect("lift compile limit");
    assert_eq!(lifted["max_compile_pages"], 0);
    assert!(lifted["effective_max_pages"].is_null());
    assert!(lifted["effective_max_words"].is_null());

    let reset = srv
        .dispatch_tool(
            "set_session_limits",
            &json!({ "max_compile_pages": null }),
            None,
        )
        .expect("reset compile limit");
    assert!(reset["max_compile_pages"].is_null());
    assert_eq!(reset["effective_max_pages"], default_pages);
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_rejects_positional_arrays_and_reports_clean_field_path_errors() {
    let (tmp, host) = temp_mcp_host("error-hygiene");
    let mut srv = McpServer::with_host(host, false);

    let assert_clean_error = |err: &McpToolError, must_contain: &[&str]| {
        assert_eq!(
            err.structured.code,
            quire_core::error::ErrorCode::InvalidInput.as_str(),
            "expected invalid_input code, got: {err:?}"
        );
        let msg = &err.structured.message;
        for pat in must_contain {
            assert!(
                msg.contains(pat),
                "expected error to contain {pat:?}, got: {msg}"
            );
        }
        for forbidden in [
            "usize",
            "u32",
            "u8",
            "f64",
            "expected struct",
            "elements",
            "00000000000000000000",
        ] {
            assert!(
                !msg.contains(forbidden),
                "error leaked Rust/serde internal {forbidden:?}: {msg}"
            );
        }
        assert!(
            msg.len() <= 140,
            "error message unexpectedly long ({} bytes): {msg}",
            msg.len()
        );
    };

    // 1. Positional JSON arrays are strictly rejected for ALL object patch/config structs.
    let array_cases: &[(&str, Value, &str)] = &[
        (
            "configure_image",
            json!({ "asset_id": "img-1", "spec": ["inline", true, 1.0, 0.0, 85.0, true, null] }),
            "spec",
        ),
        (
            "set_typography",
            json!({ "volume_id": 1, "patch": [148.0, 210.0] }),
            "patch",
        ),
        (
            "set_imposition",
            json!({ "volume_id": 1, "patch": [297.0, 210.0] }),
            "patch",
        ),
        (
            "set_typography",
            json!({ "volume_id": 1, "patch": { "toc": [true, "Contents", "classic", 1] } }),
            "patch.toc",
        ),
        (
            "set_typography",
            json!({ "volume_id": 1, "patch": { "drop_cap": ["none"] } }),
            "patch.drop_cap",
        ),
        (
            "set_typography",
            json!({ "volume_id": 1, "patch": { "chapter_overrides": { "1": [0.0, 0.0, null] } } }),
            "patch.chapter_overrides.1",
        ),
        (
            "set_imposition",
            json!({ "volume_id": 1, "patch": { "sewing_marks": ["none", 5, 15.0, 0.0, "crosshair"] } }),
            "patch.sewing_marks",
        ),
        (
            "smart_typography",
            json!({ "samples": [null, 0, 20] }),
            "samples",
        ),
        (
            "set_explicit_splits",
            json!({ "splits": [["Book 1", null, null, [1], null, null]] }),
            "splits[0]",
        ),
        (
            "set_explicit_splits",
            json!({ "splits": [{ "title": "Book 1", "node_ids": [1], "toc": [true, "Contents", "classic", 1] }] }),
            "splits[0].toc",
        ),
    ];
    for (tool, args, expected_path) in array_cases {
        let err = srv.dispatch_tool(tool, args, None).expect_err(&format!(
            "{tool} must reject positional array at {expected_path}"
        ));
        assert_clean_error(&err, &[expected_path, "expected object", "got array"]);
    }

    // Non-object top-level arguments are rejected cleanly.
    let top_arr = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":200,"method":"tools/call","params":{"name":"get_volume_settings","arguments":[1]}}"#,
            None,
        )
        .unwrap();
    assert_eq!(top_arr["result"]["isError"], true);
    assert_eq!(
        top_arr["result"]["content"][0]["text"],
        "arguments must be a JSON object"
    );

    // 2. Type, shape, missing, unknown, enum, and extreme-float errors carry exact field paths.
    let err = srv
        .dispatch_tool("get_volume_settings", &json!({ "volume_id": 1.5 }), None)
        .unwrap_err();
    assert_clean_error(&err, &["volume_id", "expected integer", "1.5"]);

    let err = srv
        .dispatch_tool("set_explicit_splits", &json!({}), None)
        .unwrap_err();
    assert_clean_error(&err, &["missing required argument 'splits'"]);

    let err = srv
        .dispatch_tool(
            "set_explicit_splits",
            &json!({ "splits": [{ "title": 42, "node_ids": [1] }] }),
            None,
        )
        .unwrap_err();
    assert_clean_error(&err, &["splits[0].title", "expected string", "got integer"]);

    let err = srv
        .dispatch_tool(
            "set_explicit_splits",
            &json!({ "splits": [{ "title": "Book 1" }] }),
            None,
        )
        .unwrap_err();
    assert_clean_error(&err, &["missing required argument 'splits[0].node_ids'"]);

    let err = srv
        .dispatch_tool(
            "set_typography",
            &json!({ "patch": { "trim_width_mm": 1e308 } }),
            None,
        )
        .unwrap_err();
    assert_clean_error(&err, &["patch.trim_width_mm", "50", "500", "1e308"]);

    let err = srv
        .dispatch_tool(
            "configure_image",
            &json!({ "asset_id": "img-1", "spec": { "width_percent": 1e308 } }),
            None,
        )
        .unwrap_err();
    assert_clean_error(&err, &["spec.width_percent", "5", "100", "1e308"]);

    let err = srv
        .dispatch_tool(
            "set_typography",
            &json!({ "patch": { "trim_width_mm": "wide" } }),
            None,
        )
        .unwrap_err();
    assert_clean_error(
        &err,
        &["patch.trim_width_mm", "expected number", "got string"],
    );

    let err = srv
        .dispatch_tool(
            "set_typography",
            &json!({ "patch": { "bogus": true } }),
            None,
        )
        .unwrap_err();
    assert_clean_error(&err, &["unknown argument 'patch.bogus'"]);

    let err = srv
        .dispatch_tool("discard_staged", &json!({ "kind": "purge" }), None)
        .unwrap_err();
    assert_clean_error(
        &err,
        &["kind", "\"manuscript\"", "\"asset_batch\"", "\"purge\""],
    );

    // Tagged union (`DropCapStyle`) variant-specific validation preserves paths.
    let err = srv
        .dispatch_tool(
            "set_typography",
            &json!({ "patch": { "drop_cap": {} } }),
            None,
        )
        .unwrap_err();
    assert_clean_error(&err, &["missing required argument 'patch.drop_cap.mode'"]);

    let err = srv
        .dispatch_tool(
            "set_typography",
            &json!({ "patch": { "drop_cap": { "mode": "none", "lines": 3 } } }),
            None,
        )
        .unwrap_err();
    assert_clean_error(&err, &["unknown argument 'patch.drop_cap.lines'"]);

    let err = srv
        .dispatch_tool(
            "set_typography",
            &json!({ "patch": { "drop_cap": { "mode": "woodcut_images" } } }),
            None,
        )
        .unwrap_err();
    assert_clean_error(
        &err,
        &["missing required argument 'patch.drop_cap.assets_by_letter'"],
    );

    let err = srv
        .dispatch_tool(
            "set_typography",
            &json!({ "patch": { "drop_cap": { "mode": "woodcut_images", "assets_by_letter": { "AB": "init-a" } } } }),
            None,
        )
        .unwrap_err();
    assert_clean_error(
        &err,
        &["patch.drop_cap.assets_by_letter.AB", "single character"],
    );

    // Invalid `NodeId` map key and overflowing u32 integer report clean paths without Rust types.
    let err = srv
        .dispatch_tool(
            "set_typography",
            &json!({ "patch": { "chapter_overrides": { "not_an_id": { "leading_delta_pt": -0.2 } } } }),
            None,
        )
        .unwrap_err();
    assert_clean_error(
        &err,
        &["patch.chapter_overrides.not_an_id", "non-negative integer"],
    );

    let err = srv
        .dispatch_tool(
            "get_volume_settings",
            &json!({ "volume_id": 5_000_000_000_u64 }),
            None,
        )
        .unwrap_err();
    assert_clean_error(&err, &["volume_id", "5000000000"]);

    // Fallback sanitizer defense-in-depth strips raw serde internals and 300-digit floats.
    let huge = format!("{:.1}", 1e308_f64);
    let sanitized = sanitize_serde_error(&format!(
        "invalid type: floating point {huge}, expected struct ImageSpecPatch with 7 elements or usize or internally tagged enum DropCapStyle or newtype struct NodeId"
    ));
    assert!(sanitized.contains("1e308"), "got: {sanitized}");
    assert!(sanitized.contains("expected object"), "got: {sanitized}");
    assert!(sanitized.contains("integer"), "got: {sanitized}");
    assert!(!sanitized.contains("ImageSpecPatch"), "got: {sanitized}");
    assert!(!sanitized.contains("DropCapStyle"), "got: {sanitized}");
    assert!(!sanitized.contains("NodeId"), "got: {sanitized}");
    assert!(!sanitized.contains("usize"), "got: {sanitized}");
    assert!(!sanitized.contains("000000000000"), "got: {sanitized}");

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn schema_range_rejections_carry_the_same_typed_range_as_core_validation() {
    let (tmp, host) = temp_mcp_host("schema-range");
    let mut srv = McpServer::with_host(host, false);

    let resp = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"set_imposition","arguments":{"patch":{"sheet_width_mm":50}}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(resp["result"]["isError"], true);
    let wire = &resp["result"]["_meta"]["quire_error"];
    assert_eq!(wire["code"], "invalid_input");
    assert_eq!(wire["reason"], "invalid_settings");

    let core = quire_core::model::ImpositionSpec {
        sheet_width_mm: 50.0,
        sheet_margin_mm: 0.0,
        ..Default::default()
    }
    .validate()
    .expect_err("core rejects the same value");
    let quire_core::error::SpecError::Range(core_range) = core else {
        panic!("core must report a typed range, got {core:?}");
    };
    assert_eq!(wire["range"]["field"], "patch.sheet_width_mm");
    assert!(
        wire["range"]["field"]
            .as_str()
            .unwrap()
            .ends_with(&core_range.field)
    );
    assert_eq!(wire["range"]["min"], core_range.min);
    assert_eq!(wire["range"]["max"], core_range.max);
    assert_eq!(wire["range"]["got"], 50.0);

    // An integer above its format's width is a range from the schema minimum to the format max.
    let wide = srv
        .dispatch_tool(
            "get_volume_settings",
            &json!({ "volume_id": 5_000_000_000_u64 }),
            None,
        )
        .unwrap_err();
    let range = wide
        .structured
        .range
        .expect("format overflow carries a typed range");
    assert_eq!(range.field, "volume_id");
    assert_eq!(range.min, 1.0);
    assert_eq!(range.max, f64::from(u32::MAX));
    assert_eq!(range.got, 5e9);

    // One-sided bounds have no typed range and keep the plain message.
    let vol0 = srv
        .dispatch_tool("get_volume_settings", &json!({ "volume_id": 0 }), None)
        .unwrap_err();
    assert!(vol0.structured.range.is_none());

    let _ = fs::remove_dir_all(&tmp);
}

/// Values that put one integer of `schema` just below its advertised minimum and are valid
/// otherwise, as (path, minimum, value). An object with a choice among its required fields gives
/// one value for each choice, because a tagged object takes some fields under one tag only.
fn values_below_a_minimum(schema: &Value) -> Vec<(String, i64, Value)> {
    let is = |ty: &str| match &schema["type"] {
        Value::Array(types) => types.iter().any(|t| t == ty),
        one => one == ty,
    };
    if is("integer") {
        let min = schema["minimum"]
            .as_i64()
            .unwrap_or_else(|| panic!("an advertised integer states no minimum: {schema}"));
        return vec![(String::new(), min, json!(min - 1))];
    }
    if is("array") {
        return values_below_a_minimum(&schema["items"])
            .into_iter()
            .map(|(path, min, item)| (format!("[0]{path}"), min, json!([item])))
            .collect();
    }

    let empty = Map::new();
    let props = schema["properties"].as_object().unwrap_or(&empty);
    let mut objects = vec![Map::new()];
    for key in schema["required"].as_array().into_iter().flatten() {
        let key = key.as_str().unwrap();
        let choices = match props[key]["enum"].as_array() {
            Some(choices) => choices.clone(),
            None => vec![minimal_valid_value(&props[key])],
        };
        objects = objects
            .iter()
            .flat_map(|object| {
                choices.iter().map(|choice| {
                    let mut object = object.clone();
                    object.insert(key.into(), choice.clone());
                    object
                })
            })
            .collect();
    }
    // `1` is a valid key in the maps by node and by letter.
    let map_values = schema.get("additionalProperties").map(|v| ("1", v));
    let mut values = Vec::new();
    for (key, member) in props.iter().map(|(k, v)| (k.as_str(), v)).chain(map_values) {
        for (path, min, value) in values_below_a_minimum(member) {
            for object in &objects {
                let mut object = object.clone();
                object.insert(key.into(), value.clone());
                values.push((format!(".{key}{path}"), min, Value::Object(object)));
            }
        }
    }
    values
}

#[test]
fn a_call_is_held_to_the_minimum_that_each_integer_advertises() {
    let (tmp, host) = temp_mcp_host("integer-minimum");
    let mut srv = McpServer::with_host(host, false);
    let files = Arc::new(FileStore::new().unwrap());
    let http = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-test".into(),
        files: files.clone(),
        skip_file_output: false,
    };

    for (transport, ctx) in [
        (McpTransport::Stdio, None),
        (McpTransport::Http, Some(&http)),
    ] {
        // Whether some call was refused for the integer at (tool, path).
        let mut refused = BTreeMap::new();
        for tool in tool_definitions(transport).as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            for (path, min, args) in values_below_a_minimum(&tool["inputSchema"]) {
                let path = path.trim_start_matches('.').to_string();
                let err = srv.dispatch_tool(name, &args, ctx).expect_err(&path);
                assert_eq!(err.structured.code, "invalid_input", "{name} {args}");
                let states_minimum = match &err.structured.range {
                    Some(range) => range.field == path && range.min == min as f64,
                    None => {
                        err.structured.message
                            == format!(
                                "invalid argument '{path}': must be at least {min} (got {})",
                                min - 1
                            )
                    }
                };
                *refused.entry((name, path)).or_insert(false) |= states_minimum;
            }
        }
        assert!(refused.contains_key(&("read_chapter", "node_id".to_string())));
        assert!(refused.contains_key(&(
            "set_typography",
            "patch.added_pages[0].position.node_id".to_string()
        )));
        let accepted: Vec<_> = refused.iter().filter(|(_, refused)| !**refused).collect();
        assert!(accepted.is_empty(), "{transport:?}: {accepted:?}");
    }

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

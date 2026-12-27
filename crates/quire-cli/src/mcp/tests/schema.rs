use std::fs;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::files::FileStore;
use crate::mcp::schema::tool_definitions;
use crate::mcp::{HttpContext, McpServer, McpTransport};

use super::temp_mcp_host;

const EXPECTED_TOOL_COUNT: usize = 59;

fn assert_clean_mcp_schema(val: &Value, path: &str) {
    match val {
        Value::Object(map) => {
            for forbidden in [
                "$ref",
                "$schema",
                "definitions",
                "const",
                "oneOf",
                "anyOf",
                "patternProperties",
            ] {
                assert!(
                    !map.contains_key(forbidden),
                    "unexpected '{forbidden}' keyword in MCP schema at {path}: {val}"
                );
            }
            for (k, v) in map {
                assert_clean_mcp_schema(v, &format!("{path}.{k}"));
            }
        }
        Value::Array(arr) => {
            for (idx, item) in arr.iter().enumerate() {
                assert_clean_mcp_schema(item, &format!("{path}[{idx}]"));
            }
        }
        _ => {}
    }
}

fn prop_allows_null(schema: &Value) -> bool {
    schema
        .get("type")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(|t| t == "null"))
}

/// Smallest value the advertised property schema accepts, so a probe call clears every
/// required-field check and reaches the checks under test.
pub(super) fn minimal_valid_value(schema: &Value) -> Value {
    if let Some(first) = schema["enum"]
        .as_array()
        .and_then(|vals| vals.iter().find(|v| !v.is_null()))
    {
        return first.clone();
    }
    let ty = match &schema["type"] {
        Value::String(t) => t.as_str(),
        Value::Array(types) => types
            .iter()
            .filter_map(Value::as_str)
            .find(|t| *t != "null")
            .unwrap_or("null"),
        _ => "object",
    };
    match ty {
        "string" => json!("x"),
        "integer" | "number" => schema.get("minimum").cloned().unwrap_or(json!(1)),
        "boolean" => json!(false),
        "array" => Value::Array(
            (0..schema["minItems"].as_u64().unwrap_or_default())
                .map(|_| minimal_valid_value(&schema["items"]))
                .collect(),
        ),
        _ => json!({}),
    }
}

#[test]
fn mcp_live_schemars_tool_definitions_are_flat_wired_and_accept_advertised_nulls() {
    let (tmp, host) = temp_mcp_host("schema");
    let mut srv = McpServer::with_host(host, false);

    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-test".into(),
        files: files.clone(),
        skip_file_output: false,
    };

    for ctx in [None, Some(&http_ctx)] {
        let resp = srv
            .handle_message(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#, ctx)
            .expect("tools/list response");
        let tools = resp["result"]["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), EXPECTED_TOOL_COUNT);

        for tool in tools {
            let name = tool["name"].as_str().expect("tool name");
            let schema = &tool["inputSchema"];
            assert_eq!(
                schema["type"], "object",
                "tool '{name}' top-level inputSchema must have type=object: {schema}"
            );
            assert_eq!(
                schema["additionalProperties"],
                Value::Bool(false),
                "tool '{name}' top-level inputSchema must pin additionalProperties=false"
            );
            assert!(
                schema.get("description").is_none(),
                "tool '{name}' root inputSchema must not leak a struct description: {schema}"
            );
            let props = schema["properties"]
                .as_object()
                .expect("tool inputSchema must have properties object");
            assert_clean_mcp_schema(schema, name);

            // Build a schema-valid payload that fills EVERY nullable optional property with `null`
            // (as strict function-calling clients do) alongside minimal valid required fields.
            let mut null_args = Map::new();
            for (k, prop_schema) in props {
                if prop_allows_null(prop_schema) {
                    null_args.insert(k.clone(), Value::Null);
                }
            }
            if ctx.is_none()
                && schema
                    .get("required")
                    .and_then(Value::as_array)
                    .is_some_and(|r| r.iter().any(|v| v == "output_path"))
            {
                null_args.insert(
                    "output_path".into(),
                    json!(tmp.join("probe.out").to_string_lossy()),
                );
            }
            if let Some(Value::Array(required)) = schema.get("required") {
                for key in required.iter().filter_map(Value::as_str) {
                    if !null_args.contains_key(key) {
                        null_args.insert(key.into(), minimal_valid_value(&props[key]));
                    }
                }
            }

            // Unknown fields must reach the unknown-argument guard on every tool (all required
            // fields are populated above, so required-field checks cannot mask a regression).
            let mut bogus_args = null_args.clone();
            bogus_args.insert("__unknown_field__".into(), json!(1));
            let bogus_err = srv
                .dispatch_tool(name, &Value::Object(bogus_args), ctx)
                .expect_err(&format!("tool '{name}' must reject unknown fields"));
            assert_eq!(
                bogus_err.structured.code,
                quire_core::error::ErrorCode::InvalidInput.as_str(),
                "tool '{name}' unknown field must map to invalid_input"
            );
            assert!(
                bogus_err.structured.message.contains("unknown argument"),
                "tool '{name}' must reject unknown field via unknown-argument check, got: {}",
                bogus_err.structured.message
            );

            if let Err(err) = srv.dispatch_tool(name, &Value::Object(null_args), ctx) {
                assert!(
                    !err.structured.message.starts_with("unknown tool:"),
                    "tool '{name}' is listed in tools/list but missing from dispatch_tool"
                );
                assert!(
                    !err.structured.message.contains("invalid type: null")
                        && !err.structured.message.contains("invalid argument")
                        && !err.structured.message.contains("missing required argument")
                        && !err.structured.message.contains("unknown argument")
                        && !err.structured.message.contains("unexpected argument")
                        && !err.structured.message.contains("unknown field"),
                    "tool '{name}' rejected schema-advertised null optional property: {}",
                    err.structured.message
                );
            }
        }

        // Nested FileInputArg items inside `import_manuscripts.files` reject unknown fields too.
        let nested_err = srv
            .dispatch_tool(
                "import_manuscripts",
                &json!({ "files": [{ "base64_data": "QUFB", "__unknown_field__": 1 }] }),
                ctx,
            )
            .expect_err("import_manuscripts.files[] must reject unknown fields");
        assert!(
            nested_err.structured.message.contains("unknown argument"),
            "unexpected nested unknown-field error: {}",
            nested_err.structured.message
        );
    }

    // Defense in depth: verify serde itself rejects unknown fields even on flatten structs.
    let serde_err = serde_json::from_value::<crate::mcp::args::ImportSourceMcpArgs>(
        json!({ "base64_data": "QUFB", "__unknown_field__": 1 }),
    )
    .expect_err("serde must reject unknown fields on flattened outer structs");
    assert!(
        serde_err.to_string().contains("unknown field"),
        "unexpected serde unknown-field error: {serde_err}"
    );

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_schema_parity_nullable_enums_enforced_required_fields_and_numeric_bounds() {
    let (tmp, host) = temp_mcp_host("schema-parity");
    let mut srv = McpServer::with_host(host, false);
    let tools_val = tool_definitions(McpTransport::Stdio);
    let tools = tools_val.as_array().expect("tools array");

    // 1. Every nullable enum field across all tools must include `null` in `enum`.
    fn check_nullable_enums(val: &Value, path: &str, count: &mut usize) {
        match val {
            Value::Object(map) => {
                let allows_null = map
                    .get("type")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| arr.iter().any(|t| t == "null"));
                if allows_null && let Some(Value::Array(enum_vals)) = map.get("enum") {
                    *count += 1;
                    assert!(
                        enum_vals.iter().any(Value::is_null),
                        "nullable enum at {path} omits null in enum: {val}"
                    );
                }
                for (k, v) in map {
                    check_nullable_enums(v, &format!("{path}.{k}"), count);
                }
            }
            Value::Array(arr) => {
                for (idx, item) in arr.iter().enumerate() {
                    check_nullable_enums(item, &format!("{path}[{idx}]"), count);
                }
            }
            _ => {}
        }
    }

    let mut nullable_enum_count = 0;
    let mut by_name = std::collections::HashMap::new();
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        let schema = &tool["inputSchema"];
        check_nullable_enums(schema, name, &mut nullable_enum_count);
        by_name.insert(name, schema);
    }
    assert!(
        nullable_enum_count >= 17,
        "expected at least 17 nullable enum fields across MCP tools, found {nullable_enum_count}"
    );

    // Import policies advertise the default the core applies when they are omitted.
    let policy_default = |tool: &str, field: &str| &by_name[tool]["properties"][field]["default"];
    for tool in [
        "import_source",
        "import_manuscripts",
        "append_manuscript",
        "stage_replace_manuscript",
    ] {
        assert_eq!(
            policy_default(tool, "structure_policy"),
            &json!(quire_core::importer::StructurePolicy::default()),
            "{tool}"
        );
    }
    for tool in ["import_manuscripts", "append_manuscript"] {
        assert_eq!(
            policy_default(tool, "combine_mode"),
            &json!(quire_core::importer::CombineMode::default()),
            "{tool}"
        );
    }

    // 2. Every declared required field is enforced: `{}` names the first missing one.
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        let Some(Value::Array(required)) = tool["inputSchema"].get("required") else {
            continue;
        };
        if required.iter().all(|r| r == "output_path") {
            continue;
        }
        let err = srv
            .dispatch_tool(name, &json!({}), None)
            .expect_err(&format!("tool '{name}' with {{}} must fail"));
        assert_eq!(
            err.structured.code,
            quire_core::error::ErrorCode::InvalidInput.as_str()
        );
        assert!(
            err.structured
                .message
                .contains("missing required argument '"),
            "tool '{name}' expected a missing required argument, got: {}",
            err.structured.message
        );
    }

    // 3. Exact `minimum` and `maximum` bounds matching `quire-core` runtime validation.
    let assert_bounds = |schema: &Value, label: &str, expected_min: f64, expected_max: f64| {
        let lo = schema
            .get("minimum")
            .and_then(Value::as_f64)
            .unwrap_or_else(|| panic!("{label} missing minimum: {schema}"));
        let hi = schema
            .get("maximum")
            .and_then(Value::as_f64)
            .unwrap_or_else(|| panic!("{label} missing maximum: {schema}"));
        assert!(
            (lo - expected_min).abs() < 1e-9 && (hi - expected_max).abs() < 1e-9,
            "{label} bounds mismatch: got ({lo}, {hi}), expected ({expected_min}, {expected_max})"
        );
    };

    let typo_patch = &by_name["set_typography"]["properties"]["patch"]["properties"];
    for (field, lo, hi) in [
        ("trim_width_mm", 50.0, 500.0),
        ("trim_height_mm", 50.0, 600.0),
        ("margin_inner_mm", 0.0, 480.0),
        ("margin_outer_mm", 0.0, 480.0),
        ("margin_top_mm", 0.0, 580.0),
        ("margin_bottom_mm", 0.0, 580.0),
        ("font_size_pt", 4.0, 72.0),
        ("leading_pt", 4.0, 288.0),
        ("indent_em", 0.0, 10.0),
        ("chapter_break_space_mm", 0.0, 100.0),
        ("chapter_top_space_mm", 0.0, 120.0),
        ("chapter_heading_ornament_height_mm", 3.0, 60.0),
        ("chapter_heading_ornament_opacity", 0.1, 1.0),
        ("scene_break_height_mm", 4.0, 35.0),
        ("chapter_title_size_pt", 10.0, 36.0),
        ("chapter_title_tracking_em", 0.0, 0.4),
        ("chapter_ornament_gap_mm", 1.0, 24.0),
        ("chapter_after_space_mm", 2.0, 36.0),
        ("opening_lead_in_words", 2.0, 12.0),
        ("running_head_size_pt", 6.5, 12.0),
        ("running_head_tracking_em", 0.0, 0.3),
        ("page_number_size_pt", 6.5, 12.0),
        ("page_number_first", 1.0, 9999.0),
    ] {
        assert_bounds(
            &typo_patch[field],
            &format!("set_typography.patch.{field}"),
            lo,
            hi,
        );
    }
    assert_bounds(
        &typo_patch["toc"]["properties"]["depth"],
        "patch.toc.depth",
        1.0,
        3.0,
    );
    assert_bounds(
        &typo_patch["drop_cap"]["properties"]["lines"],
        "patch.drop_cap.lines",
        2.0,
        5.0,
    );
    assert_bounds(
        &typo_patch["drop_cap"]["properties"]["gap_mm"],
        "patch.drop_cap.gap_mm",
        0.0,
        20.0,
    );
    let ch_ov = &typo_patch["chapter_overrides"]["additionalProperties"]["properties"];
    assert_bounds(
        &ch_ov["leading_delta_pt"],
        "chapter_overrides.*.leading_delta_pt",
        -4.0,
        4.0,
    );
    assert_bounds(
        &ch_ov["tracking_em"],
        "chapter_overrides.*.tracking_em",
        -0.1,
        0.2,
    );

    let img_spec = &by_name["configure_image"]["properties"]["spec"]["properties"];
    assert_bounds(
        &img_spec["contrast"],
        "configure_image.spec.contrast",
        0.1,
        5.0,
    );
    assert_bounds(
        &img_spec["brightness"],
        "configure_image.spec.brightness",
        -1.0,
        1.0,
    );
    assert_bounds(
        &img_spec["width_percent"],
        "configure_image.spec.width_percent",
        5.0,
        100.0,
    );
    assert_bounds(&img_spec["zoom"], "configure_image.spec.zoom", 1.0, 3.0);
    assert_bounds(
        &img_spec["offset_x"],
        "configure_image.spec.offset_x",
        -1.0,
        1.0,
    );
    assert_bounds(
        &img_spec["offset_y"],
        "configure_image.spec.offset_y",
        -1.0,
        1.0,
    );

    let tp_framing = &typo_patch["title_page_framing"]["properties"];
    assert_bounds(
        &tp_framing["zoom"],
        "set_typography.patch.title_page_framing.zoom",
        0.25,
        3.0,
    );
    assert_bounds(
        &tp_framing["offset_x"],
        "set_typography.patch.title_page_framing.offset_x",
        -1.0,
        1.0,
    );
    assert_bounds(
        &tp_framing["offset_y"],
        "set_typography.patch.title_page_framing.offset_y",
        -1.0,
        1.0,
    );

    for page in [
        "title_page_ornament",
        "divider_ornament",
        "end_page_ornament",
    ] {
        let ornament = &typo_patch[page]["properties"];
        for (field, lo, hi) in [
            ("height_mm", 3.0, 60.0),
            ("opacity", 0.1, 1.0),
            ("gap_mm", 0.0, 20.0),
        ] {
            let label = format!("set_typography.patch.{page}.{field}");
            assert_bounds(&ornament[field], &label, lo, hi);
        }
    }

    let imp_patch = &by_name["set_imposition"]["properties"]["patch"]["properties"];
    let creep_mode_enum = imp_patch["creep_mode"]["enum"]
        .as_array()
        .or_else(|| {
            imp_patch["creep_mode"]["anyOf"]
                .as_array()
                .and_then(|arr| arr.iter().find_map(|s| s["enum"].as_array()))
        })
        .expect("set_imposition.patch.creep_mode enum schema");
    assert!(creep_mode_enum.contains(&json!("manual")));
    assert!(creep_mode_enum.contains(&json!("auto")));
    for (field, lo, hi) in [
        ("sheet_width_mm", 100.0, 1000.0),
        ("sheet_height_mm", 100.0, 1000.0),
        ("sheets_per_signature", 1.0, 64.0),
        ("creep_mm", 0.0, 15.0),
        ("back_offset_x_mm", -25.0, 25.0),
        ("back_offset_y_mm", -25.0, 25.0),
        ("print_offset_x_mm", -5.0, 5.0),
        ("print_offset_y_mm", -5.0, 5.0),
        ("sheet_margin_mm", 0.0, 40.0),
        ("front_flyleaves", 0.0, 8.0),
        ("back_flyleaves", 0.0, 8.0),
        ("paper_caliper_mm", 0.04, 0.4),
    ] {
        assert_bounds(
            &imp_patch[field],
            &format!("set_imposition.patch.{field}"),
            lo,
            hi,
        );
    }
    assert_eq!(imp_patch["custom_signatures"]["minItems"], 1);
    assert_eq!(imp_patch["custom_signatures"]["maxItems"], 512);
    assert_bounds(
        &imp_patch["custom_signatures"]["items"],
        "patch.custom_signatures[]",
        1.0,
        64.0,
    );

    let sm = &imp_patch["sewing_marks"]["properties"];
    assert_bounds(&sm["stations"], "sewing_marks.stations", 2.0, 12.0);
    assert_bounds(&sm["margin_mm"], "sewing_marks.margin_mm", 2.0, 60.0);
    assert_bounds(
        &sm["tape_width_mm"],
        "sewing_marks.tape_width_mm",
        0.0,
        25.0,
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_schema_bounds_match_core_runtime_validation_at_edges() {
    use quire_core::model::{
        ChapterOverride, ImageSpec, ImpositionSpec, LayoutSpec, NodeId, PageOrnamentSpec,
        SewingMarksSpec,
    };

    let tools = tool_definitions(McpTransport::Stdio);
    let tool_props = |name: &str| -> &Map<String, Value> {
        tools
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap()["inputSchema"]["properties"]
            .as_object()
            .unwrap()
    };
    let bounds = |prop: &Value| -> (f64, f64) {
        (
            prop["minimum"].as_f64().expect("minimum"),
            prop["maximum"].as_f64().expect("maximum"),
        )
    };

    type BoundCase<T> = (&'static str, f64, fn(&mut T, f64));

    // 1. TypographyPatch single-field bounds match LayoutSpec::validate() at min/max edges.
    let typo = tool_props("set_typography")["patch"]["properties"]
        .as_object()
        .unwrap();
    let layout_cases: Vec<BoundCase<LayoutSpec>> = vec![
        ("trim_width_mm", 0.5, |l, v| {
            l.trim_width_mm = v;
            l.margin_inner_mm = 0.0;
            l.margin_outer_mm = 0.0;
        }),
        ("trim_height_mm", 0.5, |l, v| {
            l.trim_height_mm = v;
            l.margin_top_mm = 0.0;
            l.margin_bottom_mm = 0.0;
        }),
        ("font_size_pt", 0.5, |l, v| {
            l.font_size_pt = v;
            l.leading_pt = v.clamp(4.0, 72.0);
        }),
        ("leading_pt", 0.5, |l, v| {
            l.font_size_pt = (v / 2.0).clamp(4.0, 72.0);
            l.leading_pt = v;
        }),
        ("indent_em", 0.1, |l, v| l.indent_em = v),
        ("chapter_break_space_mm", 0.5, |l, v| {
            l.chapter_break_space_mm = v
        }),
        ("chapter_top_space_mm", 0.5, |l, v| {
            l.chapter_top_space_mm = v
        }),
        ("chapter_heading_ornament_height_mm", 0.5, |l, v| {
            l.chapter_heading_ornament_height_mm = v
        }),
        ("scene_break_height_mm", 0.5, |l, v| {
            l.scene_break_height_mm = v
        }),
        ("chapter_heading_ornament_opacity", 0.01, |l, v| {
            l.chapter_heading_ornament_opacity = v
        }),
        ("chapter_title_size_pt", 0.5, |l, v| {
            l.chapter_title_size_pt = v
        }),
        ("chapter_title_tracking_em", 0.01, |l, v| {
            l.chapter_title_tracking_em = v
        }),
        ("chapter_ornament_gap_mm", 0.5, |l, v| {
            l.chapter_ornament_gap_mm = v
        }),
        ("chapter_after_space_mm", 0.5, |l, v| {
            l.chapter_after_space_mm = v
        }),
        ("opening_lead_in_words", 1.0, |l, v| {
            l.opening_lead_in_words = v as u8
        }),
        ("running_head_size_pt", 0.5, |l, v| {
            l.running_head_size_pt = v
        }),
        ("running_head_tracking_em", 0.01, |l, v| {
            l.running_head_tracking_em = v
        }),
        ("page_number_size_pt", 0.5, |l, v| l.page_number_size_pt = v),
        ("page_number_first", 1.0, |l, v| {
            l.page_number_first = v as u16
        }),
    ];
    for (field, eps, set) in layout_cases {
        let (lo, hi) = bounds(&typo[field]);
        for (label, val, want_ok) in [
            ("min", lo, true),
            ("max", hi, true),
            ("below min", lo - eps, false),
            ("above max", hi + eps, false),
        ] {
            let mut spec = LayoutSpec::default();
            set(&mut spec, val);
            assert_eq!(
                spec.validate(None, None).is_ok(),
                want_ok,
                "LayoutSpec::validate() disagreed with schema for {field} at {label} ({val})"
            );
        }
    }
    // Margins: valid at min (0) and max (when trim is at its maximum) and invalid just outside.
    for (field, set) in [
        (
            "margin_inner_mm",
            (|l: &mut LayoutSpec, v| {
                l.trim_width_mm = 500.0;
                l.margin_outer_mm = 0.0;
                l.margin_inner_mm = v;
            }) as fn(&mut LayoutSpec, f64),
        ),
        ("margin_outer_mm", |l: &mut LayoutSpec, v| {
            l.trim_width_mm = 500.0;
            l.margin_inner_mm = 0.0;
            l.margin_outer_mm = v;
        }),
        ("margin_top_mm", |l: &mut LayoutSpec, v| {
            l.trim_height_mm = 600.0;
            l.margin_bottom_mm = 0.0;
            l.margin_top_mm = v;
        }),
        ("margin_bottom_mm", |l: &mut LayoutSpec, v| {
            l.trim_height_mm = 600.0;
            l.margin_top_mm = 0.0;
            l.margin_bottom_mm = v;
        }),
    ] {
        let (lo, hi) = bounds(&typo[field]);
        for (val, want_ok) in [(lo, true), (hi, true), (lo - 0.5, false), (hi + 0.5, false)] {
            let mut spec = LayoutSpec::default();
            set(&mut spec, val);
            assert_eq!(
                spec.validate(None, None).is_ok(),
                want_ok,
                "LayoutSpec margin bound drift for {field} ({val})"
            );
        }
    }

    // 2. ChapterOverridePatch bounds match LayoutSpec::validate() on chapter_overrides.
    let ov_props = typo["chapter_overrides"]["additionalProperties"]["properties"]
        .as_object()
        .unwrap();
    for (field, eps, set) in [
        (
            "leading_delta_pt",
            0.1,
            (|o: &mut ChapterOverride, v| o.leading_delta_pt = v) as fn(&mut ChapterOverride, f64),
        ),
        ("tracking_em", 0.01, |o: &mut ChapterOverride, v| {
            o.tracking_em = v
        }),
    ] {
        let (lo, hi) = bounds(&ov_props[field]);
        for (val, want_ok) in [(lo, true), (hi, true), (lo - eps, false), (hi + eps, false)] {
            let mut ov = ChapterOverride::default();
            set(&mut ov, val);
            let mut spec = LayoutSpec::default();
            spec.chapter_overrides.insert(NodeId(1), ov);
            assert_eq!(
                spec.validate(None, None).is_ok(),
                want_ok,
                "ChapterOverride bound drift for {field} ({val})"
            );
        }
    }

    // 3. ImageSpecPatch bounds match ImageSpec::validate().
    let img = tool_props("configure_image")["spec"]["properties"]
        .as_object()
        .unwrap();
    for (field, eps, set) in [
        (
            "contrast",
            0.05,
            (|s: &mut ImageSpec, v| s.contrast = v) as fn(&mut ImageSpec, f64),
        ),
        ("brightness", 0.05, |s: &mut ImageSpec, v| s.brightness = v),
        ("width_percent", 0.5, |s: &mut ImageSpec, v| {
            s.width_percent = v
        }),
        ("zoom", 0.05, |s: &mut ImageSpec, v| s.zoom = v),
        ("offset_x", 0.05, |s: &mut ImageSpec, v| s.offset_x = v),
        ("offset_y", 0.05, |s: &mut ImageSpec, v| s.offset_y = v),
    ] {
        let (lo, hi) = bounds(&img[field]);
        for (val, want_ok) in [(lo, true), (hi, true), (lo - eps, false), (hi + eps, false)] {
            let mut spec = ImageSpec::default();
            set(&mut spec, val);
            assert_eq!(
                spec.validate().is_ok(),
                want_ok,
                "ImageSpec bound drift for {field} ({val})"
            );
        }
    }

    // 3b. PageArtworkFramingPatch bounds match PageArtworkFraming::validate().
    let tp_framing = typo["title_page_framing"]["properties"]
        .as_object()
        .unwrap();
    for (field, eps, set) in [
        (
            "zoom",
            0.05,
            (|f: &mut quire_core::model::PageArtworkFraming, v| f.zoom = v)
                as fn(&mut quire_core::model::PageArtworkFraming, f64),
        ),
        ("offset_x", 0.05, |f, v| f.offset_x = v),
        ("offset_y", 0.05, |f, v| f.offset_y = v),
    ] {
        let (lo, hi) = bounds(&tp_framing[field]);
        for (val, want_ok) in [(lo, true), (hi, true), (lo - eps, false), (hi + eps, false)] {
            let mut spec = LayoutSpec::default();
            set(&mut spec.title_page_framing, val);
            assert_eq!(
                spec.validate(None, None).is_ok(),
                want_ok,
                "PageArtworkFraming bound drift for {field} ({val})"
            );
        }
    }

    // 3c. PageOrnamentPatch bounds match PageOrnamentSpec::validate() on every page that has one.
    type Ornament = fn(&mut LayoutSpec) -> &mut PageOrnamentSpec;
    let pages: [(&str, Ornament); 3] = [
        ("title_page_ornament", |l| &mut l.title_page_ornament),
        ("divider_ornament", |l| &mut l.divider_ornament),
        ("end_page_ornament", |l| &mut l.end_page_ornament),
    ];
    let ornament_cases: Vec<BoundCase<PageOrnamentSpec>> = vec![
        ("height_mm", 0.5, |o, v| o.height_mm = v),
        ("opacity", 0.01, |o, v| o.opacity = v),
        ("gap_mm", 0.5, |o, v| o.gap_mm = v),
    ];
    for (page, ornament) in pages {
        for (field, eps, set) in &ornament_cases {
            let (lo, hi) = bounds(&typo[page]["properties"][field]);
            for (val, want_ok) in [(lo, true), (hi, true), (lo - eps, false), (hi + eps, false)] {
                let mut spec = LayoutSpec::default();
                set(ornament(&mut spec), val);
                assert_eq!(
                    spec.validate(None, None).is_ok(),
                    want_ok,
                    "PageOrnamentSpec bound drift for {page}.{field} ({val})"
                );
            }
        }
    }

    // 4. ImpositionPatch & SewingMarksPatch bounds match ImpositionSpec::validate() / SewingMarksSpec::validate().
    let imp = tool_props("set_imposition")["patch"]["properties"]
        .as_object()
        .unwrap();
    let imp_cases: Vec<BoundCase<ImpositionSpec>> = vec![
        ("sheet_width_mm", 1.0, |s, v| {
            s.sheet_width_mm = v;
            s.sheet_margin_mm = 0.0;
        }),
        ("sheet_height_mm", 1.0, |s, v| {
            s.sheet_height_mm = v;
            s.sheet_margin_mm = 0.0;
        }),
        ("sheets_per_signature", 1.0, |s, v| {
            s.sheets_per_signature = v.max(0.0) as usize
        }),
        ("creep_mm", 0.5, |s, v| s.creep_mm = v),
        ("back_offset_x_mm", 0.5, |s, v| s.back_offset_x_mm = v),
        ("back_offset_y_mm", 0.5, |s, v| s.back_offset_y_mm = v),
        ("print_offset_x_mm", 0.5, |s, v| s.print_offset_x_mm = v),
        ("print_offset_y_mm", 0.5, |s, v| s.print_offset_y_mm = v),
        ("sheet_margin_mm", 0.5, |s, v| s.sheet_margin_mm = v),
        ("front_flyleaves", 1.0, |s, v| {
            s.front_flyleaves = v.max(0.0) as usize
        }),
        ("back_flyleaves", 1.0, |s, v| {
            s.back_flyleaves = v.max(0.0) as usize
        }),
    ];
    for (field, eps, set) in imp_cases {
        let (lo, hi) = bounds(&imp[field]);
        for (val, want_ok) in [(lo, true), (hi, true), (lo - eps, false), (hi + eps, false)] {
            // Skip negative cast for usize fields whose schema min is 0 (serde rejects negative).
            if lo == 0.0 && val < 0.0 && field.contains("flyleaves") {
                continue;
            }
            let mut spec = ImpositionSpec::default();
            set(&mut spec, val);
            assert_eq!(
                spec.validate().is_ok(),
                want_ok,
                "ImpositionSpec bound drift for {field} ({val})"
            );
        }
    }
    let sew = imp["sewing_marks"]["properties"].as_object().unwrap();
    for (field, eps, set) in [
        (
            "stations",
            1.0,
            (|s: &mut SewingMarksSpec, v| s.stations = v.max(0.0) as usize)
                as fn(&mut SewingMarksSpec, f64),
        ),
        ("margin_mm", 0.5, |s: &mut SewingMarksSpec, v| {
            s.margin_mm = v
        }),
        ("tape_width_mm", 0.5, |s: &mut SewingMarksSpec, v| {
            s.tape_width_mm = v
        }),
    ] {
        let (lo, hi) = bounds(&sew[field]);
        for (val, want_ok) in [(lo, true), (hi, true), (lo - eps, false), (hi + eps, false)] {
            let mut spec = SewingMarksSpec::default();
            set(&mut spec, val);
            assert_eq!(
                spec.validate().is_ok(),
                want_ok,
                "SewingMarksSpec bound drift for {field} ({val})"
            );
        }
    }
}

#[test]
fn mcp_tools_list_is_transport_clean_within_byte_budget_and_free_of_ticket_refs() {
    // Ceiling for compact `tools/list` JSON: 41,800 B. The 59 tools measure 41,677 B over stdio and
    // 41,505 B over HTTP, which leaves room for one short field; anything larger has to shorten
    // wording elsewhere. Each page ornament of `set_typography` takes about 430 B, because schemas are
    // inlined on the wire. The ceiling was 41,600 B until `reset_settings` (402 B) arrived and rose
    // to 41,950 B for `split_chapter` block lists, until redundant schema prose was trimmed.
    // Never raise it past `HARD_CEILING_BYTES`.
    const MAX_TOOLS_LIST_BYTES: usize = 41_800;
    const HARD_CEILING_BYTES: usize = 42_000;
    const _: () = assert!(MAX_TOOLS_LIST_BYTES <= HARD_CEILING_BYTES);
    const HTTP_FORBIDDEN: &[&str] = &[
        "path",
        "output_path",
        "write_path",
        "write_raw_pdf_path",
        "bundle_path",
    ];
    const STDIO_FORBIDDEN: &[&str] = &["upload_id", "bundle_upload_id", "byte_offset", "byte_len"];
    const STDIO_REQUIRED_OUTPUT_TOOLS: &[&str] = &[
        "save_project_archive",
        "impose_pdf",
        "export_test_print",
        "export_manuscript",
        "export_book_assets_zip",
        "export_book_asset",
        "generate_calibration_sheet",
    ];

    fn check_forbidden_props(val: &Value, forbidden: &[&str], path: &str, hits: &mut Vec<String>) {
        match val {
            Value::Object(map) => {
                if let Some(Value::Object(props)) = map.get("properties") {
                    for k in props.keys() {
                        if forbidden.contains(&k.as_str()) {
                            hits.push(format!("{path}.properties.{k}"));
                        }
                    }
                }
                if let Some(Value::Array(req)) = map.get("required") {
                    for item in req {
                        if let Some(k) = item.as_str()
                            && forbidden.contains(&k)
                        {
                            hits.push(format!("{path}.required[{k}]"));
                        }
                    }
                }
                for (k, v) in map {
                    check_forbidden_props(v, forbidden, &format!("{path}.{k}"), hits);
                }
            }
            Value::Array(arr) => {
                for (idx, item) in arr.iter().enumerate() {
                    check_forbidden_props(item, forbidden, &format!("{path}[{idx}]"), hits);
                }
            }
            _ => {}
        }
    }

    // Matches internal tracking/finding IDs in parenthetical refs while allowing
    // standard technical identifiers like `(UTF-8)` or `(SHA-256)`.
    fn find_ticket_ref(text: &str) -> Option<String> {
        const TECH_PREFIXES: &[&str] = &["UTF", "SHA", "ISO", "PDF", "RFC", "CRC", "CSS", "XML"];
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'(' {
                let mut j = i + 1;
                if bytes.get(j) == Some(&b'`') {
                    j += 1;
                }
                let prefix_start = j;
                if bytes.get(j).is_some_and(u8::is_ascii_uppercase) {
                    j += 1;
                    while bytes
                        .get(j)
                        .is_some_and(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                        && j - prefix_start < 6
                    {
                        j += 1;
                    }
                    let prefix = &text[prefix_start..j];
                    if bytes.get(j) == Some(&b'-') {
                        let digit_start = j + 1;
                        let mut k = digit_start;
                        while bytes.get(k).is_some_and(u8::is_ascii_digit) {
                            k += 1;
                        }
                        if k > digit_start {
                            if bytes.get(k).is_some_and(u8::is_ascii_alphabetic) {
                                k += 1;
                            }
                            let token = &text[prefix_start..k];
                            let mut after = k;
                            if bytes.get(after) == Some(&b'`') {
                                after += 1;
                            }
                            let closed = bytes.get(after).is_some_and(|b| {
                                matches!(b, b')' | b',' | b';' | b':' | b' ' | b'/')
                            });
                            if closed && !TECH_PREFIXES.contains(&prefix) {
                                return Some(token.to_string());
                            }
                        }
                    }
                }
            }
            i += 1;
        }
        None
    }

    // Self-test: the detector catches unseen prefixes while allowing technical standards.
    assert_eq!(find_ticket_ref("note (X9-42)"), Some("X9-42".into()));
    assert_eq!(find_ticket_ref("see (`AB-7b`, ok)"), Some("AB-7b".into()));
    assert_eq!(find_ticket_ref("valid (UTF-8) and (SHA-256)"), None);

    fn check_descriptions(val: &Value, path: &str, hits: &mut Vec<String>) {
        match val {
            Value::Object(map) => {
                if let Some(Value::String(desc)) = map.get("description")
                    && let Some(pat) = find_ticket_ref(desc)
                {
                    hits.push(format!("{path}: matched '{pat}' in {desc:?}"));
                }
                for (k, v) in map {
                    check_descriptions(v, &format!("{path}.{k}"), hits);
                }
            }
            Value::Array(arr) => {
                for (idx, item) in arr.iter().enumerate() {
                    check_descriptions(item, &format!("{path}[{idx}]"), hits);
                }
            }
            _ => {}
        }
    }

    let (tmp, host) = temp_mcp_host("transport-ratchets");
    let mut srv = McpServer::with_host(host, false);
    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-ratchet".into(),
        files: files.clone(),
        skip_file_output: false,
    };

    for (label, transport, ctx, forbidden) in [
        ("http", McpTransport::Http, Some(&http_ctx), HTTP_FORBIDDEN),
        ("stdio", McpTransport::Stdio, None, STDIO_FORBIDDEN),
    ] {
        let init = srv
            .handle_message(r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#, ctx)
            .expect("initialize response");
        let instructions = init["result"]["instructions"]
            .as_str()
            .expect("initialize instructions");
        assert!(
            find_ticket_ref(instructions).is_none(),
            "{label} instructions contain internal ticket ref: {instructions}"
        );
        for covered in [
            "stage_replace_manuscript",
            "discard_staged",
            "dry_run",
            "export_preset",
            "export_manuscript",
        ] {
            assert!(
                instructions.contains(covered),
                "{label} instructions should cover '{covered}'"
            );
        }
        match transport {
            McpTransport::Http => {
                assert!(instructions.contains("upload_id"));
                assert!(instructions.contains("download_url"));
                assert!(!instructions.contains("output_path"));
            }
            McpTransport::Stdio => {
                assert!(instructions.contains("output_path"));
                assert!(instructions.contains("`path`"));
                assert!(!instructions.contains("upload_id"));
            }
        }

        let list = srv
            .handle_message(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#, ctx)
            .expect("tools/list response");
        let tools_val = &list["result"]["tools"];
        let tools = tools_val.as_array().expect("tools array");
        assert_eq!(tools.len(), EXPECTED_TOOL_COUNT);

        let mut forbidden_hits = Vec::new();
        check_forbidden_props(tools_val, forbidden, label, &mut forbidden_hits);
        assert!(
            forbidden_hits.is_empty(),
            "{label} tools/list advertised transport-illegal fields: {forbidden_hits:?}"
        );

        let mut ticket_hits = Vec::new();
        check_descriptions(tools_val, label, &mut ticket_hits);
        assert!(
            ticket_hits.is_empty(),
            "{label} tools/list leaked internal ticket refs:\n{}",
            ticket_hits.join("\n")
        );

        if transport == McpTransport::Stdio {
            for req_tool in STDIO_REQUIRED_OUTPUT_TOOLS {
                let tool = tools
                    .iter()
                    .find(|t| t["name"] == *req_tool)
                    .unwrap_or_else(|| panic!("missing tool '{req_tool}'"));
                let schema = &tool["inputSchema"];
                let required = schema["required"]
                    .as_array()
                    .unwrap_or_else(|| panic!("stdio tool '{req_tool}' missing required array"));
                assert!(
                    required.iter().any(|v| v == "output_path"),
                    "stdio export tool '{req_tool}' must require output_path: {required:?}"
                );
                assert_eq!(
                    schema["properties"]["output_path"]["type"], "string",
                    "stdio export tool '{req_tool}' output_path must be non-nullable string"
                );
            }
        }

        let compact = serde_json::to_string(tools_val).expect("serialize compact tools/list");
        if compact.len() > MAX_TOOLS_LIST_BYTES {
            let mut per_tool: Vec<(usize, &str)> = tools
                .iter()
                .map(|t| {
                    (
                        serde_json::to_string(t).unwrap().len(),
                        t["name"].as_str().unwrap_or("?"),
                    )
                })
                .collect();
            per_tool.sort_by_key(|a| std::cmp::Reverse(a.0));
            let breakdown: Vec<String> = per_tool
                .iter()
                .map(|(sz, name)| format!("  {sz:5} B  {name}"))
                .collect();
            panic!(
                "{label} compact tools/list is {} B (ceiling {MAX_TOOLS_LIST_BYTES} B):\n{}",
                compact.len(),
                breakdown.join("\n")
            );
        }
    }

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_tools_are_closed_bounded_and_free_of_action_discriminators() {
    const MAX_DESCRIPTION_BYTES: usize = 500;
    const MAX_TOP_LEVEL_PROPERTIES: usize = 12;
    // The widest tool has two texts, five match options, a scope, a sample window, a dry run and a
    // version guard, which are valid together, and either `skip` or `only`.
    const MAX_REPLACE_TEXT_PROPERTIES: usize = 13;

    fn assert_closed(val: &Value, path: &str) {
        match val {
            Value::Object(map) => {
                if map.contains_key("properties") {
                    assert_eq!(
                        map.get("additionalProperties"),
                        Some(&Value::Bool(false)),
                        "object schema at {path} accepts unknown keys"
                    );
                }
                for (k, v) in map {
                    assert_closed(v, &format!("{path}.{k}"));
                }
            }
            Value::Array(items) => {
                for (idx, item) in items.iter().enumerate() {
                    assert_closed(item, &format!("{path}[{idx}]"));
                }
            }
            _ => {}
        }
    }

    for transport in [McpTransport::Stdio, McpTransport::Http] {
        let tools_val = tool_definitions(transport);
        for tool in tools_val.as_array().expect("tools array") {
            let name = tool["name"].as_str().expect("tool name");
            let description = tool["description"].as_str().expect("tool description");
            assert!(
                description.len() <= MAX_DESCRIPTION_BYTES,
                "tool '{name}' description is {} B",
                description.len()
            );
            let props = tool["inputSchema"]["properties"]
                .as_object()
                .expect("tool properties");
            let max_properties = match name {
                "replace_text" => MAX_REPLACE_TEXT_PROPERTIES,
                _ => MAX_TOP_LEVEL_PROPERTIES,
            };
            assert!(
                props.len() <= max_properties,
                "tool '{name}' has {} top-level properties",
                props.len()
            );
            // A call takes one of the two, and only the descriptions can say so.
            for (field, other) in [("skip", "`only`"), ("only", "`skip`")] {
                if let Some(field) = props.get(field) {
                    let description = field["description"].as_str().expect("description");
                    assert!(description.contains(other), "{name}: {description}");
                }
            }
            for discriminator in ["action", "mode", "batch_action"] {
                assert!(
                    !props.contains_key(discriminator),
                    "tool '{name}' switches its field set on '{discriminator}'"
                );
            }
            assert_closed(&tool["inputSchema"], name);
        }
    }
}

#[test]
fn mcp_sources_keep_no_per_action_rejection_helpers() {
    fn rust_sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in fs::read_dir(dir).expect("read source dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                rust_sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_sources(&manifest.join("src/mcp"), &mut files);
    files.push(manifest.join("../quire-core/src/command.rs"));
    let needles = [
        ["reject", "_some"].concat(),
        ["reject", "_unexpected"].concat(),
    ];
    for file in files {
        let text = fs::read_to_string(&file).expect("read source file");
        for needle in &needles {
            assert!(
                !text.contains(needle.as_str()),
                "{} still validates per action with '{needle}'",
                file.display()
            );
        }
    }
}

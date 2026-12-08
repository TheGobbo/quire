use schemars::JsonSchema;
use serde_json::{Map, Value, json};

use quire_core::command::{
    ConfigureImageArgs, EditTextMcpArgs, EmptyArgs, GetTracesArgs, GetVolumeSettingsArgs,
    InspectImagesArgs, InspectStructureArgs, NudgeTrailingPagesArgs, OrganizeLiteraryMcpArgs,
    ReadChapterArgs, SetCompileLimitArgs, SetMemoryProfileArgs, SetPhysicalSplitsMcpArgs,
    ToggleNodeExcludedArgs,
};

use super::McpTransport;
use super::args::{
    AppendManuscriptMcpArgs, BookshelfMcpArgs, CompileBookMcpArgs, CraftPresetMcpArgs,
    ExportBookAssetsZipMcpArgs, ExportManuscriptMcpArgs, ExportTestPrintMcpArgs,
    GenerateCalibrationSheetMcpArgs, ImportSourceMcpArgs, ImposePdfMcpArgs, LocalAssetsMcpArgs,
    PreviewChapterMcpArgs, ProjectArchiveMcpArgs, ReplaceBookAssetMcpArgs,
    ReplaceManuscriptSourceMcpArgs, SetImpositionMcpArgs, SetTypographyMcpArgs,
};

const HTTP_FORBIDDEN_PROPS: &[&str] = &["path", "output_path", "bundle_path"];

const STDIO_FORBIDDEN_PROPS: &[&str] = &["upload_id", "bundle_upload_id"];

/// Normalizes schemars Draft-07 output into the universal subset supported by every MCP client:
/// - Converts single-string `const` into `{ type: "string", enum: [...] }`.
/// - Collapses `oneOf` of string constants into a plain `{ type: "string", enum: [...] }`.
/// - When `flatten_for_wire` is true, collapses tagged-object `oneOf` unions (e.g. `DropCapStyle`)
///   into one flat object schema with discriminator `enum`, and rewrites `patternProperties` +
///   `additionalProperties: false` (from `BTreeMap<NodeId, V>`) into plain `additionalProperties: V`.
/// - Unwraps 2-branch nullable `anyOf: [T, { type: "null" }]` into `type: [t, "null"]`.
/// - Ensures every nullable `enum` schema includes `null` in its `enum` array.
fn normalize_mcp_schema_with_mode(val: &mut Value, flatten_for_wire: bool) {
    match val {
        Value::Array(arr) => {
            for item in arr {
                normalize_mcp_schema_with_mode(item, flatten_for_wire);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                normalize_mcp_schema_with_mode(v, flatten_for_wire);
            }

            if flatten_for_wire {
                if map.get("default") == Some(&Value::Null) {
                    map.remove("default");
                }
                if map.get("format").and_then(Value::as_str).is_some_and(|f| {
                    matches!(
                        f,
                        "double"
                            | "float"
                            | "uint"
                            | "uint8"
                            | "uint16"
                            | "uint32"
                            | "uint64"
                            | "int"
                            | "int32"
                            | "int64"
                    )
                }) {
                    map.remove("format");
                }
            }

            // 1. Convert single-string `const` -> `{ type: "string", enum: [s] }`.
            if let Some(Value::String(s)) = map.get("const").cloned() {
                map.remove("const");
                map.entry("type".to_string())
                    .or_insert_with(|| Value::String("string".into()));
                map.insert("enum".to_string(), Value::Array(vec![Value::String(s)]));
            }

            // 2. Collapse `oneOf`: either string-const enum or tagged-object union (shared discriminator).
            if let Some(Value::Array(variants)) = map.get("oneOf").cloned()
                && !variants.is_empty()
            {
                let mut enum_vals = Vec::with_capacity(variants.len());
                let mut all_string_consts = true;
                for item in &variants {
                    let Some(obj) = item.as_object() else {
                        all_string_consts = false;
                        break;
                    };
                    let is_str_enum = obj.get("type").and_then(Value::as_str) == Some("string")
                        && obj
                            .get("enum")
                            .and_then(Value::as_array)
                            .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string))
                        && obj.keys().all(|k| {
                            matches!(k.as_str(), "type" | "enum" | "description" | "title")
                        });
                    if is_str_enum {
                        if let Some(arr) = obj.get("enum").and_then(Value::as_array) {
                            enum_vals.extend(arr.iter().cloned());
                        }
                    } else {
                        all_string_consts = false;
                        break;
                    }
                }
                if all_string_consts {
                    map.remove("oneOf");
                    map.insert("type".to_string(), Value::String("string".into()));
                    map.insert("enum".to_string(), Value::Array(enum_vals));
                } else if flatten_for_wire
                    && let Some(merged) = try_flatten_tagged_object_one_of(&variants)
                {
                    map.remove("oneOf");
                    for (k, v) in merged {
                        if matches!(k.as_str(), "description" | "default") && map.contains_key(&k) {
                            continue;
                        }
                        map.insert(k, v);
                    }
                }
            }

            // 3. Unwrap 2-branch `anyOf: [inner, { type: "null" }]` into nullable `type: [t, "null"]`.
            if let Some(Value::Array(branches)) = map.get("anyOf")
                && branches.len() == 2
            {
                let is_null_branch = |v: &Value| {
                    v.as_object().is_some_and(|o| {
                        o.len() == 1 && o.get("type").and_then(Value::as_str) == Some("null")
                    })
                };
                let inner_opt = if is_null_branch(&branches[0]) {
                    Some(branches[1].clone())
                } else if is_null_branch(&branches[1]) {
                    Some(branches[0].clone())
                } else {
                    None
                };
                if let Some(Value::Object(mut inner)) = inner_opt {
                    let nullable_type = match inner.get("type").cloned() {
                        Some(Value::String(ty)) => Some(Value::Array(vec![
                            Value::String(ty),
                            Value::String("null".into()),
                        ])),
                        Some(Value::Array(mut arr)) => {
                            if !arr.iter().any(|t| t == "null") {
                                arr.push(Value::String("null".into()));
                            }
                            Some(Value::Array(arr))
                        }
                        _ => None,
                    };
                    if let Some(new_type) = nullable_type {
                        map.remove("anyOf");
                        inner.insert("type".to_string(), new_type);
                        if let Some(Value::Array(enum_vals)) = inner.get_mut("enum")
                            && !enum_vals.iter().any(Value::is_null)
                        {
                            enum_vals.push(Value::Null);
                        }
                        for (k, v) in inner {
                            if matches!(k.as_str(), "description" | "default")
                                && map.contains_key(&k)
                            {
                                continue;
                            }
                            map.insert(k, v);
                        }
                    }
                }
            }

            // 4. Rewrite single-entry `patternProperties` + `additionalProperties: false`
            //    (generated for `BTreeMap<NodeId, V>`) into plain `additionalProperties: V`.
            if flatten_for_wire
                && map.get("additionalProperties") == Some(&Value::Bool(false))
                && let Some(Value::Object(pp)) = map.get("patternProperties")
                && pp.len() == 1
                && let Some(val_schema) = pp.values().next().cloned()
            {
                map.remove("patternProperties");
                map.insert("additionalProperties".to_string(), val_schema);
            }

            // 5. Uniformly guarantee that any nullable enum schema includes `null` in `enum`.
            let allows_null = map
                .get("type")
                .and_then(Value::as_array)
                .is_some_and(|arr| arr.iter().any(|t| t == "null"));
            if allows_null
                && let Some(Value::Array(enum_vals)) = map.get_mut("enum")
                && !enum_vals.iter().any(Value::is_null)
            {
                enum_vals.push(Value::Null);
            }
        }
        _ => {}
    }
}

fn try_flatten_tagged_object_one_of(variants: &[Value]) -> Option<Map<String, Value>> {
    let objects: Vec<&Map<String, Value>> = variants
        .iter()
        .map(Value::as_object)
        .collect::<Option<Vec<_>>>()?;
    if objects.iter().any(|o| {
        o.get("type").and_then(Value::as_str) != Some("object")
            || !o.get("properties").is_some_and(Value::is_object)
    }) {
        return None;
    }

    // Find a tag property that every variant defines as a single-element string enum.
    let first_props = objects[0].get("properties")?.as_object()?;
    let tag_key = first_props.keys().find(|k| {
        objects.iter().all(|o| {
            o.get("properties")
                .and_then(Value::as_object)
                .and_then(|p| p.get(*k))
                .and_then(Value::as_object)
                .is_some_and(|prop| {
                    prop.get("type").and_then(Value::as_str) == Some("string")
                        && prop
                            .get("enum")
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.len() == 1 && a[0].is_string())
                })
        })
    })?;

    let mut tag_values = Vec::with_capacity(objects.len());
    let mut merged_props = Map::new();
    for obj in &objects {
        let props = obj.get("properties")?.as_object()?;
        for (k, v) in props {
            if k == tag_key {
                tag_values.push(v["enum"][0].clone());
            } else {
                merged_props.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
    }
    merged_props.insert(
        tag_key.clone(),
        json!({ "type": "string", "enum": tag_values }),
    );

    let mut out = Map::new();
    out.insert("type".into(), Value::String("object".into()));
    out.insert("properties".into(), Value::Object(merged_props));
    out.insert(
        "required".into(),
        Value::Array(vec![Value::String(tag_key.clone())]),
    );
    out.insert("additionalProperties".into(), Value::Bool(false));
    Some(out)
}

fn strip_properties_recursive(val: &mut Value, forbidden: &[&str]) {
    match val {
        Value::Array(arr) => {
            for item in arr {
                strip_properties_recursive(item, forbidden);
            }
        }
        Value::Object(map) => {
            if let Some(Value::Object(props)) = map.get_mut("properties") {
                for key in forbidden {
                    props.remove(*key);
                }
            }
            if let Some(Value::Array(req)) = map.get_mut("required") {
                req.retain(|v| v.as_str().is_none_or(|k| !forbidden.contains(&k)));
                if req.is_empty() {
                    map.remove("required");
                }
            }
            for v in map.values_mut() {
                strip_properties_recursive(v, forbidden);
            }
        }
        _ => {}
    }
}

fn project_schema_for_transport(
    schema: &mut Value,
    transport: McpTransport,
    stdio_requires_output_path: bool,
) {
    match transport {
        McpTransport::Http => strip_properties_recursive(schema, HTTP_FORBIDDEN_PROPS),
        McpTransport::Stdio => {
            strip_properties_recursive(schema, STDIO_FORBIDDEN_PROPS);
            if stdio_requires_output_path && let Some(obj) = schema.as_object_mut() {
                if let Some(Value::Object(props)) = obj.get_mut("properties")
                    && let Some(Value::Object(out_prop)) = props.get_mut("output_path")
                {
                    out_prop.insert("type".into(), Value::String("string".into()));
                }
                let req = obj
                    .entry("required".to_string())
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Value::Array(arr) = req
                    && !arr.iter().any(|v| v == "output_path")
                {
                    arr.push(Value::String("output_path".into()));
                }
            }
        }
    }
}

fn build_tool_schema<T: JsonSchema>(flatten_for_wire: bool) -> Value {
    let mut settings = schemars::generate::SchemaSettings::draft07();
    settings.inline_subschemas = true;
    settings.meta_schema = None;
    let generator = schemars::SchemaGenerator::new(settings);
    let schema = generator.into_root_schema_for::<T>();
    let mut val = serde_json::to_value(schema).expect("schemars tool schema serialization");
    normalize_mcp_schema_with_mode(&mut val, flatten_for_wire);
    if let Some(obj) = val.as_object_mut() {
        obj.remove("title");
        obj.remove("definitions");
        obj.entry("properties".to_string())
            .or_insert_with(|| json!({}));
        // `schemars` omits `additionalProperties: false` on structs with `#[serde(flatten)]`, so
        // root tool schemas always pin `additionalProperties: false` alongside
        // `#[serde(deny_unknown_fields)]` for validation and wire parity.
        obj.entry("additionalProperties".to_string())
            .or_insert(Value::Bool(false));
    }
    val
}

fn schema_for_tool<T: JsonSchema>(
    transport: McpTransport,
    stdio_requires_output_path: bool,
) -> Value {
    let mut val = build_tool_schema::<T>(true);
    project_schema_for_transport(&mut val, transport, stdio_requires_output_path);
    val
}

pub(super) fn schema_for_validation<T: JsonSchema>() -> Value {
    build_tool_schema::<T>(false)
}

fn tool_def<T: JsonSchema>(
    transport: McpTransport,
    name: &str,
    description: &str,
    stdio_requires_output_path: bool,
) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": schema_for_tool::<T>(transport, stdio_requires_output_path)
    })
}

pub(super) fn tool_definitions(transport: McpTransport) -> Value {
    Value::Array(vec![
        tool_def::<ImportSourceMcpArgs>(
            transport,
            "import_source",
            "Import a manuscript (.epub, .docx, .html/.xhtml, .md, .txt) or pre-typeset .pdf, or combine ordered literary files via `files` or a Stored batch `.zip` with `combine_mode` and optional `title`.",
            false,
        ),
        tool_def::<AppendManuscriptMcpArgs>(
            transport,
            "append_manuscript",
            "Append a literary manuscript onto the open project in one undoable step without renumbering existing nodes. Unsupported on PDF projects.",
            false,
        ),
        tool_def::<ReplaceManuscriptSourceMcpArgs>(
            transport,
            "replace_manuscript_source",
            "Staged replacement of the open literary manuscript preserving layout, imposition, custom assets, and inserts (`stage` -> `apply` with `stage_id`, `expected_state_version`, `source_digest`, or `discard`). Unsupported on PDF projects.",
            false,
        ),
        tool_def::<InspectStructureArgs>(
            transport,
            "inspect_structure",
            "Return the literary tree, capabilities, physical volume splits, page/spine estimates, undo depth, loaded fonts, and boilerplate candidates.",
            false,
        ),
        tool_def::<GetVolumeSettingsArgs>(
            transport,
            "get_volume_settings",
            "Read current typography, TOC, imposition, and paper caliper settings for a physical volume.",
            false,
        ),
        tool_def::<OrganizeLiteraryMcpArgs>(
            transport,
            "organize_literary",
            "Group contiguous sibling nodes into a container, dissolve a container (`ungroup`), or rename/reclassify a node (`update`).",
            false,
        ),
        tool_def::<SetPhysicalSplitsMcpArgs>(
            transport,
            "set_physical_splits",
            "Partition literary nodes into physical volumes (`explicit` splits or layout-calibrated `auto` split; supports `dry_run` and `expected_state_version`).",
            false,
        ),
        tool_def::<ToggleNodeExcludedArgs>(
            transport,
            "toggle_node_excluded",
            "Exclude a content-bearing literary node from print volumes or restore it into reading order.",
            false,
        ),
        tool_def::<ReadChapterArgs>(
            transport,
            "read_chapter",
            "Read numbered blocks of a literary node; `format: 'markup'` adds canonical inline tags (`<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, `<ruby>`) and `include_inlines` adds AST runs.",
            false,
        ),
        tool_def::<EditTextMcpArgs>(
            transport,
            "edit_text",
            "Proof manuscript text: `edit_block` (plain or canonical `markup`, plus optional `align`), `delete_block`/`delete_blocks`, `replace`, or `smart_typography` (supports `dry_run`, `skip`/`only`, and paged `samples`).",
            false,
        ),
        tool_def::<EmptyArgs>(
            transport,
            "undo",
            "Revert the most recent mutating operation (up to 30 steps).",
            false,
        ),
        tool_def::<EmptyArgs>(
            transport,
            "redo",
            "Reapply the most recently undone operation.",
            false,
        ),
        tool_def::<InspectImagesArgs>(
            transport,
            "inspect_images",
            "List imported illustrations with pixel dimensions, effective print DPI, and low-DPI warnings.",
            false,
        ),
        tool_def::<ConfigureImageArgs>(
            transport,
            "configure_image",
            "Partially update an illustration's placement, grayscale, contrast/brightness, width, DPI cap, framing, or caption.",
            false,
        ),
        tool_def::<ReplaceBookAssetMcpArgs>(
            transport,
            "replace_book_asset",
            "Replace one book illustration (`asset_id`) or run a staged multi-illustration batch (`batch_action`: `stage`, `apply`, `discard`) from a `.zip` or `files` list.",
            false,
        ),
        tool_def::<ExportBookAssetsZipMcpArgs>(
            transport,
            "export_book_assets_zip",
            "Export all book illustrations as a single uncompressed `.zip` with clean, collision-free filenames.",
            true,
        ),
        tool_def::<SetTypographyMcpArgs>(
            transport,
            "set_typography",
            "Update a volume's typography, book pages (`added_pages`), and craft settings, or preview impact with `dry_run: true`.",
            false,
        ),
        tool_def::<SetImpositionMcpArgs>(
            transport,
            "set_imposition",
            "Update physical imposition settings and paper caliper for a volume.",
            false,
        ),
        tool_def::<NudgeTrailingPagesArgs>(
            transport,
            "nudge_trailing_pages",
            "Compute and verify subtle per-chapter leading/tracking nudges to pull back 1-4 line trailing pages (supports `dry_run` and `expected_state_version`).",
            false,
        ),
        tool_def::<PreviewChapterMcpArgs>(
            transport,
            "preview_chapter",
            "Fast 1..=20 page vector SVG or PDF preview of a chapter or named special page (`title_page`, `divider_page`, `end_page`, `added_page`).",
            false,
        ),
        tool_def::<CompileBookMcpArgs>(
            transport,
            "compile_book",
            "Typeset a physical volume through embedded Typst and return page/spine diagnostics, trailing lines, widows/orphans, image DPI warnings, and signature plan.",
            false,
        ),
        tool_def::<ImposePdfMcpArgs>(
            transport,
            "impose_pdf",
            "Impose a compiled volume into a print-ready Folio/Quarto/Octavo/Sextodecimo signature PDF (or per-signature `.zip`).",
            true,
        ),
        tool_def::<ExportTestPrintMcpArgs>(
            transport,
            "export_test_print",
            "Generate a fast 1-page trim reading PDF or 1-sheet imposed test print to check font size, margins, and registration.",
            true,
        ),
        tool_def::<ExportManuscriptMcpArgs>(
            transport,
            "export_manuscript",
            "Export the open literary manuscript as `epub`, `docx`, `markdown` (or `.zip` with images), or a self-contained `typst_bundle` `.zip`. Unsupported on PDF projects.",
            true,
        ),
        tool_def::<CraftPresetMcpArgs>(
            transport,
            "craft_preset",
            "Export or apply a portable `.quire-preset.json` craft recipe (typography, TOC, SHA-256-verified ornaments/initials, imposition, caliper; PDF applies imposition/caliper only).",
            false,
        ),
        tool_def::<GenerateCalibrationSheetMcpArgs>(
            transport,
            "generate_calibration_sheet",
            "Generate a 1-sheet (Front+Back) duplex registration calibration PDF sized to the volume's configured sheet.",
            true,
        ),
        tool_def::<SetMemoryProfileArgs>(
            transport,
            "set_memory_profile",
            "Switch the session's Typst memory/caching profile (`low_memory`, `balanced`, `fast`).",
            false,
        ),
        tool_def::<SetCompileLimitArgs>(
            transport,
            "set_compile_limit",
            "Override the single-volume estimated page compile ceiling (`null` resets default, `0` disables).",
            false,
        ),
        tool_def::<ProjectArchiveMcpArgs>(
            transport,
            "project_archive",
            "Save or load a portable `.quire` project archive (embedding license-permitted OS fonts by default on `save`; `load` replaces the open project and clears undo).",
            false,
        ),
        tool_def::<BookshelfMcpArgs>(
            transport,
            "bookshelf",
            "List, save, open (with optional checkpoint; replaces the open project and clears undo), or delete projects in the local `.quire`-backed Bookshelf.",
            false,
        ),
        tool_def::<LocalAssetsMcpArgs>(
            transport,
            "local_assets",
            "List, install, remove, or re-enable quarantined persistent local fonts (`.ttf`/`.otf`/`.ttc`/`.zip`), initials, ornaments, and full-page artwork.",
            false,
        ),
        tool_def::<GetTracesArgs>(
            transport,
            "get_traces",
            "Export a privacy-safe diagnostic trace bundle (version, loaded fonts, timings, error chains; zero book text or host paths).",
            false,
        ),
    ])
}

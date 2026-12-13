use std::sync::OnceLock;

use schemars::JsonSchema;
use serde_json::{Map, Value, json};

use quire_core::command::{
    ConfigureImageArgs, EmptyArgs, GetTracesArgs, GetVolumeSettingsArgs, InspectImagesArgs,
    InspectStructureArgs, NudgeTrailingPagesArgs, ReadChapterArgs, SetSessionLimitsArgs,
};
use quire_core::session::ApplyReplaceManuscriptArgs;

use super::McpTransport;
use super::args::{
    AppendManuscriptMcpArgs, ApplyAssetBatchMcpArgs, ApplyPresetMcpArgs, AssetIdMcpArgs,
    AutoSplitBooksMcpArgs, CompileBookMcpArgs, DeleteBlocksMcpArgs, DiscardStagedMcpArgs,
    EditBlockMcpArgs, ExportManuscriptMcpArgs, ExportPresetMcpArgs, ExportTestPrintMcpArgs,
    FileOnlyMcpArgs, GenerateCalibrationSheetMcpArgs, GroupNodesMcpArgs, ImportManuscriptsMcpArgs,
    ImportSourceMcpArgs, ImposePdfMcpArgs, NodeRefMcpArgs, OpenFromBookshelfMcpArgs,
    OutputPathMcpArgs, PreviewChapterMcpArgs, ProjectIdMcpArgs, RegisterFontMcpArgs,
    RegisterLocalAssetMcpArgs, RemoveLocalAssetMcpArgs, ReplaceBookAssetMcpArgs,
    ReplaceTextMcpArgs, SaveProjectArchiveMcpArgs, SaveToBookshelfMcpArgs,
    SetExplicitSplitsMcpArgs, SetImpositionMcpArgs, SetTypographyMcpArgs, SmartTypographyMcpArgs,
    SplitAtHeadingMcpArgs, StageAssetBatchMcpArgs, StageReplaceManuscriptMcpArgs,
    UpdateNodeMcpArgs,
};

const HTTP_FORBIDDEN_PROPS: &[&str] = &["path", "output_path", "bundle_path"];

const STDIO_FORBIDDEN_PROPS: &[&str] = &["upload_id", "bundle_upload_id"];

/// Normalizes schemars Draft-07 output into the universal subset supported by every MCP client:
/// - Converts single-string `const` into `{ type: "string", enum: [...] }`.
/// - Collapses `oneOf` of string constants into a plain `{ type: "string", enum: [...] }`.
/// - When `flatten_for_wire` is true, drops `null`, `false`, empty, and repeated object defaults, collapses tagged-object `oneOf` unions (e.g. `DropCapStyle`)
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
                // An omitted optional field already reads as `null`, an unset flag, or empty. An
                // object default that only repeats its properties' own defaults says nothing new.
                let redundant_default = match map.get("default") {
                    Some(Value::Null | Value::Bool(false)) => true,
                    Some(Value::String(s)) => s.is_empty(),
                    Some(Value::Array(a)) => a.is_empty(),
                    Some(Value::Object(d)) => {
                        let props = map.get("properties").and_then(Value::as_object);
                        d.iter().all(|(k, v)| {
                            props.and_then(|p| p.get(k)).and_then(|p| p.get("default")) == Some(v)
                        })
                    }
                    _ => false,
                };
                if redundant_default {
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
        obj.remove("description");
        obj.remove("definitions");
        obj.entry("properties".to_string())
            .or_insert_with(|| json!({}));
    }
    close_object_schemas(&mut val);
    val
}

/// Pins `additionalProperties: false` on every object schema that lists `properties` and leaves
/// it unset (`schemars` omits it on structs with `#[serde(flatten)]` and on structs without
/// `deny_unknown_fields`), so the advertised schema and the validator reject unknown keys at
/// every depth. Map schemas carry no `properties` and stay open.
fn close_object_schemas(val: &mut Value) {
    match val {
        Value::Array(items) => items.iter_mut().for_each(close_object_schemas),
        Value::Object(map) => {
            if map.contains_key("properties") && !map.contains_key("additionalProperties") {
                map.insert("additionalProperties".into(), Value::Bool(false));
            }
            map.values_mut().for_each(close_object_schemas);
        }
        _ => {}
    }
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

pub(super) fn tool_definitions(transport: McpTransport) -> &'static Value {
    static STDIO_TOOLS: OnceLock<Value> = OnceLock::new();
    static HTTP_TOOLS: OnceLock<Value> = OnceLock::new();
    match transport {
        McpTransport::Stdio => STDIO_TOOLS.get_or_init(|| build_tool_definitions(transport)),
        McpTransport::Http => HTTP_TOOLS.get_or_init(|| build_tool_definitions(transport)),
    }
}

fn build_tool_definitions(transport: McpTransport) -> Value {
    Value::Array(vec![
        tool_def::<ImportSourceMcpArgs>(
            transport,
            "import_source",
            "Open one manuscript (.epub, .docx, .html, .md, .txt) or pre-typeset .pdf as a new project.",
            false,
        ),
        tool_def::<ImportManuscriptsMcpArgs>(
            transport,
            "import_manuscripts",
            "Combine ordered literary files into one new project from `files` or a Stored `.zip` bundle (one, not both).",
            false,
        ),
        tool_def::<AppendManuscriptMcpArgs>(
            transport,
            "append_manuscript",
            "Append a literary manuscript to the open project as one undo step. Not for PDF projects.",
            false,
        ),
        tool_def::<StageReplaceManuscriptMcpArgs>(
            transport,
            "stage_replace_manuscript",
            "Stage a new source, keeping layout, imposition, assets, and inserts. Returns `stage_id`, `state_version`, and `source_digest`.",
            false,
        ),
        tool_def::<ApplyReplaceManuscriptArgs>(
            transport,
            "apply_replace_manuscript",
            "Apply a staged manuscript replacement.",
            false,
        ),
        tool_def::<DiscardStagedMcpArgs>(
            transport,
            "discard_staged",
            "Discard a staged manuscript replacement or asset batch.",
            false,
        ),
        tool_def::<InspectStructureArgs>(
            transport,
            "inspect_structure",
            "Return the literary tree, capabilities, volume splits, page/spine estimates, undo depth, fonts, and boilerplate.",
            false,
        ),
        tool_def::<GetVolumeSettingsArgs>(
            transport,
            "get_volume_settings",
            "Read a volume's typography, TOC, imposition, and caliper settings.",
            false,
        ),
        tool_def::<GroupNodesMcpArgs>(
            transport,
            "group_nodes",
            "Group sibling nodes under a new container node.",
            false,
        ),
        tool_def::<NodeRefMcpArgs>(
            transport,
            "ungroup_node",
            "Dissolve a container node, keeping its children.",
            false,
        ),
        tool_def::<UpdateNodeMcpArgs>(
            transport,
            "update_node",
            "Set at least one of a node's title, kind, or print exclusion as one undo step.",
            false,
        ),
        tool_def::<NodeRefMcpArgs>(
            transport,
            "merge_with_previous",
            "Merge a chapter onto the end of its preceding sibling.",
            false,
        ),
        tool_def::<SplitAtHeadingMcpArgs>(
            transport,
            "split_chapter_at_heading",
            "Split a chapter into two at a heading block.",
            false,
        ),
        tool_def::<SetExplicitSplitsMcpArgs>(
            transport,
            "set_explicit_splits",
            "Partition nodes into physical volumes.",
            false,
        ),
        tool_def::<AutoSplitBooksMcpArgs>(
            transport,
            "auto_split_books",
            "Split the book into volumes of about `target_pages` each.",
            false,
        ),
        tool_def::<ReadChapterArgs>(
            transport,
            "read_chapter",
            "Read numbered blocks of a node; `format: 'markup'` adds inline tags.",
            false,
        ),
        tool_def::<EditBlockMcpArgs>(
            transport,
            "edit_block",
            "Rewrite one block's text (plain or markup) and/or alignment.",
            false,
        ),
        tool_def::<DeleteBlocksMcpArgs>(
            transport,
            "delete_blocks",
            "Delete blocks from one node as one undo step.",
            false,
        ),
        tool_def::<ReplaceTextMcpArgs>(
            transport,
            "replace_text",
            "Find and replace text across the book or `scope_node_ids`.",
            false,
        ),
        tool_def::<SmartTypographyMcpArgs>(
            transport,
            "smart_typography",
            "Apply smart quotes, dashes, ellipses, and spacing rules.",
            false,
        ),
        tool_def::<EmptyArgs>(
            transport,
            "undo",
            "Revert the last change (up to 30 steps).",
            false,
        ),
        tool_def::<EmptyArgs>(transport, "redo", "Reapply the last undone change.", false),
        tool_def::<InspectImagesArgs>(
            transport,
            "inspect_images",
            "List illustrations with pixel size, print DPI, and low-DPI warnings.",
            false,
        ),
        tool_def::<ConfigureImageArgs>(
            transport,
            "configure_image",
            "Patch an illustration's placement, tone, width, DPI cap, framing, or caption.",
            false,
        ),
        tool_def::<ReplaceBookAssetMcpArgs>(
            transport,
            "replace_book_asset",
            "Replace one book illustration.",
            false,
        ),
        tool_def::<StageAssetBatchMcpArgs>(
            transport,
            "stage_asset_batch",
            "Stage replacement images from `files` or one `.zip` (not both); returns matched rows and `batch_id`.",
            false,
        ),
        tool_def::<ApplyAssetBatchMcpArgs>(
            transport,
            "apply_asset_batch",
            "Apply a staged illustration batch.",
            false,
        ),
        tool_def::<OutputPathMcpArgs>(
            transport,
            "export_book_assets_zip",
            "Export all illustrations as one uncompressed `.zip`.",
            true,
        ),
        tool_def::<SetTypographyMcpArgs>(
            transport,
            "set_typography",
            "Update a volume's typography, added pages, and craft settings.",
            false,
        ),
        tool_def::<SetImpositionMcpArgs>(
            transport,
            "set_imposition",
            "Update a volume's imposition and paper caliper.",
            false,
        ),
        tool_def::<NudgeTrailingPagesArgs>(
            transport,
            "nudge_trailing_pages",
            "Pull back 1-4 line trailing pages with small leading/tracking nudges.",
            false,
        ),
        tool_def::<PreviewChapterMcpArgs>(
            transport,
            "preview_chapter",
            "Render 1-20 pages of a chapter or special page as SVG or PDF.",
            false,
        ),
        tool_def::<CompileBookMcpArgs>(
            transport,
            "compile_book",
            "Typeset a volume; returns page, spine, widow, DPI, and signature diagnostics.",
            false,
        ),
        tool_def::<ImposePdfMcpArgs>(
            transport,
            "impose_pdf",
            "Impose a volume into a print-ready signature PDF (or per-signature `.zip`).",
            true,
        ),
        tool_def::<ExportTestPrintMcpArgs>(
            transport,
            "export_test_print",
            "Generate a 1-page trim PDF or 1-sheet imposed test print.",
            true,
        ),
        tool_def::<ExportManuscriptMcpArgs>(
            transport,
            "export_manuscript",
            "Export the literary manuscript as `epub`, `docx`, `markdown`, or `typst_bundle`. Not for PDF projects.",
            true,
        ),
        tool_def::<ExportPresetMcpArgs>(
            transport,
            "export_preset",
            "Export a volume's craft settings as a `.quire-preset.json` recipe.",
            false,
        ),
        tool_def::<ApplyPresetMcpArgs>(
            transport,
            "apply_preset",
            "Apply a `.quire-preset.json` from `preset_json` or a file (not both). PDF projects: imposition and caliper only.",
            false,
        ),
        tool_def::<GenerateCalibrationSheetMcpArgs>(
            transport,
            "generate_calibration_sheet",
            "Generate a duplex registration calibration sheet PDF.",
            true,
        ),
        tool_def::<SetSessionLimitsArgs>(
            transport,
            "set_session_limits",
            "Set the memory profile and/or compile page cap; omit both to read them.",
            false,
        ),
        tool_def::<SaveProjectArchiveMcpArgs>(
            transport,
            "save_project_archive",
            "Save the project as a portable `.quire` archive.",
            true,
        ),
        tool_def::<FileOnlyMcpArgs>(
            transport,
            "load_project_archive",
            "Open a `.quire` archive, replacing the project and clearing undo.",
            false,
        ),
        tool_def::<EmptyArgs>(
            transport,
            "list_bookshelf",
            "List Bookshelf projects and checkpoints.",
            false,
        ),
        tool_def::<SaveToBookshelfMcpArgs>(
            transport,
            "save_to_bookshelf",
            "Save the open project to the Bookshelf.",
            false,
        ),
        tool_def::<OpenFromBookshelfMcpArgs>(
            transport,
            "open_from_bookshelf",
            "Open a Bookshelf project, replacing the project and clearing undo.",
            false,
        ),
        tool_def::<ProjectIdMcpArgs>(
            transport,
            "delete_from_bookshelf",
            "Delete a Bookshelf project.",
            false,
        ),
        tool_def::<EmptyArgs>(
            transport,
            "list_local_assets",
            "List the local font, initial, ornament, and page-art library.",
            false,
        ),
        tool_def::<RegisterFontMcpArgs>(
            transport,
            "register_font",
            "Install a font (`.ttf`, `.otf`, `.ttc`, or `.zip`) into the local library.",
            false,
        ),
        tool_def::<RegisterLocalAssetMcpArgs>(
            transport,
            "register_local_asset",
            "Install an initial, ornament, or page image into the local library.",
            false,
        ),
        tool_def::<RemoveLocalAssetMcpArgs>(
            transport,
            "remove_local_asset",
            "Remove a local library asset.",
            false,
        ),
        tool_def::<AssetIdMcpArgs>(
            transport,
            "reenable_font",
            "Re-enable a quarantined local font.",
            false,
        ),
        tool_def::<GetTracesArgs>(
            transport,
            "get_traces",
            "Export a privacy-safe diagnostic trace bundle (no book text or host paths).",
            false,
        ),
    ])
}

use schemars::JsonSchema;
use serde_json::{Map, Value, json};

use quire_core::command::{
    ConfigureImageArgs, EditTextMcpArgs, EmptyArgs, GetTracesArgs, GetVolumeSettingsArgs,
    InspectImagesArgs, InspectStructureArgs, NudgeTrailingPagesArgs, OrganizeLiteraryMcpArgs,
    ReadChapterArgs, SetCompileLimitArgs, SetMemoryProfileArgs, SetPhysicalSplitsMcpArgs,
    ToggleNodeExcludedArgs,
};

use super::args::{
    AppendManuscriptMcpArgs, BookshelfMcpArgs, CompileBookMcpArgs, CraftPresetMcpArgs,
    ExportBookAssetsZipMcpArgs, ExportManuscriptMcpArgs, ExportTestPrintMcpArgs,
    GenerateCalibrationSheetMcpArgs, ImportSourceMcpArgs, ImposePdfMcpArgs, LocalAssetsMcpArgs,
    PreviewChapterMcpArgs, ProjectArchiveMcpArgs, ReplaceBookAssetMcpArgs,
    ReplaceManuscriptSourceMcpArgs, SetImpositionMcpArgs, SetTypographyMcpArgs,
};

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
    }
    val
}

fn schema_for_tool<T: JsonSchema>() -> Value {
    build_tool_schema::<T>(true)
}

pub(super) fn schema_for_validation<T: JsonSchema>() -> Value {
    build_tool_schema::<T>(false)
}

fn tool_def<T: JsonSchema>(name: &str, description: &str) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": schema_for_tool::<T>()
    })
}

pub(super) fn tool_definitions() -> Value {
    Value::Array(vec![
        tool_def::<ImportSourceMcpArgs>(
            "import_source",
            "Import a source book file (.epub, .docx, .html/.xhtml, .md, or .txt for full typesetting, or .pdf for direct signature imposition), OR combine multiple literary manuscript files in order using `files` (or a Stored `.zip` batch via `bundle_upload_id` / stdio-only `bundle_path`) with `combine_mode` and optional `title`. Over stdio pass `path` or `base64_data` + `filename`; over HTTP (`quire serve`) pass `upload_id` (from POST /api/upload) or `base64_data` + `filename` (host paths are disabled over HTTP). Returns literary structure (for manuscripts) or PDF page geometry (for PDF).",
        ),
        tool_def::<AppendManuscriptMcpArgs>(
            "append_manuscript",
            "Append a literary manuscript file (.epub, .docx, .html/.xhtml, .md, or .txt) onto the active literary project without renumbering any pre-existing NodeId or layout binding, in one undoable step. Optionally target a physical volume via `target_volume_id` or create a new physical volume via `new_volume_title`. Unsupported on pre-typeset PDF projects.",
        ),
        tool_def::<ReplaceManuscriptSourceMcpArgs>(
            "replace_manuscript_source",
            "Two-phase staged replacement of the open literary manuscript (.epub, .docx, .html/.xhtml, .md, or .txt) while preserving typography, imposition, custom assets, fonts, and binder inserts. Call `action: 'stage'` with the replacement file and migration options (`preserve_nudges`, `image_conflict_policy`, `chrome_asset_policy`) to inspect the exact dry-run plan, then commit with `action: 'apply'` passing ONLY `stage_id`, `expected_state_version`, and `source_digest` (or cancel with `action: 'discard'`). Over HTTP, pass `upload_id` or `base64_data`; host `path` is stdio-only. Unsupported on pre-typeset PDF projects.",
        ),
        tool_def::<InspectStructureArgs>(
            "inspect_structure",
            "Inspect the active project's literary tree, capabilities, physical volume splits, layout-aware page & spine estimates, undo depth, loaded fonts, and boilerplate candidates.",
        ),
        tool_def::<GetVolumeSettingsArgs>(
            "get_volume_settings",
            "Read the exact current typography, TOC, imposition, and paper caliper settings for a physical volume.",
        ),
        tool_def::<OrganizeLiteraryMcpArgs>(
            "organize_literary",
            "Group contiguous sibling nodes into literary containers (volume, part, book), dissolve a container (`ungroup`), or rename/reclassify a node without altering physical splits.",
        ),
        tool_def::<SetPhysicalSplitsMcpArgs>(
            "set_physical_splits",
            "Partition literary nodes into physical bindable books (`explicit` splits with optional `subtitle_pattern`, or `auto` split calibrated against active Typst layout; `respect_containers: true` packs whole literary groups up to `target_pages`). Pass `dry_run: true` to preview per-book estimates, per-leaf weights/groups, and suggestions without mutating state, and pass `expected_state_version` on apply to guard against stale previews.",
        ),
        tool_def::<ToggleNodeExcludedArgs>(
            "toggle_node_excluded",
            "Exclude a content-bearing literary node (chapter, front matter, back matter, or container intro prose) from physical print volumes, or restore an excluded node back into reading order. Empty container nodes are rejected.",
        ),
        tool_def::<ReadChapterArgs>(
            "read_chapter",
            "Read numbered blocks (paragraphs, headings, tables, images, scene breaks) of a literary node for inspection and targeted editing. Pass `format: \"markup\"` to include lossless canonical inline markup (`<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, `<ruby>BASE<rt>RT</rt></ruby>`) alongside plain `text`, and `include_inlines: true` for structured inline AST runs.",
        ),
        tool_def::<EditTextMcpArgs>(
            "edit_text",
            "Edit a block (`edit_block`: plain text or lossless canonical `format: \"markup\"` with `<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, `<ruby>BASE<rt>RT</rt></ruby>`, plus optional semantic `align`: `inherit`|`left`|`center`|`right`; plain `text` displays footnotes as ` [...]` and edits strictly inside `[...]` preserve `<fn>`, while crossing formatting/ruby/bracket boundaries flattens them with a warning unless `format: \"markup\"` is used; newlines in plain mode are rejected with `plain_newline_unsupported`; editing a source caption masked by an active `caption_override` or a hidden image succeeds with a warning), delete one or multiple boilerplate blocks (`delete_block`/`delete_blocks`), run find/replace (`dry_run`, `include_titles`, `whole_word`, `skip`, `only`), or run craft smart-typography cleanup (`dry_run: true` previews; `rules`, `skip`, `only` filter changes). Find/replace and smart typography also rewrite active non-empty `caption_override` entries on visible images, skip masked or hidden image captions symmetrically, and reject oversized block or caption replacements on both dry-run and apply. Reports carry true totals (`replacements`, or `substitutions` plus `by_rule` and `first_sample_by_rule`), `by_node` counts in reading order (`is_container` marks parent sums), and `samples`: changed blocks with every change in context (`segments` with `ordinal`/`plain_start`/`plain_end`/`marks`, `location_kind`, `count`, `rules`). Page samples per chapter with `samples: { node_id, offset, limit, block_start, block_end }`.",
        ),
        tool_def::<EmptyArgs>(
            "undo",
            "Revert the most recent mutating text, structure, split, typography, imposition, image, or nudge operation (up to 30 steps).",
        ),
        tool_def::<EmptyArgs>("redo", "Reapply the most recently undone operation."),
        tool_def::<InspectImagesArgs>(
            "inspect_images",
            "List all imported images with pixel dimensions, effective print DPI at current trim/margins, and low-DPI warnings.",
        ),
        tool_def::<ConfigureImageArgs>(
            "configure_image",
            "Partially update an image's print placement, B&W laser grayscale conversion, contrast/brightness levels, width_percent, natural-size DPI cap, or caption. Omitted fields keep their current values; unknown fields are rejected.",
        ),
        tool_def::<ReplaceBookAssetMcpArgs>(
            "replace_book_asset",
            "Replace one book illustration asset (`asset_id` + input) or run a staged multi-illustration batch (`batch_action`: `stage`, `apply`, `discard`) from either a `.zip` archive or `files` list, applying matched replacements in one undo step with live DPI recomputation and `expected_state_version` guard. Over stdio pass `path` or `base64_data`; over HTTP (`quire serve`) pass `upload_id` (from POST /api/upload) or `base64_data` (host `path` is disabled over HTTP).",
        ),
        tool_def::<ExportBookAssetsZipMcpArgs>(
            "export_book_assets_zip",
            "Export all book illustrations in the active EPUB project as a single uncompressed `.zip` archive with clean, collision-free filenames. Over HTTP (`quire serve`), omit `write_path` and use the returned `download_url`.",
        ),
        tool_def::<SetTypographyMcpArgs>(
            "set_typography",
            "Update a physical volume's typography, book pages (`added_pages`), and craft layout settings, or preview estimated page/blank impact with `dry_run: true` and optional `expected_state_version`. Returns the full updated VolumeSettingsView (or TypographyPreviewReport on dry_run). Unknown fields are strictly rejected.",
        ),
        tool_def::<SetImpositionMcpArgs>(
            "set_imposition",
            "Update physical imposition settings for a volume and return updated VolumeSettingsView. Unknown fields are strictly rejected.",
        ),
        tool_def::<NudgeTrailingPagesArgs>(
            "nudge_trailing_pages",
            "Explicit, reversible helper that computes subtle per-chapter leading (0..=1.2 pt) and tracking (0..=0.025 em) overrides for chapters ending with 1-4 trailing lines, re-compiles to verify exact impact, drops no-op overrides, and supports `dry_run: true` and `expected_state_version`.",
        ),
        tool_def::<PreviewChapterMcpArgs>(
            "preview_chapter",
            "Fast single-chapter or named special-page (`page_kind`: `title_page`, `divider_page`, `end_page`, or `added_page` with `added_page_id`) preview (default: first chapter of volume, 1..=20 pages) using the volume's exact typography settings. Exports vector SVGs (default, ideal for instant visual checks) or a compact preview PDF without compiling the whole book.",
        ),
        tool_def::<CompileBookMcpArgs>(
            "compile_book",
            "Typeset a physical volume through embedded Rust Typst and return exact pages, blank verso pages, spine thickness, short 1-4 line trailing chapter pages, layout warnings (missing fonts, overfull lines, thick spine), verified widows/orphans, image DPI warnings, signature plan, and HTTP `reading_pdf_download_url`.",
        ),
        tool_def::<ImposePdfMcpArgs>(
            "impose_pdf",
            "Impose a compiled physical volume into a print-ready vector Folio/Quarto/Octavo/Sextodecimo signature PDF (with scale_factor and warnings if trim pages are scaled). Pass optional 1-based `signature_index` to export a single signature. Over HTTP (`quire serve`), omit `output_path` and use the returned `download_url`.",
        ),
        tool_def::<ExportTestPrintMcpArgs>(
            "export_test_print",
            "Generate a fast 1-page trim-size reading PDF or 1-sheet physically imposed test print PDF to check paper grain, font size, margins, and registration before printing a full book.",
        ),
        tool_def::<ExportManuscriptMcpArgs>(
            "export_manuscript",
            "Export the active literary manuscript as a clean EPUB 3.3 (`epub`), styled Word/Affinity `.docx` (`docx`), clean Markdown (`.md` or `.zip` with `images/*`, `markdown`), or a self-contained Typst source bundle `.zip` (`typst_bundle`, always targeting one physical volume). Honors image caption overrides and omits hidden illustrations by default (`include_hidden_images: false`). Over HTTP (`quire serve`), omit `output_path` and use the returned `download_url`. Unsupported on pre-typeset PDF projects.",
        ),
        tool_def::<CraftPresetMcpArgs>(
            "craft_preset",
            "Export or apply a portable `.quire-preset.json` craft recipe (trim, margins, typography, TOC, content-verified custom ornaments/drop caps via SHA-256, imposition, and paper caliper) scrubbed of book-specific node IDs and excluding text/page direction unless opted in. Works on both literary and pre-typeset PDF projects (on PDF, apply updates imposition and paper caliper only). Over HTTP, `export` returns `preset_json` + `download_url` and `apply` accepts `preset_json` or `upload_id`; host `path`/`output_path` are stdio-only.",
        ),
        tool_def::<GenerateCalibrationSheetMcpArgs>(
            "generate_calibration_sheet",
            "Generate a 1-sheet (2-page Front+Back) duplex alignment calibration PDF sized to the volume's configured sheet size (default A4) with graduated 0.5mm BACK crosshairs (±10mm) and asymmetric flip-edge check wedges. Returns `download_url` over HTTP.",
        ),
        tool_def::<SetMemoryProfileArgs>(
            "set_memory_profile",
            "Switch the session's Typst memory/caching profile (`low_memory`, `balanced`, or `fast`).",
        ),
        tool_def::<SetCompileLimitArgs>(
            "set_compile_limit",
            "Override the single-volume estimated page compile ceiling (`null` resets to profile default, `0` disables the ceiling, positive integer raises the cap).",
        ),
        tool_def::<ProjectArchiveMcpArgs>(
            "project_archive",
            "Save or load a portable single-file `.quire` project archive. By default `save` embeds referenced non-bundled native system fonts permitted by OpenType `OS/2.fsType` (`include_system_fonts: false` omits them for same-machine snapshots) and returns `warnings` and `structured_warnings` when a system font cannot be embedded. Over HTTP, `save` returns `download_url` and `load` accepts `upload_id` or `base64_data` (host `path` is stdio-only). Loading an archive replaces the active session project and clears the in-memory undo/redo stack.",
        ),
        tool_def::<BookshelfMcpArgs>(
            "bookshelf",
            "Persist, list, resume, roll back checkpoints, or delete book projects in the local `.quire`-backed Bookshelf so work survives restarts without losing edits. Opening a project or checkpoint replaces the active session project and clears the in-memory undo/redo stack.",
        ),
        tool_def::<LocalAssetsMcpArgs>(
            "local_assets",
            "List, install, or remove persistent local fonts (`register_font` accepts `.ttf`, `.otf`, `.ttc`, or `.zip` font archives), woodcut initials, ornaments, and custom full-page artwork in the local Quire asset library. Saved initials, ornaments, and pages load automatically into new projects by `asset_id`. Pass exactly one input: over stdio `path` or `base64_data` (+ `filename`), over HTTP `upload_id` or `base64_data` (+ `filename`).",
        ),
        tool_def::<GetTracesArgs>(
            "get_traces",
            "Export a privacy-safe diagnostic trace bundle (Quire version, target, loaded fonts, project counts/settings, and recent operation timings & error cause chains, with zero book text or file paths) for debugging and bug reports.",
        ),
    ])
}

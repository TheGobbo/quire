use std::fs;
use std::sync::Arc;

use serde_json::json;

use crate::files::FileStore;
use crate::host::HostServices;
use crate::mcp::{HttpContext, McpServer};

use super::encode_base64;

#[test]
fn mixed_pdf_previews_use_the_same_reference_trim_as_the_print_marks() {
    use std::fmt::Write;
    let (tmp, host) = super::temp_mcp_host("mixed-trim");
    let mut srv = McpServer::with_host(host, false);
    for cover in ["600 420", "300 840", "600 840"] {
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (i, body) in [
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>".into(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {cover}] >>"),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 420] >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 420] >>".into(),
        ]
        .into_iter()
        .enumerate()
        {
            offsets.push(pdf.len());
            writeln!(pdf, "{} 0 obj\n{body}\nendobj", i + 1).unwrap();
        }
        let xref = pdf.len();
        pdf.push_str("xref\n0 6\n0000000000 65535 f \n");
        for offset in offsets {
            writeln!(pdf, "{offset:010} 00000 n ").unwrap();
        }
        writeln!(
            pdf,
            "trailer\n<< /Root 1 0 R /Size 6 >>\nstartxref\n{xref}\n%%EOF"
        )
        .unwrap();
        let imported = srv
            .dispatch_tool(
                "import_source",
                &json!({
                    "filename":"book.pdf", "base64_data":encode_base64(pdf.as_bytes())
                }),
                None,
            )
            .unwrap();
        assert_eq!(imported["pdf_source"]["mixed_page_sizes"], true);
        let settings = srv
            .dispatch_tool("get_volume_settings", &json!({}), None)
            .unwrap();
        let preview = srv
            .dispatch_tool("preview_imposition", &json!({}), None)
            .unwrap();
        assert_eq!(preview["total_pages_estimated"], false);
        assert_eq!(preview["summary"], settings["imposition_summary"]);
    }
    let _ = fs::remove_dir_all(tmp);
}

#[test]
fn mcp_import_pdf_guards_epub_tools_imposes_and_persists_to_bookshelf() {
    let tmp = std::env::temp_dir().join(format!("quire-mcp-pdf-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let host = Arc::new(HostServices::with_data_root(tmp.clone()));

    // Reuse the calibration PDF generator as a clean 2-page real PDF input.
    let pdf_bytes = quire_core::impose::generate_calibration_sheet_pdf(
        &quire_core::impose::ImpositionSpec::default(),
    )
    .unwrap();
    let b64 = encode_base64(&pdf_bytes);

    let mut srv = McpServer::with_host(Arc::clone(&host), false);

    // Fake .pdf without %PDF- magic is rejected cleanly.
    let bad = srv.dispatch_tool(
        "import_source",
        &json!({ "base64_data": encode_base64(b"not a pdf"), "filename": "bad.pdf" }),
        None,
    );
    assert!(bad.is_err());

    // Symmetric sniffing: PDF bytes renamed .epub or .quire are rejected cleanly,
    // and ZIP/EPUB bytes renamed .pdf or .quire are rejected cleanly.
    let pdf_as_epub = srv
        .dispatch_tool(
            "import_source",
            &json!({ "base64_data": b64, "filename": "disguised.epub" }),
            None,
        )
        .expect_err("PDF renamed .epub must fail");
    assert!(pdf_as_epub.contains("named .epub"));
    let pdf_as_quire = srv
        .dispatch_tool(
            "import_source",
            &json!({ "base64_data": b64, "filename": "disguised.quire" }),
            None,
        )
        .expect_err("PDF renamed .quire must fail");
    assert!(pdf_as_quire.contains("named .quire"));
    let zip_as_pdf = srv
        .dispatch_tool(
            "import_source",
            &json!({ "base64_data": encode_base64(b"PK\x03\x04\x14\x00\x00\x00"), "filename": "disguised.pdf" }),
            None,
        )
        .expect_err("ZIP/EPUB renamed .pdf must fail");
    assert!(zip_as_pdf.contains("named .pdf"));

    // Real PDF rejects non-auto `structure_policy` cleanly with `UnsupportedForPdf`.
    let pdf_policy_err = srv
        .dispatch_tool(
            "import_source",
            &json!({
                "base64_data": b64,
                "filename": "pamphlet_draft.pdf",
                "structure_policy": "h1_chapters"
            }),
            None,
        )
        .expect_err("non-auto structure_policy on PDF must fail");
    assert_eq!(
        pdf_policy_err.structured.code,
        quire_core::error::ErrorCode::UnsupportedForPdf.as_str()
    );

    let guarded_preview = json!({
        "patch": { "end_page_title": "終章" },
        "dry_run": true,
        "expected_state_version": 999
    });
    let no_book = srv
        .dispatch_tool("set_typography", &guarded_preview, None)
        .expect_err("a revision cannot make an empty session editable");
    assert_eq!(no_book.structured.code, "no_project");

    // Real PDF imports with source_kind = "pdf".
    let report = srv
        .dispatch_tool(
            "import_source",
            &json!({ "base64_data": b64, "filename": "pamphlet_draft.pdf" }),
            None,
        )
        .expect("import pdf via mcp");
    assert_eq!(report["source_kind"], "pdf");
    assert_eq!(report["capabilities"]["can_impose"], true);
    assert_eq!(report["capabilities"]["can_typeset"], false);
    assert_eq!(report["title"], "pamphlet draft");
    assert_eq!(report["pdf_source"]["page_count"], 2);

    // EPUB-only tools return an explicit UnsupportedForPdf structured error.
    let typo_err = srv
        .dispatch_tool(
            "set_typography",
            &json!({ "volume_id": 1, "patch": { "font_size_pt": 11.0 } }),
            None,
        )
        .expect_err("set_typography must fail on PDF");
    assert!(typo_err.contains("only available for manuscript"));
    assert_eq!(
        typo_err.structured.code,
        quire_core::error::ErrorCode::UnsupportedForPdf.as_str()
    );
    // EPUB-only dry-run, batch-asset, and added-page modes also fail cleanly with UnsupportedForPdf.
    let typo_dry_err = srv
        .dispatch_tool(
            "set_typography",
            &json!({ "volume_id": 1, "patch": { "include_end_page": true }, "dry_run": true }),
            None,
        )
        .expect_err("set_typography dry_run must fail on PDF");
    assert_eq!(
        typo_dry_err.structured.code,
        quire_core::error::ErrorCode::UnsupportedForPdf.as_str()
    );
    let guarded_err = srv
        .dispatch_tool("set_typography", &guarded_preview, None)
        .expect_err("a revision cannot make a PDF editable");
    assert_eq!(guarded_err.structured.code, typo_dry_err.structured.code);
    let batch_err = srv
        .dispatch_tool("stage_asset_batch", &json!({ "files": [] }), None)
        .expect_err("stage_asset_batch must fail on PDF");
    assert_eq!(
        batch_err.structured.code,
        quire_core::error::ErrorCode::UnsupportedForPdf.as_str()
    );
    let added_prev_err = srv
        .dispatch_tool(
            "preview_chapter",
            &json!({ "volume_id": 1, "page_kind": "added_page", "added_page_id": "ded-1" }),
            None,
        )
        .expect_err("preview_chapter added_page must fail on PDF");
    assert_eq!(
        added_prev_err.structured.code,
        quire_core::error::ErrorCode::UnsupportedForPdf.as_str()
    );
    let merge_err = srv
        .dispatch_tool("merge_with_previous", &json!({ "node_id": 1 }), None)
        .expect_err("merge_with_previous must fail on PDF");
    assert_eq!(
        merge_err.structured.code,
        quire_core::error::ErrorCode::UnsupportedForPdf.as_str()
    );
    assert!(
        merge_err
            .structured
            .message
            .contains("'merge_with_previous'"),
        "expected MCP tool name in UnsupportedForPdf error, got: {}",
        merge_err.structured.message
    );
    let split_err = srv
        .dispatch_tool(
            "split_chapter_at_heading",
            &json!({ "node_id": 1, "block_index": 0 }),
            None,
        )
        .expect_err("split_at_heading must fail on PDF");
    assert_eq!(
        split_err.structured.code,
        quire_core::error::ErrorCode::UnsupportedForPdf.as_str()
    );
    assert!(
        split_err
            .structured
            .message
            .contains("'split_chapter_at_heading'"),
        "expected MCP tool name in UnsupportedForPdf error, got: {}",
        split_err.structured.message
    );
    let group_err = srv
        .dispatch_tool(
            "group_nodes",
            &json!({ "kind": "part", "title": "Part I", "member_ids": [1] }),
            None,
        )
        .expect_err("group_nodes must fail on PDF");
    assert_eq!(
        group_err.structured.code,
        quire_core::error::ErrorCode::UnsupportedForPdf.as_str()
    );
    assert!(
        group_err.structured.message.contains("'group_nodes'"),
        "expected MCP tool name in UnsupportedForPdf error, got: {}",
        group_err.structured.message
    );

    // Imposition + compile + bookshelf save/reopen succeed cleanly.
    let imp = srv
        .dispatch_tool(
            "set_imposition",
            &json!({ "volume_id": 1, "patch": { "page_direction": "rtl" } }),
            None,
        )
        .expect("set_imposition rtl on pdf");
    assert_eq!(imp["imposition"]["page_direction"], "rtl");

    let diag = srv
        .dispatch_tool("compile_book", &json!({ "volume_id": 1 }), None)
        .expect("compile_book on pdf");
    assert_eq!(diag["total_pages"], 2);

    let imposed_path = tmp.join("imposed.pdf");
    let imposed = srv
        .dispatch_tool(
            "impose_pdf",
            &json!({ "volume_id": 1, "output_path": imposed_path.to_str().unwrap() }),
            None,
        )
        .expect("impose_pdf on pdf");
    assert_eq!(imposed["output_pdf_pages"], 2);
    assert!(fs::read(&imposed_path).unwrap().starts_with(b"%PDF-"));

    let saved = srv
        .dispatch_tool("save_to_bookshelf", &json!({}), None)
        .expect("save pdf to bookshelf");
    assert_eq!(saved["source_kind"], "pdf");
    assert_eq!(saved["page_count"], 2);

    let mut srv2 = McpServer::with_host(Arc::clone(&host), false);
    let reopened = srv2
        .dispatch_tool(
            "open_from_bookshelf",
            &json!({ "project_id": saved["project_id"].as_str().unwrap() }),
            None,
        )
        .expect("reopen pdf from bookshelf");
    assert_eq!(reopened["source_kind"], "pdf");
    assert_eq!(reopened["pdf_source"]["page_count"], 2);

    // Importing a second project with the same derived title must NOT overwrite the first.
    let mut srv3 = McpServer::with_host(Arc::clone(&host), false);
    srv3.dispatch_tool(
        "import_source",
        &json!({ "base64_data": b64, "filename": "pamphlet_draft.pdf" }),
        None,
    )
    .unwrap();
    let saved2 = srv3
        .dispatch_tool("save_to_bookshelf", &json!({}), None)
        .expect("second save with colliding title");
    assert_ne!(saved2["project_id"], saved["project_id"]);
    assert_eq!(saved2["project_id"], "pamphlet-draft-2");

    // Apostrophe filename rejection must never leak fragments into privacy-safe traces.
    let bad_apostrophe = srv3.dispatch_tool(
        "import_source",
        &json!({
            "base64_data": encode_base64(b"not a pdf"),
            "filename": "O'Brien's Secret Diary.pdf"
        }),
        None,
    );
    assert!(bad_apostrophe.is_err());
    let traces = srv3
        .dispatch_tool("get_traces", &json!({}), None)
        .expect("get_traces")
        .to_string();
    assert!(
        !traces.contains("Brien") && !traces.contains("Diary"),
        "trace leaked filename fragment: {traces}"
    );

    // Unnamed base64 PDF gets "Untitled PDF" instead of "book.epub".
    let unnamed = srv3
        .dispatch_tool("import_source", &json!({ "base64_data": b64 }), None)
        .expect("import unnamed base64 pdf");
    assert_eq!(unnamed["title"], "Untitled PDF");

    // Repeated compile_book over HTTP reuses one FileStore token for PDF source bytes.
    let store = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:9999".into(),
        session_id: "quire-test".into(),
        files: store.clone(),
        skip_file_output: false,
    };
    let c1 = srv3
        .dispatch_tool("compile_book", &json!({ "volume_id": 1 }), Some(&http_ctx))
        .expect("first http compile");
    let c2 = srv3
        .dispatch_tool("compile_book", &json!({ "volume_id": 1 }), Some(&http_ctx))
        .expect("second http compile");
    assert_eq!(
        c1["download_url"], c2["download_url"],
        "PDF compile_book must reuse cached FileStore token"
    );
    store.cleanup();

    // Non-ASCII base64_data must return a clean error instead of panicking on UTF-8 slice boundary.
    let non_ascii_b64 = srv3.handle_message(
        r#"{"jsonrpc":"2.0","id":99,"method":"tools/call","params":{"name":"import_source","arguments":{"base64_data":"日本"}}}"#,
        None,
    );
    let resp = non_ascii_b64.expect("json-rpc response");
    assert_eq!(resp["result"]["isError"], true);

    let _ = fs::remove_dir_all(&tmp);
}

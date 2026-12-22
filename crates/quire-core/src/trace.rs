use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::error::collect_error_causes;
use crate::impose::ImpositionSpec;
use crate::model::{
    ChapterHeadingStyle, ChapterStart, DropCapStyle, LayoutSpec, PageDirection, PageNumberPosition,
    Project, QUIRE_VERSION, SourceKind, TextDirection, TocConfig, TocStyle,
};

/// Default ring-buffer capacity for structured session trace events.
pub const DEFAULT_TRACE_CAPACITY: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceLevel {
    Info,
    Warn,
    Error,
}

/// A single structured operation record stored in the in-memory ring buffer.
/// Never stores raw book text, titles, or unredacted filesystem paths.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceEvent {
    pub seq: u64,
    pub op: String,
    pub level: TraceLevel,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<f64>,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<String>,
}

/// Privacy-safe allowlist summary of TOC settings (omits custom `toc.title` text).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TocDiagnosticSummary {
    pub enabled: bool,
    pub style: TocStyle,
    pub depth: u8,
    pub title_chars: usize,
}

impl From<&TocConfig> for TocDiagnosticSummary {
    fn from(toc: &TocConfig) -> Self {
        Self {
            enabled: toc.enabled,
            style: toc.style,
            depth: toc.depth,
            title_chars: toc.title.chars().count(),
        }
    }
}

/// Privacy-safe allowlist summary of typography layout settings (omits custom strings & asset IDs).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayoutDiagnosticSummary {
    pub trim_width_mm: f64,
    pub trim_height_mm: f64,
    pub margin_inner_mm: f64,
    pub margin_outer_mm: f64,
    pub margin_top_mm: f64,
    pub margin_bottom_mm: f64,
    pub font_size_pt: f64,
    pub leading_pt: f64,
    pub indent_em: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub text_direction: TextDirection,
    pub page_direction: PageDirection,
    pub chapter_start: ChapterStart,
    pub chapter_break_space_mm: f64,
    pub chapter_top_space_mm: f64,
    pub chapter_heading_style: ChapterHeadingStyle,
    pub include_title_page: bool,
    pub justify: bool,
    pub hyphenate: bool,
    pub widow_orphan_control: bool,
    pub running_headers: bool,
    pub page_number_position: PageNumberPosition,
    pub has_scene_break_asset: bool,
    #[serde(default)]
    pub has_chapter_heading_font: bool,
    #[serde(default, alias = "has_code_font_family")]
    pub has_monospace_font: bool,
    #[serde(default)]
    pub has_chapter_heading_ornament_asset: bool,
    #[serde(default)]
    pub has_title_page_ornament_asset: bool,
    #[serde(default)]
    pub has_divider_ornament_asset: bool,
    #[serde(default)]
    pub has_end_page_ornament_asset: bool,
    pub drop_cap_kind: String,
    pub chapter_override_count: usize,
}

impl From<&LayoutSpec> for LayoutDiagnosticSummary {
    fn from(l: &LayoutSpec) -> Self {
        let drop_cap_kind = match &l.drop_cap {
            DropCapStyle::None => "none",
            DropCapStyle::Typographic { .. } => "typographic",
            DropCapStyle::WoodcutImages { .. } => "woodcut_images",
        }
        .to_string();
        Self {
            trim_width_mm: l.trim_width_mm,
            trim_height_mm: l.trim_height_mm,
            margin_inner_mm: l.margin_inner_mm,
            margin_outer_mm: l.margin_outer_mm,
            margin_top_mm: l.margin_top_mm,
            margin_bottom_mm: l.margin_bottom_mm,
            font_size_pt: l.font_size_pt,
            leading_pt: l.leading_pt,
            indent_em: l.indent_em,
            language: l.language.clone(),
            text_direction: l.text_direction,
            page_direction: l.page_direction,
            chapter_start: l.chapter_start,
            chapter_break_space_mm: l.chapter_break_space_mm,
            chapter_top_space_mm: l.chapter_top_space_mm,
            chapter_heading_style: l.chapter_heading_style,
            include_title_page: l.include_title_page,
            justify: l.justify,
            hyphenate: l.hyphenate,
            widow_orphan_control: l.widow_orphan_control,
            running_headers: l.running_headers,
            page_number_position: l.page_number_position,
            has_scene_break_asset: l.scene_break_asset.is_some(),
            has_chapter_heading_font: l.chapter_heading_font.is_some(),
            has_monospace_font: l.monospace_font.is_some(),
            has_chapter_heading_ornament_asset: l.chapter_heading_ornament_asset.is_some(),
            has_title_page_ornament_asset: l.title_page_ornament.asset.is_some(),
            has_divider_ornament_asset: l.divider_ornament.asset.is_some(),
            has_end_page_ornament_asset: l.end_page_ornament.asset.is_some(),
            drop_cap_kind,
            chapter_override_count: l.chapter_overrides.len(),
        }
    }
}

/// Privacy-safe volume configuration summary included in diagnostic reports.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeDiagnosticSummary {
    pub volume_id: u32,
    pub chapter_count: usize,
    pub toc: TocDiagnosticSummary,
    pub layout: LayoutDiagnosticSummary,
    pub imposition: ImpositionSpec,
    pub paper_caliper_mm: f64,
}

/// Privacy-safe project metadata summary for bug reports.
/// Contains counts and allowlisted numeric/enum settings (no book text, titles, or file paths).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDiagnosticSummary {
    #[serde(default)]
    pub source_kind: SourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pdf_page_count: Option<usize>,
    pub title_chars: usize,
    pub author_count: usize,
    pub language: Option<String>,
    pub total_nodes: usize,
    pub chapter_count: usize,
    pub total_words: usize,
    pub asset_count: usize,
    pub asset_bytes: usize,
    pub custom_asset_count: usize,
    pub image_override_count: usize,
    pub volumes: Vec<VolumeDiagnosticSummary>,
}

impl ProjectDiagnosticSummary {
    pub fn from_project(project: &Project) -> Self {
        let (
            pdf_page_count,
            title_chars,
            author_count,
            language,
            total_nodes,
            chapter_count,
            total_words,
            asset_count,
            asset_bytes,
        ) = match &project.source {
            crate::model::ProjectSource::Literary(work) => (
                None,
                work.metadata.title.chars().count(),
                work.metadata.authors.len(),
                work.metadata.language.clone(),
                work.total_nodes(),
                work.chapter_nodes().len(),
                work.total_words(),
                work.assets.len(),
                work.assets.total_bytes(),
            ),
            crate::model::ProjectSource::PreTypesetPdf(pdf) => (
                Some(pdf.info.page_count),
                pdf.title.chars().count(),
                pdf.authors.len(),
                None,
                0,
                0,
                0,
                0,
                pdf.bytes.len(),
            ),
        };
        Self {
            source_kind: project.source_kind(),
            pdf_page_count,
            title_chars,
            author_count,
            language,
            total_nodes,
            chapter_count,
            total_words,
            asset_count,
            asset_bytes,
            custom_asset_count: project.custom_assets.len(),
            image_override_count: project.image_overrides.len(),
            volumes: project
                .volumes
                .iter()
                .map(|v| VolumeDiagnosticSummary {
                    volume_id: v.id,
                    chapter_count: v.node_ids.len(),
                    toc: TocDiagnosticSummary::from(&v.toc),
                    layout: LayoutDiagnosticSummary::from(&v.layout),
                    imposition: v.imposition.clone(),
                    paper_caliper_mm: v.paper_caliper_mm,
                })
                .collect(),
        }
    }
}

/// Shareable, privacy-safe diagnostic bundle suitable for GitHub issues and local debugging.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticBundle {
    pub quire_version: &'static str,
    pub target: &'static str,
    pub loaded_font_count: usize,
    pub project_summary: Option<ProjectDiagnosticSummary>,
    pub trace_capacity: usize,
    pub dropped_events: u64,
    pub traces: Vec<TraceEvent>,
}

/// Bounded in-memory ring buffer of structured traces with optional native stderr mirroring.
pub struct TraceBuffer {
    capacity: usize,
    next_seq: u64,
    dropped: u64,
    verbose_stderr: bool,
    events: VecDeque<TraceEvent>,
}

impl Default for TraceBuffer {
    fn default() -> Self {
        Self::new(DEFAULT_TRACE_CAPACITY)
    }
}

impl TraceBuffer {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            next_seq: 1,
            dropped: 0,
            verbose_stderr: false,
            events: VecDeque::with_capacity(cap.min(256)),
        }
    }

    pub fn set_verbose_stderr(&mut self, enabled: bool) {
        self.verbose_stderr = enabled;
    }

    pub fn record_ok(
        &mut self,
        op: impl Into<String>,
        duration_ms: Option<f64>,
        summary: impl Into<String>,
    ) {
        self.push(
            TraceLevel::Info,
            op.into(),
            duration_ms,
            summary.into(),
            None,
            Vec::new(),
        );
    }

    pub fn record_err(
        &mut self,
        op: impl Into<String>,
        duration_ms: Option<f64>,
        summary: impl Into<String>,
        err: &(dyn std::error::Error + 'static),
    ) {
        let primary = redact_trace_message(&err.to_string());
        let causes = collect_error_causes(err)
            .into_iter()
            .map(|c| redact_trace_message(&c))
            .collect();
        self.push(
            TraceLevel::Error,
            op.into(),
            duration_ms,
            summary.into(),
            Some(primary),
            causes,
        );
    }

    pub fn events(&self) -> Vec<TraceEvent> {
        self.events.iter().cloned().collect()
    }

    pub fn clear(&mut self) {
        self.events.clear();
        self.dropped = 0;
    }

    pub fn build_bundle(
        &self,
        loaded_font_count: usize,
        project: Option<&Project>,
    ) -> DiagnosticBundle {
        DiagnosticBundle {
            quire_version: QUIRE_VERSION,
            target: if cfg!(target_arch = "wasm32") {
                "wasm32"
            } else {
                "native"
            },
            loaded_font_count,
            project_summary: project.map(ProjectDiagnosticSummary::from_project),
            trace_capacity: self.capacity,
            dropped_events: self.dropped,
            traces: self.events(),
        }
    }

    fn push(
        &mut self,
        level: TraceLevel,
        op: String,
        duration_ms: Option<f64>,
        summary: String,
        error: Option<String>,
        causes: Vec<String>,
    ) {
        let seq = self.next_seq;
        self.next_seq += 1;
        let event = TraceEvent {
            seq,
            op,
            level,
            duration_ms: duration_ms.map(|d| (d * 10.0).round() / 10.0),
            summary,
            error,
            causes,
        };

        #[cfg(not(target_arch = "wasm32"))]
        if self.verbose_stderr {
            let lvl = match event.level {
                TraceLevel::Info => "INFO",
                TraceLevel::Warn => "WARN",
                TraceLevel::Error => "ERROR",
            };
            let dur = event
                .duration_ms
                .map(|d| format!(" {d:.1}ms"))
                .unwrap_or_default();
            if let Some(ref err) = event.error {
                if event.causes.is_empty() {
                    eprintln!(
                        "[quire #{seq} {lvl}] {}{dur}: {} (error: {err})",
                        event.op, event.summary
                    );
                } else {
                    eprintln!(
                        "[quire #{seq} {lvl}] {}{dur}: {} (error: {err}; causes: {})",
                        event.op,
                        event.summary,
                        event.causes.join(" -> ")
                    );
                }
            } else {
                eprintln!("[quire #{seq} {lvl}] {}{dur}: {}", event.op, event.summary);
            }
        }

        if self.events.len() == self.capacity {
            self.events.pop_front();
            self.dropped += 1;
        }
        self.events.push_back(event);
    }
}

/// Redacts filesystem/archive paths and single- or multi-word quoted user identifiers
/// from error strings so shareable trace bundles remain useful without leaking book/asset names.
pub(crate) fn redact_trace_message(raw: &str) -> String {
    // 1. Redact complete single-, double-, or backtick-quoted spans first (including multi-word IDs
    //    and serde field/variant names echoed from tampered archives).
    let mut unquoted = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' || ch == '"' || ch == '`' {
            let quote = ch;
            let mut inner = String::new();
            let mut closed = false;
            while let Some(next_ch) = chars.next() {
                if next_ch == quote {
                    // For single-quoted spans (e.g. `'O'Brien's Secret Diary.pdf'`), do not
                    // close on an internal apostrophe immediately followed by an alphanumeric
                    // character; wait for the terminating quote at whitespace/punctuation/EOF.
                    let internal_apostrophe =
                        quote == '\'' && chars.peek().is_some_and(|after| after.is_alphanumeric());
                    if !internal_apostrophe {
                        closed = true;
                        break;
                    }
                }
                inner.push(next_ch);
            }
            if closed && !inner.is_empty() {
                unquoted.push_str("<redacted>");
            } else {
                unquoted.push(quote);
                unquoted.push_str(&inner);
            }
        } else {
            unquoted.push(ch);
        }
    }

    // 2. Redact any remaining path-like tokens.
    let mut tokens: Vec<String> = Vec::new();
    for tok in unquoted.split_whitespace() {
        let stripped =
            tok.trim_matches(|c: char| matches!(c, '\'' | '"' | ',' | ':' | ';' | '(' | ')'));
        let has_stem_ext = |ext: &str| stripped.len() > ext.len() && stripped.ends_with(ext);
        let looks_like_path = stripped.contains('/')
            || stripped.contains('\\')
            || has_stem_ext(".xhtml")
            || has_stem_ext(".html")
            || has_stem_ext(".opf")
            || has_stem_ext(".ncx")
            || has_stem_ext(".epub")
            || has_stem_ext(".quire")
            || has_stem_ext(".pdf");
        if looks_like_path {
            let suffix = if tok.ends_with(':') { ":" } else { "" };
            tokens.push(format!("<redacted-path>{suffix}"));
        } else {
            tokens.push(tok.to_string());
        }
    }
    let joined = tokens.join(" ");
    if joined.chars().count() > 240 {
        let mut cut: String = joined.chars().take(240).collect();
        cut.push('…');
        cut
    } else {
        joined
    }
}

/// Platform-safe stopwatch: measures wall-clock duration on native and compiles to
/// a zero-cost no-op on `wasm32-unknown-unknown` (where `std::time::Instant` panics).
pub(crate) struct Stopwatch {
    #[cfg(not(target_arch = "wasm32"))]
    start: std::time::Instant,
}

impl Stopwatch {
    pub(crate) fn start() -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            start: std::time::Instant::now(),
        }
    }

    pub(crate) fn elapsed_ms(&self) -> Option<f64> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Some(self.start.elapsed().as_secs_f64() * 1000.0)
        }
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
    }
}

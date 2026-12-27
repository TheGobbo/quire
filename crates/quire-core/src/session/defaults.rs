//! What a default is for one book, and resetting settings to it.
//!
//! The core owns each setting's default for a given book; a client names the settings it shows.
//! Both sides speak in `TypographyPatch` and `ImpositionPatch` field names.

use crate::error::SessionError;
use crate::impose::ImpositionSpec;
use crate::model::layout::{DEFAULT_TOC_TITLE, carry_margins};
use crate::model::{
    AccentTargets, AccentTargetsPatch, BookDefaults, LayoutSpec, PageOrnamentPatch,
    PageOrnamentSpec, PageSizeMode, PhysicalBook, TocConfig,
};
use crate::trace::Stopwatch;

use super::layout_ops::{apply_imposition_patch, apply_typography_patch};
use super::patches::SettingFields;
use super::{
    ImpositionPatch, Project, QuireSession, SewingMarksPatch, TocPatch, TypographyPatch,
    VolumeSettingsView,
};

/// Settings that only reset together, because each one alone would leave the others meaning
/// something else.
const TYPOGRAPHY_GROUPS: &[&[&str]] = &[
    MARGIN_KEYS,
    &["page_size", "trim_width_mm", "trim_height_mm"],
];
const IMPOSITION_GROUPS: &[&[&str]] = &[
    &["sheet_width_mm", "sheet_height_mm"],
    &[
        "print_offset_x_mm",
        "print_offset_y_mm",
        "back_offset_x_mm",
        "back_offset_y_mm",
        "printer_checked",
    ],
];
const MARGIN_KEYS: &[&str] = &[
    "margin_inner_mm",
    "margin_outer_mm",
    "margin_top_mm",
    "margin_bottom_mm",
];

/// A book's defaults, worked out once for one volume as it stands.
struct Defaults<'a> {
    vol: &'a PhysicalBook,
    book: BookDefaults,
    /// A Fit page on the volume's sheet; the current page when no page fits the sheet.
    fit_trim: (f64, f64),
    /// The default margins carried to the current page.
    margins: [f64; 4],
}

impl<'a> Defaults<'a> {
    fn new(project: &Project, vol: &'a PhysicalBook) -> Self {
        let page = &vol.layout;
        let mut fit = LayoutSpec::default();
        let fit_trim = match fit.fit_to_sheet(&vol.imposition) {
            Ok(()) => (fit.trim_width_mm, fit.trim_height_mm),
            Err(_) => (page.trim_width_mm, page.trim_height_mm),
        };
        // The default margins belong to the default page: carried to this page they keep their
        // share, as a Fit page carries them to its sheet.
        let anchor = LayoutSpec::default().current_margins();
        let ([inner, outer], _) = carry_margins(
            [anchor.inner_mm, anchor.outer_mm],
            anchor.page_width_mm,
            page.trim_width_mm,
        );
        let ([top, bottom], _) = carry_margins(
            [anchor.top_mm, anchor.bottom_mm],
            anchor.page_height_mm,
            page.trim_height_mm,
        );
        Self {
            vol,
            book: project.source.book_defaults(),
            fit_trim,
            margins: [inner, outer, top, bottom],
        }
    }
}

fn toc_patch(toc: &TocConfig) -> TocPatch {
    // A blank title prints the same default heading, so it counts as the default.
    let title = if toc.uses_default_title() {
        DEFAULT_TOC_TITLE.to_string()
    } else {
        toc.title.clone()
    };
    TocPatch {
        enabled: Some(toc.enabled),
        title: Some(title),
        style: Some(toc.style),
        depth: Some(toc.depth),
    }
}

fn accent_targets_patch(targets: &AccentTargets) -> AccentTargetsPatch {
    AccentTargetsPatch {
        headings: Some(targets.headings),
        drop_cap: Some(targets.drop_cap),
        rules: Some(targets.rules),
        running_head: Some(targets.running_head),
    }
}

fn page_ornament_patch(ornament: &PageOrnamentSpec) -> PageOrnamentPatch {
    PageOrnamentPatch {
        asset: Some(ornament.asset.clone()),
        position: Some(ornament.position),
        height_mm: Some(ornament.height_mm),
        opacity: Some(ornament.opacity),
        gap_mm: Some(ornament.gap_mm),
        show_rule: Some(ornament.show_rule),
    }
}

fn sewing_marks_patch(spec: &ImpositionSpec) -> SewingMarksPatch {
    let marks = &spec.sewing_marks;
    SewingMarksPatch {
        mode: Some(marks.mode),
        stations: Some(marks.stations),
        margin_mm: Some(marks.margin_mm),
        tape_width_mm: Some(marks.tape_width_mm),
        style: Some(marks.style),
    }
}

/// Builds one patch type's reset table as an exhaustive struct literal, so a field added to the
/// patch does not compile until it gets a default here or is listed as never reset. Each reset
/// row reads `field: default => current`, both of the patch field's inner type.
macro_rules! reset_table {
    (
        $module:ident: $patch:ident, |$d:ident| {
            $($key:ident: $default:expr => $current:expr,)*
        }
        never { $($kept:ident,)* }
    ) => {
        mod $module {
            use super::*;

            /// Every field this patch can reset.
            pub(super) const KEYS: &[&str] = &[$(stringify!($key)),*];

            /// The defaults of the fields `wanted` names; every other field is left out.
            pub(super) fn defaults($d: &Defaults<'_>, wanted: impl Fn(&str) -> bool) -> $patch {
                $patch {
                    $($key: wanted(stringify!($key)).then(|| $default),)*
                    $($kept: Default::default(),)*
                }
            }

            /// The fields whose current value is not the default.
            pub(super) fn non_default($d: &Defaults<'_>) -> Vec<String> {
                let mut fields = Vec::new();
                $(if $default != $current {
                    fields.push(stringify!($key).to_string());
                })*
                fields
            }
        }
    };
}

reset_table! {
    typography: TypographyPatch, |d| {
        trim_width_mm: d.fit_trim.0 => d.vol.layout.trim_width_mm,
        trim_height_mm: d.fit_trim.1 => d.vol.layout.trim_height_mm,
        margin_inner_mm: d.margins[0] => d.vol.layout.margin_inner_mm,
        margin_outer_mm: d.margins[1] => d.vol.layout.margin_outer_mm,
        margin_top_mm: d.margins[2] => d.vol.layout.margin_top_mm,
        margin_bottom_mm: d.margins[3] => d.vol.layout.margin_bottom_mm,
        page_size: PageSizeMode::FitSheet => d.vol.layout.page_size,
        font_family: d.book.layout.font_family.clone() => d.vol.layout.font_family,
        font_size_pt: d.book.layout.font_size_pt => d.vol.layout.font_size_pt,
        leading_pt: d.book.layout.leading_pt => d.vol.layout.leading_pt,
        indent_em: d.book.layout.indent_em => d.vol.layout.indent_em,
        language: d.book.layout.language.clone() => d.vol.layout.language,
        text_direction: d.book.layout.text_direction => d.vol.layout.text_direction,
        chapter_start: d.book.layout.chapter_start => d.vol.layout.chapter_start,
        chapter_break_space_mm: d.book.layout.chapter_break_space_mm
            => d.vol.layout.chapter_break_space_mm,
        chapter_top_space_mm: d.book.layout.chapter_top_space_mm
            => d.vol.layout.chapter_top_space_mm,
        chapter_heading_style: d.book.layout.chapter_heading_style
            => d.vol.layout.chapter_heading_style,
        chapter_heading_font: d.book.layout.chapter_heading_font.clone()
            => d.vol.layout.chapter_heading_font,
        monospace_font: d.book.layout.monospace_font.clone() => d.vol.layout.monospace_font,
        chapter_title_size_pt: d.book.layout.chapter_title_size_pt
            => d.vol.layout.chapter_title_size_pt,
        chapter_title_case: d.book.layout.chapter_title_case => d.vol.layout.chapter_title_case,
        chapter_title_tracking_em: d.book.layout.chapter_title_tracking_em
            => d.vol.layout.chapter_title_tracking_em,
        accent_color: d.book.layout.accent_color.clone() => d.vol.layout.accent_color,
        accent_targets: accent_targets_patch(&d.book.layout.accent_targets)
            => accent_targets_patch(&d.vol.layout.accent_targets),
        chapter_label_mode: d.book.layout.chapter_label_mode => d.vol.layout.chapter_label_mode,
        chapter_label_text: d.book.layout.chapter_label_text.clone()
            => d.vol.layout.chapter_label_text,
        opening_lead_in: d.book.layout.opening_lead_in => d.vol.layout.opening_lead_in,
        opening_lead_in_words: d.book.layout.opening_lead_in_words
            => d.vol.layout.opening_lead_in_words,
        opening_lead_in_style: d.book.layout.opening_lead_in_style
            => d.vol.layout.opening_lead_in_style,
        chapter_ornament_gap_mm: d.book.layout.chapter_ornament_gap_mm
            => d.vol.layout.chapter_ornament_gap_mm,
        chapter_after_space_mm: d.book.layout.chapter_after_space_mm
            => d.vol.layout.chapter_after_space_mm,
        chapter_heading_ornament_asset: d.book.layout.chapter_heading_ornament_asset.clone()
            => d.vol.layout.chapter_heading_ornament_asset,
        chapter_heading_ornament_position: d.book.layout.chapter_heading_ornament_position
            => d.vol.layout.chapter_heading_ornament_position,
        chapter_heading_ornament_height_mm: d.book.layout.chapter_heading_ornament_height_mm
            => d.vol.layout.chapter_heading_ornament_height_mm,
        chapter_heading_ornament_opacity: d.book.layout.chapter_heading_ornament_opacity
            => d.vol.layout.chapter_heading_ornament_opacity,
        include_title_page: d.book.layout.include_title_page => d.vol.layout.include_title_page,
        justify: d.book.layout.justify => d.vol.layout.justify,
        hyphenate: d.book.layout.hyphenate => d.vol.layout.hyphenate,
        widow_orphan_control: d.book.layout.widow_orphan_control
            => d.vol.layout.widow_orphan_control,
        running_headers: d.book.layout.running_headers => d.vol.layout.running_headers,
        page_number_position: d.book.layout.page_number_position
            => d.vol.layout.page_number_position,
        page_number_size_pt: d.book.layout.page_number_size_pt
            => d.vol.layout.page_number_size_pt,
        page_number_start: d.book.layout.page_number_start
            => d.vol.layout.page_number_start,
        page_number_first: d.book.layout.page_number_first
            => d.vol.layout.page_number_first,
        running_head_size_pt: d.book.layout.running_head_size_pt
            => d.vol.layout.running_head_size_pt,
        running_head_case: d.book.layout.running_head_case => d.vol.layout.running_head_case,
        running_head_italic: d.book.layout.running_head_italic
            => d.vol.layout.running_head_italic,
        running_head_tracking_em: d.book.layout.running_head_tracking_em
            => d.vol.layout.running_head_tracking_em,
        running_head_recto: d.book.layout.running_head_recto => d.vol.layout.running_head_recto,
        toc: toc_patch(&d.book.toc) => toc_patch(&d.vol.toc),
        scene_break_glyph: d.book.layout.scene_break_glyph.clone()
            => d.vol.layout.scene_break_glyph,
        scene_break_asset: d.book.layout.scene_break_asset.clone()
            => d.vol.layout.scene_break_asset,
        scene_break_height_mm: d.book.layout.scene_break_height_mm
            => d.vol.layout.scene_break_height_mm,
        title_page_ornament: page_ornament_patch(&d.book.layout.title_page_ornament)
            => page_ornament_patch(&d.vol.layout.title_page_ornament),
        divider_ornament: page_ornament_patch(&d.book.layout.divider_ornament)
            => page_ornament_patch(&d.vol.layout.divider_ornament),
        end_page_ornament: page_ornament_patch(&d.book.layout.end_page_ornament)
            => page_ornament_patch(&d.vol.layout.end_page_ornament),
        include_end_page: d.book.layout.include_end_page => d.vol.layout.include_end_page,
        drop_cap: d.book.layout.drop_cap.clone() => d.vol.layout.drop_cap,
    }
    never {
        // Binding direction resets once, as `imposition.page_direction`.
        page_direction,
        // `toc.enabled` under its older name.
        include_toc,
        // The book's own words, pages and pictures have no default.
        title,
        subtitle,
        author_line,
        title_page_asset,
        title_page_framing,
        divider_page_assets,
        divider_page_framings,
        end_page_title,
        end_page_subtitle,
        end_page_asset,
        end_page_framing,
        added_pages,
        clear_chapter_overrides,
        chapter_overrides,
        keep_with_next_blocks,
    }
}

reset_table! {
    imposition: ImpositionPatch, |d| {
        sheet_width_mm: d.book.imposition.sheet_width_mm => d.vol.imposition.sheet_width_mm,
        sheet_height_mm: d.book.imposition.sheet_height_mm => d.vol.imposition.sheet_height_mm,
        format: d.book.imposition.format => d.vol.imposition.format,
        sheets_per_signature: d.book.imposition.sheets_per_signature
            => d.vol.imposition.sheets_per_signature,
        balance_signatures: d.book.imposition.balance_signatures
            => d.vol.imposition.balance_signatures,
        uniform_signatures: d.book.imposition.uniform_signatures
            => d.vol.imposition.uniform_signatures,
        custom_signatures: d.book.imposition.custom_signatures.clone()
            => d.vol.imposition.custom_signatures,
        flip_edge: d.book.imposition.flip_edge => d.vol.imposition.flip_edge,
        duplex_mode: d.book.imposition.duplex_mode => d.vol.imposition.duplex_mode,
        reverse_manual_backs: d.book.imposition.reverse_manual_backs
            => d.vol.imposition.reverse_manual_backs,
        creep_mm: d.book.imposition.creep_mm => d.vol.imposition.creep_mm,
        creep_mode: d.book.imposition.creep_mode => d.vol.imposition.creep_mode,
        back_offset_x_mm: d.book.imposition.back_offset_x_mm
            => d.vol.imposition.back_offset_x_mm,
        back_offset_y_mm: d.book.imposition.back_offset_y_mm
            => d.vol.imposition.back_offset_y_mm,
        print_offset_x_mm: d.book.imposition.print_offset_x_mm
            => d.vol.imposition.print_offset_x_mm,
        print_offset_y_mm: d.book.imposition.print_offset_y_mm
            => d.vol.imposition.print_offset_y_mm,
        printer_checked: d.book.imposition.printer_checked => d.vol.imposition.printer_checked,
        sheet_margin_mm: d.book.imposition.sheet_margin_mm => d.vol.imposition.sheet_margin_mm,
        scaling_mode: d.book.imposition.scaling_mode => d.vol.imposition.scaling_mode,
        page_positioning: d.book.imposition.page_positioning
            => d.vol.imposition.page_positioning,
        fold_marks: d.book.imposition.fold_marks => d.vol.imposition.fold_marks,
        trim_marks: d.book.imposition.trim_marks => d.vol.imposition.trim_marks,
        collation_marks: d.book.imposition.collation_marks => d.vol.imposition.collation_marks,
        spine_bounds_marks: d.book.imposition.spine_bounds_marks
            => d.vol.imposition.spine_bounds_marks,
        mark_tone: d.book.imposition.mark_tone => d.vol.imposition.mark_tone,
        mark_line_style: d.book.imposition.mark_line_style => d.vol.imposition.mark_line_style,
        sewing_marks: sewing_marks_patch(&d.book.imposition)
            => sewing_marks_patch(&d.vol.imposition),
        page_direction: d.book.imposition.page_direction => d.vol.imposition.page_direction,
        blank_placement: d.book.imposition.blank_placement => d.vol.imposition.blank_placement,
        front_flyleaves: d.book.imposition.front_flyleaves => d.vol.imposition.front_flyleaves,
        back_flyleaves: d.book.imposition.back_flyleaves => d.vol.imposition.back_flyleaves,
        page_range: d.book.imposition.page_range.clone() => d.vol.imposition.page_range,
        source_rotation: d.book.imposition.source_rotation => d.vol.imposition.source_rotation,
        paper_caliper_mm: d.book.paper_caliper_mm => d.vol.paper_caliper_mm,
    }
    never {}
}

/// Widens `fields` to whole groups: a group member off its default puts the group off it.
fn with_groups(mut fields: Vec<String>, keys: &[&str], groups: &[&[&str]]) -> Vec<String> {
    for group in groups {
        if group.iter().any(|k| fields.iter().any(|f| f == k)) {
            for k in *group {
                if !fields.iter().any(|f| f == k) {
                    fields.push((*k).to_string());
                }
            }
        }
    }
    fields.sort_by_key(|f| keys.iter().position(|k| k == f));
    fields
}

/// The settings of `vol` that differ from its book's defaults, by patch field name. A PDF's page
/// and type are the source's, so it lists no typography.
pub(super) fn non_default(project: &Project, vol: &PhysicalBook) -> SettingFields {
    let d = Defaults::new(project, vol);
    let typography_fields = if project.capabilities().can_typeset {
        with_groups(
            typography::non_default(&d),
            typography::KEYS,
            TYPOGRAPHY_GROUPS,
        )
    } else {
        Vec::new()
    };
    SettingFields {
        typography: typography_fields,
        imposition: with_groups(
            imposition::non_default(&d),
            imposition::KEYS,
            IMPOSITION_GROUPS,
        ),
    }
}

/// Every setting `reset_settings` takes, by patch field name.
pub fn resettable_settings() -> SettingFields {
    let names = |keys: &[&str]| keys.iter().map(|k| (*k).to_string()).collect();
    SettingFields {
        typography: names(typography::KEYS),
        imposition: names(imposition::KEYS),
    }
}

/// Every resettable setting of `vol` at its book's default. Fields that have no default, such
/// as the title, are left out.
pub fn book_defaults(project: &Project, vol: &PhysicalBook) -> (TypographyPatch, ImpositionPatch) {
    let d = Defaults::new(project, vol);
    (
        typography::defaults(&d, |_| true),
        imposition::defaults(&d, |_| true),
    )
}

/// Refuses a name that is not a resettable field, and part of a group.
fn check_fields(
    side: &str,
    fields: &[String],
    keys: &[&str],
    groups: &[&[&str]],
) -> Result<(), SessionError> {
    if let Some(unknown) = fields.iter().find(|f| !keys.contains(&f.as_str())) {
        return Err(SessionError::InvalidInput(format!(
            "{side} field '{unknown}' has no default to reset to. Resettable {side} fields: {}",
            keys.join(", ")
        )));
    }
    for group in groups {
        let named = group
            .iter()
            .filter(|k| fields.iter().any(|f| f == *k))
            .count();
        if named > 0 && named < group.len() {
            return Err(SessionError::InvalidInput(format!(
                "{side} fields {} reset together",
                group.join(", ")
            )));
        }
    }
    Ok(())
}

impl QuireSession {
    /// Puts the named settings of a volume back to its book's defaults in one undo step. Names
    /// already at their default change nothing; when every name is, the state version and undo
    /// history stay as they are.
    pub fn reset_settings(
        &mut self,
        volume_id: u32,
        typography_fields: &[String],
        imposition_fields: &[String],
        expected_state_version: Option<u64>,
    ) -> Result<VolumeSettingsView, SessionError> {
        const ACTION: &str = "reset_settings";
        let sw = Stopwatch::start();
        let res = (|| {
            self.check_expected_state_version(expected_state_version)?;
            let project = self.project()?;
            let vol = project
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;
            check_fields(
                "typography",
                typography_fields,
                typography::KEYS,
                TYPOGRAPHY_GROUPS,
            )?;
            check_fields(
                "imposition",
                imposition_fields,
                imposition::KEYS,
                IMPOSITION_GROUPS,
            )?;
            // A PDF keeps its source's page and type: refused as `set_typography` refuses it.
            if !typography_fields.is_empty() && !project.capabilities().can_typeset {
                return Err(SessionError::UnsupportedForPdf("reset_settings typography"));
            }
            let off = non_default(project, vol);
            let reset = |named: &[String], off: &[String]| -> Vec<String> {
                named.iter().filter(|f| off.contains(f)).cloned().collect()
            };
            let typography_reset = reset(typography_fields, &off.typography);
            let imposition_reset = reset(imposition_fields, &off.imposition);
            if typography_reset.is_empty() && imposition_reset.is_empty() {
                return self.get_volume_settings(volume_id);
            }

            // The paper first, so the page and margins reset for the sheet they will print on.
            // A reset only ever clears the page range, so a stored range the book has since
            // outgrown is not checked against the typeset page count: it must not block a reset
            // of the marks or the duplex, and a reset of the range itself removes it.
            let (mut candidate, mut relayout) = if imposition_reset.is_empty() {
                (vol.clone(), false)
            } else {
                let sheet = imposition::defaults(&Defaults::new(project, vol), |k| {
                    imposition_reset.iter().any(|f| f == k)
                });
                apply_imposition_patch(project, vol, sheet, None)?
                    .unwrap_or_else(|| (vol.clone(), false))
            };

            if !typography_reset.is_empty() {
                let named = |k: &str| typography_reset.iter().any(|f| f == k);
                let margins_were_default = !off.typography.iter().any(|f| f == MARGIN_KEYS[0]);
                let mut patch = typography::defaults(&Defaults::new(project, &candidate), named);
                if named("page_size") {
                    // A Fit page takes its trim from the sheet.
                    patch.trim_width_mm = None;
                    patch.trim_height_mm = None;
                }
                let (mut next, _) = apply_typography_patch(project, &candidate, patch)?;
                let margins_follow =
                    named(MARGIN_KEYS[0]) || (named("page_size") && margins_were_default);
                if margins_follow && next.layout.page_size == PageSizeMode::FitSheet {
                    // Anchored on the default page, the margins keep their default share on
                    // any later sheet, and a held pair reads as held at the default.
                    next.layout.margin_anchor = Some(LayoutSpec::default().current_margins());
                    next.layout.fit_to_sheet(&next.imposition)?;
                }
                candidate = next;
                relayout = true;
            }
            if candidate == *vol {
                return self.get_volume_settings(volume_id);
            }
            self.commit_page_and_paper(ACTION, candidate, relayout)
        })();
        self.record_result(ACTION, &sw, res, |v| {
            format!(
                "vol={} typography={} imposition={}",
                v.volume_id,
                typography_fields.join(","),
                imposition_fields.join(",")
            )
        })
    }
}

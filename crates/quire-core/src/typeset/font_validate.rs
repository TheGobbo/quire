use std::collections::{HashMap, HashSet};

use crate::sha256::sha256_bytes;

const MAX_UNICODE_SCALAR: u32 = 0x10_FFFF;
const MAX_UNICODE_CODEPOINTS: u64 = 0x11_0000;
const MAX_TOTAL_CMAP_CODEPOINTS: u64 = 4 * MAX_UNICODE_CODEPOINTS;
const MAX_CMAP_ENCODING_RECORDS: usize = 256;
const MAX_CMAP_OPERATIONS: usize = 524_288;
const MAX_COLR_GRAPH_DEPTH: usize = 64;
const MAX_COLR_PAINT_VISITS: usize = 65_536;
const MAX_COMPOSITE_GLYPH_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct FaceProbeSignature {
    /// SHA-256 digest of the face's SFNT flavor tag and its ENTIRE sorted table directory
    /// `(tag, offset, length)` so two `.ttc` faces only share a probe signature when every
    /// SFNT table pointer in their table directory is byte-for-byte identical (`R4-09`).
    table_dir_digest: [u8; 32],
    has_outlines: bool,
    #[cfg(test)]
    pub(super) glyf: Option<(u32, u32)>,
    #[cfg(test)]
    pub(super) loca: Option<(u32, u32)>,
}

impl FaceProbeSignature {
    pub(super) fn has_outlines(&self) -> bool {
        self.has_outlines
    }
}

#[inline]
fn read_u16_be(data: &[u8], off: usize) -> Option<u16> {
    let s = data.get(off..off.checked_add(2)?)?;
    Some(u16::from_be_bytes([s[0], s[1]]))
}

#[inline]
fn read_u24_be(data: &[u8], off: usize) -> Option<u32> {
    let s = data.get(off..off.checked_add(3)?)?;
    Some(((s[0] as u32) << 16) | ((s[1] as u32) << 8) | (s[2] as u32))
}

#[inline]
fn read_u32_be(data: &[u8], off: usize) -> Option<u32> {
    let s = data.get(off..off.checked_add(4)?)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

pub(super) fn rect_has_safe_i16_extent(x_min: i16, y_min: i16, x_max: i16, y_max: i16) -> bool {
    x_max.checked_sub(x_min).is_some() && y_max.checked_sub(y_min).is_some()
}

/// Validates OpenType `cmap` encoding records and subtables before `Font::new` / `FontInfo::from_ttf`
/// (`R4-02`). Prevents 4.5 KB `cmap` format-12/13 bombs (`endCharCode = 0xFFFFFFFF` or overlapping
/// full-range groups) from allocating gigabytes inside Typst's `Coverage::from_vec`.
fn validate_cmap_table(cmap: &[u8], face_index: u32) -> Result<(), String> {
    let num_tables = read_u16_be(cmap, 2)
        .ok_or_else(|| format!("font face {face_index} cmap header is truncated"))?
        as usize;
    if num_tables > MAX_CMAP_ENCODING_RECORDS {
        return Err(format!(
            "font face {face_index} cmap declares {num_tables} encoding records (exceeds limit {MAX_CMAP_ENCODING_RECORDS})"
        ));
    }
    let records_end = 4usize
        .checked_add(
            num_tables
                .checked_mul(8)
                .ok_or_else(|| format!("font face {face_index} cmap table count overflows"))?,
        )
        .ok_or_else(|| format!("font face {face_index} cmap encoding records overflow"))?;
    if records_end > cmap.len() {
        return Err(format!(
            "font face {face_index} cmap encoding records exceed table bounds"
        ));
    }

    let mut total_codepoints: u64 = 0;
    let mut cmap_ops: usize = 0;
    for rec_idx in 0..num_tables {
        cmap_ops = cmap_ops.saturating_add(1);
        if cmap_ops > MAX_CMAP_OPERATIONS {
            return Err(format!(
                "font face {face_index} cmap exceeds maximum record/group budget ({MAX_CMAP_OPERATIONS})"
            ));
        }
        let rec_off = 4 + rec_idx * 8;
        let sub_off = read_u32_be(cmap, rec_off + 4)
            .ok_or_else(|| format!("font face {face_index} cmap record {rec_idx} truncated"))?
            as usize;
        let sub = cmap.get(sub_off..).ok_or_else(|| {
            format!("font face {face_index} cmap subtable {rec_idx} offset out of bounds")
        })?;
        let format = read_u16_be(sub, 0).ok_or_else(|| {
            format!("font face {face_index} cmap subtable {rec_idx} header truncated")
        })?;
        let mut subtable_span: u64 = 0;
        match format {
            0 => {
                let len = read_u16_be(sub, 2).ok_or_else(|| {
                    format!("font face {face_index} cmap format 0 header truncated")
                })? as usize;
                if len < 6 || len > sub.len() {
                    return Err(format!(
                        "font face {face_index} cmap format 0 length {len} out of bounds"
                    ));
                }
                subtable_span = len.saturating_sub(6).min(256) as u64;
            }
            2 => {
                let len = read_u16_be(sub, 2).ok_or_else(|| {
                    format!("font face {face_index} cmap format 2 header truncated")
                })? as usize;
                if len < 518 || len > sub.len() {
                    return Err(format!(
                        "font face {face_index} cmap format 2 length {len} out of bounds"
                    ));
                }
                subtable_span = 65_536;
            }
            4 => {
                let len = read_u16_be(sub, 2).ok_or_else(|| {
                    format!("font face {face_index} cmap format 4 header truncated")
                })? as usize;
                if len < 14 || len > sub.len() {
                    return Err(format!(
                        "font face {face_index} cmap format 4 length {len} out of bounds"
                    ));
                }
                let seg_count_x2 = read_u16_be(sub, 6).ok_or_else(|| {
                    format!("font face {face_index} cmap format 4 segCountX2 truncated")
                })? as usize;
                if seg_count_x2 < 2 || !seg_count_x2.is_multiple_of(2) {
                    return Err(format!(
                        "font face {face_index} cmap format 4 has invalid segCountX2 ({seg_count_x2})"
                    ));
                }
                let seg_count = seg_count_x2 / 2;
                let arrays_end = 16usize
                    .checked_add(seg_count.saturating_mul(8))
                    .ok_or_else(|| format!("font face {face_index} cmap format 4 overflows"))?;
                if arrays_end > len {
                    return Err(format!(
                        "font face {face_index} cmap format 4 segments exceed subtable length"
                    ));
                }
                cmap_ops = cmap_ops.saturating_add(seg_count);
                if cmap_ops > MAX_CMAP_OPERATIONS {
                    return Err(format!(
                        "font face {face_index} cmap exceeds maximum record/group budget ({MAX_CMAP_OPERATIONS})"
                    ));
                }
                let end_codes_off = 14usize;
                let start_codes_off = 16usize + seg_count * 2;
                for s in 0..seg_count {
                    let end = read_u16_be(sub, end_codes_off + s * 2).unwrap_or(0);
                    let start = read_u16_be(sub, start_codes_off + s * 2).unwrap_or(u16::MAX);
                    if start > end {
                        return Err(format!(
                            "font face {face_index} cmap format 4 segment {s} has start {start} > end {end}"
                        ));
                    }
                    if !(start == 0xFFFF && end == 0xFFFF) {
                        subtable_span = subtable_span.saturating_add((end - start) as u64 + 1);
                        if subtable_span > MAX_UNICODE_CODEPOINTS {
                            return Err(format!(
                                "font face {face_index} cmap format 4 codepoint span exceeds Unicode maximum"
                            ));
                        }
                    }
                }
            }
            6 => {
                let len = read_u16_be(sub, 2).ok_or_else(|| {
                    format!("font face {face_index} cmap format 6 header truncated")
                })? as usize;
                if len < 10 || len > sub.len() {
                    return Err(format!(
                        "font face {face_index} cmap format 6 length {len} out of bounds"
                    ));
                }
                let entry_count = read_u16_be(sub, 8).unwrap_or(0) as usize;
                if 10 + entry_count * 2 > len {
                    return Err(format!(
                        "font face {face_index} cmap format 6 glyph array exceeds subtable length"
                    ));
                }
                subtable_span = entry_count as u64;
            }
            10 => {
                let len = read_u32_be(sub, 4).ok_or_else(|| {
                    format!("font face {face_index} cmap format 10 header truncated")
                })? as usize;
                if len < 20 || len > sub.len() {
                    return Err(format!(
                        "font face {face_index} cmap format 10 length {len} out of bounds"
                    ));
                }
                let start_char = read_u32_be(sub, 12).unwrap_or(0);
                let num_chars = read_u32_be(sub, 16).unwrap_or(0);
                let required = (num_chars as usize)
                    .checked_mul(2)
                    .and_then(|n| 20usize.checked_add(n))
                    .ok_or_else(|| format!("font face {face_index} cmap format 10 overflows"))?;
                if required > len {
                    return Err(format!(
                        "font face {face_index} cmap format 10 glyph array exceeds subtable length"
                    ));
                }
                if num_chars > 0
                    && (start_char as u64)
                        .saturating_add(num_chars as u64)
                        .saturating_sub(1)
                        > MAX_UNICODE_SCALAR as u64
                {
                    return Err(format!(
                        "font face {face_index} cmap format 10 codepoint range exceeds U+10FFFF"
                    ));
                }
                subtable_span = num_chars as u64;
            }
            12 | 13 => {
                let len = read_u32_be(sub, 4).ok_or_else(|| {
                    format!("font face {face_index} cmap format {format} header truncated")
                })? as usize;
                if len < 16 || len > sub.len() {
                    return Err(format!(
                        "font face {face_index} cmap format {format} length {len} out of bounds"
                    ));
                }
                let num_groups = read_u32_be(sub, 12).unwrap_or(0) as usize;
                let required = num_groups
                    .checked_mul(12)
                    .and_then(|n| 16usize.checked_add(n))
                    .ok_or_else(|| {
                        format!("font face {face_index} cmap format {format} group table overflows")
                    })?;
                if required > len {
                    return Err(format!(
                        "font face {face_index} cmap format {format} groups exceed subtable length"
                    ));
                }
                cmap_ops = cmap_ops.saturating_add(num_groups);
                if cmap_ops > MAX_CMAP_OPERATIONS {
                    return Err(format!(
                        "font face {face_index} cmap exceeds maximum record/group budget ({MAX_CMAP_OPERATIONS})"
                    ));
                }
                for g in 0..num_groups {
                    let g_off = 16 + g * 12;
                    let start = read_u32_be(sub, g_off).unwrap_or(0);
                    let end = read_u32_be(sub, g_off + 4).unwrap_or(0);
                    if start > end {
                        return Err(format!(
                            "font face {face_index} cmap format {format} group {g} has start 0x{start:X} > end 0x{end:X}"
                        ));
                    }
                    if end > MAX_UNICODE_SCALAR {
                        return Err(format!(
                            "font face {face_index} cmap format {format} group {g} endCharCode 0x{end:X} exceeds U+10FFFF"
                        ));
                    }
                    let span = (end as u64 - start as u64) + 1;
                    subtable_span = subtable_span.saturating_add(span);
                    if subtable_span > MAX_UNICODE_CODEPOINTS {
                        return Err(format!(
                            "font face {face_index} cmap format {format} total spanned codepoints exceed Unicode maximum"
                        ));
                    }
                }
            }
            14 => {
                let len = read_u32_be(sub, 2).ok_or_else(|| {
                    format!("font face {face_index} cmap format 14 header truncated")
                })? as usize;
                if len < 10 || len > sub.len() {
                    return Err(format!(
                        "font face {face_index} cmap format 14 length {len} out of bounds"
                    ));
                }
            }
            _ => {}
        }

        total_codepoints = total_codepoints.saturating_add(subtable_span);
        if total_codepoints > MAX_TOTAL_CMAP_CODEPOINTS {
            return Err(format!(
                "font face {face_index} cmap total codepoint span across subtables exceeds safe limit"
            ));
        }
    }
    Ok(())
}

/// Validates an OpenType `CPAL` table (`R4-01`) and returns `(num_palette_entries, num_color_records)`.
fn validate_cpal_table(cpal: &[u8], face_index: u32) -> Result<(u16, u16), String> {
    if cpal.len() < 12 {
        return Err(format!("font face {face_index} CPAL table is truncated"));
    }
    let version = read_u16_be(cpal, 0).unwrap_or(u16::MAX);
    if version > 1 {
        return Err(format!(
            "font face {face_index} has unsupported CPAL version {version}"
        ));
    }
    let num_palette_entries = read_u16_be(cpal, 2).unwrap_or(0);
    let num_palettes = read_u16_be(cpal, 4).unwrap_or(0);
    let num_color_records = read_u16_be(cpal, 6).unwrap_or(0);
    let color_records_off = read_u32_be(cpal, 8).unwrap_or(0) as usize;

    if num_palette_entries == 0 || num_palettes == 0 || num_color_records == 0 {
        return Err(format!(
            "font face {face_index} CPAL table declares empty palettes or color records"
        ));
    }
    let indices_end = 12usize
        .checked_add((num_palettes as usize) * 2)
        .filter(|&end| end <= cpal.len())
        .ok_or_else(|| {
            format!("font face {face_index} CPAL colorRecordIndices exceed table bounds")
        })?;
    let records_end = color_records_off
        .checked_add((num_color_records as usize) * 4)
        .filter(|&end| end <= cpal.len())
        .ok_or_else(|| format!("font face {face_index} CPAL colorRecords exceed table bounds"))?;
    let _ = records_end;

    for p in 0..num_palettes as usize {
        let first = read_u16_be(cpal, 12 + p * 2).unwrap_or(u16::MAX) as usize;
        if first + (num_palette_entries as usize) > num_color_records as usize {
            return Err(format!(
                "font face {face_index} CPAL palette {p} index range exceeds numColorRecords"
            ));
        }
    }

    if version == 1 {
        if indices_end + 12 > cpal.len() {
            return Err(format!(
                "font face {face_index} CPAL v1 header extension is truncated"
            ));
        }
        let types_off = read_u32_be(cpal, indices_end).unwrap_or(0) as usize;
        let labels_off = read_u32_be(cpal, indices_end + 4).unwrap_or(0) as usize;
        let entry_labels_off = read_u32_be(cpal, indices_end + 8).unwrap_or(0) as usize;
        if types_off != 0
            && types_off
                .checked_add((num_palettes as usize) * 4)
                .is_none_or(|end| end > cpal.len())
        {
            return Err(format!(
                "font face {face_index} CPAL v1 paletteTypesArray exceeds table bounds"
            ));
        }
        if labels_off != 0
            && labels_off
                .checked_add((num_palettes as usize) * 2)
                .is_none_or(|end| end > cpal.len())
        {
            return Err(format!(
                "font face {face_index} CPAL v1 paletteLabelsArray exceeds table bounds"
            ));
        }
        if entry_labels_off != 0
            && entry_labels_off
                .checked_add((num_palette_entries as usize) * 2)
                .is_none_or(|end| end > cpal.len())
        {
            return Err(format!(
                "font face {face_index} CPAL v1 paletteEntryLabelsArray exceeds table bounds"
            ));
        }
    }

    Ok((num_palette_entries, num_color_records))
}

#[inline]
fn check_palette_index(
    palette_index: u16,
    num_palette_entries: u16,
    num_color_records: u16,
    face_index: u32,
) -> Result<(), String> {
    if palette_index == 0xFFFF {
        return Ok(());
    }
    if palette_index >= num_palette_entries || palette_index >= num_color_records {
        return Err(format!(
            "font face {face_index} COLR paletteIndex {palette_index} exceeds CPAL bounds ({num_palette_entries} entries, {num_color_records} color records)"
        ));
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct PaintSummary {
    height: usize,
    visits: usize,
    has_unclipped_fill: bool,
}

struct ColrV1Ctx<'a> {
    colr: &'a [u8],
    face_index: u32,
    num_glyphs: usize,
    num_palette_entries: u16,
    num_color_records: u16,
    layer_list_off: Option<usize>,
    layer_count: usize,
    base_glyph_paints: HashMap<u16, usize>,
    in_stack: HashSet<usize>,
    memo: HashMap<usize, PaintSummary>,
    paint_visits: usize,
}

impl ColrV1Ctx<'_> {
    fn charge_visits(&mut self, count: usize) -> Result<(), String> {
        self.paint_visits = self.paint_visits.saturating_add(count);
        if self.paint_visits > MAX_COLR_PAINT_VISITS {
            return Err(format!(
                "font face {} COLR v1 Paint graph exceeds maximum visit budget ({MAX_COLR_PAINT_VISITS})",
                self.face_index
            ));
        }
        Ok(())
    }

    fn validate_color_line(&mut self, line_off: usize, is_var: bool) -> Result<usize, String> {
        let stop_size = if is_var { 10usize } else { 6usize };
        let num_stops = read_u16_be(self.colr, line_off + 1).ok_or_else(|| {
            format!(
                "font face {} COLR v1 ColorLine at offset {line_off} is truncated",
                self.face_index
            )
        })? as usize;
        self.charge_visits(num_stops)?;
        let stops_end = line_off
            .checked_add(3)
            .and_then(|o| o.checked_add(num_stops.checked_mul(stop_size)?))
            .ok_or_else(|| format!("font face {} COLR v1 ColorLine overflows", self.face_index))?;
        if stops_end > self.colr.len() {
            return Err(format!(
                "font face {} COLR v1 ColorLine stops exceed table bounds",
                self.face_index
            ));
        }
        for s in 0..num_stops {
            let s_off = line_off + 3 + s * stop_size;
            let pal_idx = read_u16_be(self.colr, s_off + 2).unwrap_or(0);
            check_palette_index(
                pal_idx,
                self.num_palette_entries,
                self.num_color_records,
                self.face_index,
            )?;
        }
        Ok(num_stops)
    }

    fn resolve_u24_child(&self, paint_off: usize, field_off: usize) -> Result<usize, String> {
        let rel = read_u24_be(self.colr, paint_off + field_off).ok_or_else(|| {
            format!(
                "font face {} COLR v1 Paint at offset {paint_off} is truncated",
                self.face_index
            )
        })? as usize;
        if rel == 0 {
            return Err(format!(
                "font face {} COLR v1 Paint at offset {paint_off} has null child offset",
                self.face_index
            ));
        }
        let target = paint_off.checked_add(rel).ok_or_else(|| {
            format!(
                "font face {} COLR v1 Paint offset overflows",
                self.face_index
            )
        })?;
        if target >= self.colr.len() {
            return Err(format!(
                "font face {} COLR v1 Paint child offset {target} exceeds table bounds",
                self.face_index
            ));
        }
        Ok(target)
    }

    fn validate_paint(&mut self, paint_off: usize, depth: usize) -> Result<PaintSummary, String> {
        if depth > MAX_COLR_GRAPH_DEPTH {
            return Err(format!(
                "font face {} COLR v1 Paint graph exceeds maximum depth of {MAX_COLR_GRAPH_DEPTH}",
                self.face_index
            ));
        }
        if !self.in_stack.insert(paint_off) {
            return Err(format!(
                "font face {} COLR v1 Paint graph contains a cycle at offset {paint_off}",
                self.face_index
            ));
        }
        if let Some(&cached) = self.memo.get(&paint_off) {
            self.in_stack.remove(&paint_off);
            self.charge_visits(cached.visits)?;
            if depth.saturating_add(cached.height) > MAX_COLR_GRAPH_DEPTH {
                return Err(format!(
                    "font face {} COLR v1 Paint graph exceeds maximum depth of {MAX_COLR_GRAPH_DEPTH}",
                    self.face_index
                ));
            }
            return Ok(cached);
        }

        self.charge_visits(1)?;
        let res = self.validate_paint_inner(paint_off, depth);
        self.in_stack.remove(&paint_off);
        if let Ok(summary) = res {
            self.memo.insert(paint_off, summary);
        }
        res
    }

    fn validate_paint_inner(
        &mut self,
        paint_off: usize,
        depth: usize,
    ) -> Result<PaintSummary, String> {
        let format = *self.colr.get(paint_off).ok_or_else(|| {
            format!(
                "font face {} COLR v1 Paint offset {paint_off} out of bounds",
                self.face_index
            )
        })?;
        let need_len = |len: usize| -> Result<(), String> {
            if paint_off
                .checked_add(len)
                .is_none_or(|end| end > self.colr.len())
            {
                return Err(format!(
                    "font face {} COLR v1 Paint format {format} at offset {paint_off} is truncated",
                    self.face_index
                ));
            }
            Ok(())
        };

        let mut max_child_height = 0usize;
        let mut subtree_visits = 1usize;
        let mut has_unclipped_fill = false;
        match format {
            // PaintColrLayers
            1 => {
                need_len(6)?;
                let num_layers = self.colr[paint_off + 1] as usize;
                let first_layer = read_u32_be(self.colr, paint_off + 2).unwrap_or(0) as usize;
                if num_layers > 0 {
                    let layer_list_off = self.layer_list_off.ok_or_else(|| {
                        format!(
                            "font face {} COLR v1 PaintColrLayers references missing LayerList",
                            self.face_index
                        )
                    })?;
                    let end_layer = first_layer.checked_add(num_layers).ok_or_else(|| {
                        format!(
                            "font face {} COLR v1 PaintColrLayers range overflows",
                            self.face_index
                        )
                    })?;
                    if end_layer > self.layer_count {
                        return Err(format!(
                            "font face {} COLR v1 PaintColrLayers range {first_layer}..{end_layer} exceeds LayerList count {}",
                            self.face_index, self.layer_count
                        ));
                    }
                    for layer_idx in first_layer..end_layer {
                        let rel = read_u32_be(self.colr, layer_list_off + 4 + layer_idx * 4)
                            .unwrap_or(0) as usize;
                        if rel == 0 {
                            return Err(format!(
                                "font face {} COLR v1 LayerList entry {layer_idx} has null offset",
                                self.face_index
                            ));
                        }
                        let child_off = layer_list_off.checked_add(rel).ok_or_else(|| {
                            format!(
                                "font face {} COLR v1 LayerList offset overflows",
                                self.face_index
                            )
                        })?;
                        let child = self.validate_paint(child_off, depth + 1)?;
                        max_child_height = max_child_height.max(child.height + 1);
                        subtree_visits = subtree_visits.saturating_add(child.visits);
                        has_unclipped_fill |= child.has_unclipped_fill;
                    }
                }
            }
            // PaintSolid / PaintVarSolid
            2 | 3 => {
                need_len(if format == 2 { 5 } else { 9 })?;
                let pal_idx = read_u16_be(self.colr, paint_off + 1).unwrap_or(0);
                check_palette_index(
                    pal_idx,
                    self.num_palette_entries,
                    self.num_color_records,
                    self.face_index,
                )?;
                has_unclipped_fill = true;
            }
            // PaintLinearGradient / PaintVarLinearGradient / PaintRadialGradient / PaintVarRadialGradient
            4..=7 => {
                let is_var = matches!(format, 5 | 7);
                need_len(if is_var { 20 } else { 16 })?;
                let line_off = self.resolve_u24_child(paint_off, 1)?;
                let stops = self.validate_color_line(line_off, is_var)?;
                subtree_visits = subtree_visits.saturating_add(stops);
                has_unclipped_fill = true;
            }
            // PaintSweepGradient / PaintVarSweepGradient
            8 | 9 => {
                let is_var = format == 9;
                need_len(if is_var { 16 } else { 12 })?;
                let line_off = self.resolve_u24_child(paint_off, 1)?;
                let stops = self.validate_color_line(line_off, is_var)?;
                subtree_visits = subtree_visits.saturating_add(stops);
                has_unclipped_fill = true;
            }
            // PaintGlyph
            10 => {
                need_len(6)?;
                let child_off = self.resolve_u24_child(paint_off, 1)?;
                let gid = read_u16_be(self.colr, paint_off + 4).unwrap_or(u16::MAX) as usize;
                if gid >= self.num_glyphs {
                    return Err(format!(
                        "font face {} COLR v1 PaintGlyph references out-of-range glyph {gid} (numGlyphs {})",
                        self.face_index, self.num_glyphs
                    ));
                }
                let child = self.validate_paint(child_off, depth + 1)?;
                max_child_height = max_child_height.max(child.height + 1);
                subtree_visits = subtree_visits.saturating_add(child.visits);
                // PaintGlyph supplies the clip path for descendant fills.
                has_unclipped_fill = false;
            }
            // PaintColrGlyph
            11 => {
                need_len(3)?;
                let gid = read_u16_be(self.colr, paint_off + 1).unwrap_or(u16::MAX);
                if (gid as usize) >= self.num_glyphs {
                    return Err(format!(
                        "font face {} COLR v1 PaintColrGlyph references out-of-range glyph {gid}",
                        self.face_index
                    ));
                }
                let child_off = *self.base_glyph_paints.get(&gid).ok_or_else(|| {
                    format!(
                        "font face {} COLR v1 PaintColrGlyph references missing base color glyph {gid}",
                        self.face_index
                    )
                })?;
                let child = self.validate_paint(child_off, depth + 1)?;
                max_child_height = max_child_height.max(child.height + 1);
                subtree_visits = subtree_visits.saturating_add(child.visits);
                has_unclipped_fill |= child.has_unclipped_fill;
            }
            // PaintTransform / PaintVarTransform
            12 | 13 => {
                need_len(7)?;
                let child_off = self.resolve_u24_child(paint_off, 1)?;
                let affine_off = self.resolve_u24_child(paint_off, 4)?;
                let affine_len = if format == 12 { 24 } else { 28 };
                if affine_off
                    .checked_add(affine_len)
                    .is_none_or(|end| end > self.colr.len())
                {
                    return Err(format!(
                        "font face {} COLR v1 PaintTransform Affine2x3 exceeds table bounds",
                        self.face_index
                    ));
                }
                let child = self.validate_paint(child_off, depth + 1)?;
                max_child_height = max_child_height.max(child.height + 1);
                subtree_visits = subtree_visits.saturating_add(child.visits);
                has_unclipped_fill |= child.has_unclipped_fill;
            }
            // Transform wrappers with single child paintOffset at bytes 1..4
            14..=31 => {
                let expected_len = match format {
                    14 | 16 | 28 => 8,
                    15 | 17 | 29 => 12,
                    18 | 30 => 12,
                    19 | 31 => 16,
                    20 | 24 => 6,
                    21 | 25 => 10,
                    22 | 26 => 10,
                    23 | 27 => 14,
                    _ => unreachable!(),
                };
                need_len(expected_len)?;
                let child_off = self.resolve_u24_child(paint_off, 1)?;
                let child = self.validate_paint(child_off, depth + 1)?;
                max_child_height = max_child_height.max(child.height + 1);
                subtree_visits = subtree_visits.saturating_add(child.visits);
                has_unclipped_fill |= child.has_unclipped_fill;
            }
            // PaintComposite
            32 => {
                need_len(8)?;
                let src_off = self.resolve_u24_child(paint_off, 1)?;
                let dst_off = self.resolve_u24_child(paint_off, 5)?;
                let c1 = self.validate_paint(src_off, depth + 1)?;
                let c2 = self.validate_paint(dst_off, depth + 1)?;
                max_child_height = max_child_height.max(c1.height + 1).max(c2.height + 1);
                subtree_visits = subtree_visits
                    .saturating_add(c1.visits)
                    .saturating_add(c2.visits);
                has_unclipped_fill |= c1.has_unclipped_fill || c2.has_unclipped_fill;
            }
            other => {
                return Err(format!(
                    "font face {} has unknown COLR v1 Paint format {other}",
                    self.face_index
                ));
            }
        }
        Ok(PaintSummary {
            height: max_child_height,
            visits: subtree_visits,
            has_unclipped_fill,
        })
    }
}

/// Validates OpenType `COLR` (v0 and v1) against `CPAL` and `maxp.numGlyphs` (`R4-01`).
/// Rejects out-of-bounds palette indices, invalid glyph IDs, truncated lists, cycles, and
/// over-deep paint graphs before `krilla` can panic and abort on `Surface::drop`.
fn validate_colr_table(
    colr: &[u8],
    cpal_info: (u16, u16),
    num_glyphs: usize,
    face_index: u32,
) -> Result<(), String> {
    let (num_palette_entries, num_color_records) = cpal_info;
    if colr.len() < 14 {
        return Err(format!("font face {face_index} COLR table is truncated"));
    }
    let version = read_u16_be(colr, 0).unwrap_or(u16::MAX);
    if version > 1 {
        return Err(format!(
            "font face {face_index} has unsupported COLR version {version}"
        ));
    }

    let num_base = read_u16_be(colr, 2).unwrap_or(0) as usize;
    let base_off = read_u32_be(colr, 4).unwrap_or(0) as usize;
    let layer_off = read_u32_be(colr, 8).unwrap_or(0) as usize;
    let num_layers = read_u16_be(colr, 12).unwrap_or(0) as usize;

    if num_base > 0 {
        let base_end = base_off
            .checked_add(num_base * 6)
            .filter(|&end| end <= colr.len())
            .ok_or_else(|| {
                format!("font face {face_index} COLR v0 BaseGlyphRecords exceed table bounds")
            })?;
        let _ = base_end;
        for i in 0..num_base {
            let o = base_off + i * 6;
            let gid = read_u16_be(colr, o).unwrap_or(u16::MAX) as usize;
            let first = read_u16_be(colr, o + 2).unwrap_or(u16::MAX) as usize;
            let count = read_u16_be(colr, o + 4).unwrap_or(u16::MAX) as usize;
            if gid >= num_glyphs {
                return Err(format!(
                    "font face {face_index} COLR v0 base glyph {gid} exceeds numGlyphs {num_glyphs}"
                ));
            }
            if first.checked_add(count).is_none_or(|end| end > num_layers) {
                return Err(format!(
                    "font face {face_index} COLR v0 base glyph {gid} layer range exceeds numLayerRecords {num_layers}"
                ));
            }
        }
    }

    if num_layers > 0 {
        let layer_end = layer_off
            .checked_add(num_layers * 4)
            .filter(|&end| end <= colr.len())
            .ok_or_else(|| {
                format!("font face {face_index} COLR v0 LayerRecords exceed table bounds")
            })?;
        let _ = layer_end;
        for i in 0..num_layers {
            let o = layer_off + i * 4;
            let gid = read_u16_be(colr, o).unwrap_or(u16::MAX) as usize;
            let pal_idx = read_u16_be(colr, o + 2).unwrap_or(0);
            if gid >= num_glyphs {
                return Err(format!(
                    "font face {face_index} COLR v0 layer glyph {gid} exceeds numGlyphs {num_glyphs}"
                ));
            }
            check_palette_index(pal_idx, num_palette_entries, num_color_records, face_index)?;
        }
    }

    if version == 1 {
        if colr.len() < 34 {
            return Err(format!(
                "font face {face_index} COLR v1 header is truncated"
            ));
        }
        let base_list_off = read_u32_be(colr, 14).unwrap_or(0) as usize;
        let layer_list_off_raw = read_u32_be(colr, 18).unwrap_or(0) as usize;
        let clip_list_off = read_u32_be(colr, 22).unwrap_or(0) as usize;

        let (layer_list_off, layer_count) = if layer_list_off_raw != 0 {
            let count = read_u32_be(colr, layer_list_off_raw).ok_or_else(|| {
                format!("font face {face_index} COLR v1 LayerList header is truncated")
            })? as usize;
            let list_end = layer_list_off_raw
                .checked_add(4)
                .and_then(|o| o.checked_add(count.checked_mul(4)?))
                .ok_or_else(|| format!("font face {face_index} COLR v1 LayerList overflows"))?;
            if list_end > colr.len() {
                return Err(format!(
                    "font face {face_index} COLR v1 LayerList exceeds table bounds"
                ));
            }
            (Some(layer_list_off_raw), count)
        } else {
            (None, 0)
        };

        let mut clipped_ranges: Vec<(u16, u16)> = Vec::new();
        if clip_list_off != 0 {
            let fmt = *colr.get(clip_list_off).ok_or_else(|| {
                format!("font face {face_index} COLR v1 ClipList offset out of bounds")
            })?;
            if fmt != 1 {
                return Err(format!(
                    "font face {face_index} COLR v1 ClipList has invalid format {fmt}"
                ));
            }
            let num_clips = read_u32_be(colr, clip_list_off + 1).ok_or_else(|| {
                format!("font face {face_index} COLR v1 ClipList header truncated")
            })? as usize;
            if num_clips > MAX_COLR_PAINT_VISITS {
                return Err(format!(
                    "font face {face_index} COLR v1 ClipList exceeds maximum record budget ({MAX_COLR_PAINT_VISITS})"
                ));
            }
            let clips_end = clip_list_off
                .checked_add(5)
                .and_then(|o| o.checked_add(num_clips.checked_mul(7)?))
                .ok_or_else(|| format!("font face {face_index} COLR v1 ClipList overflows"))?;
            if clips_end > colr.len() {
                return Err(format!(
                    "font face {face_index} COLR v1 ClipList records exceed table bounds"
                ));
            }
            clipped_ranges.reserve(num_clips);
            for c in 0..num_clips {
                let c_off = clip_list_off + 5 + c * 7;
                let start_gid = read_u16_be(colr, c_off).unwrap_or(u16::MAX) as usize;
                let end_gid = read_u16_be(colr, c_off + 2).unwrap_or(0) as usize;
                let box_rel = read_u24_be(colr, c_off + 4).unwrap_or(0) as usize;
                if start_gid > end_gid || end_gid >= num_glyphs {
                    return Err(format!(
                        "font face {face_index} COLR v1 ClipList record {c} has invalid glyph range {start_gid}..={end_gid}"
                    ));
                }
                clipped_ranges.push((start_gid as u16, end_gid as u16));
                let box_off = clip_list_off.checked_add(box_rel).ok_or_else(|| {
                    format!("font face {face_index} COLR v1 ClipBox offset overflows")
                })?;
                let box_fmt = *colr.get(box_off).ok_or_else(|| {
                    format!("font face {face_index} COLR v1 ClipBox offset out of bounds")
                })?;
                let box_len = match box_fmt {
                    1 => 9usize,
                    2 => 13usize,
                    _ => {
                        return Err(format!(
                            "font face {face_index} COLR v1 ClipBox has invalid format {box_fmt}"
                        ));
                    }
                };
                if box_off
                    .checked_add(box_len)
                    .is_none_or(|end| end > colr.len())
                {
                    return Err(format!(
                        "font face {face_index} COLR v1 ClipBox exceeds table bounds"
                    ));
                }
            }
        }

        if base_list_off != 0 {
            let num_records = read_u32_be(colr, base_list_off).ok_or_else(|| {
                format!("font face {face_index} COLR v1 BaseGlyphList header truncated")
            })? as usize;
            if num_records > MAX_COLR_PAINT_VISITS {
                return Err(format!(
                    "font face {face_index} COLR v1 BaseGlyphList exceeds maximum record budget ({MAX_COLR_PAINT_VISITS})"
                ));
            }
            let list_end = base_list_off
                .checked_add(4)
                .and_then(|o| o.checked_add(num_records.checked_mul(6)?))
                .ok_or_else(|| format!("font face {face_index} COLR v1 BaseGlyphList overflows"))?;
            if list_end > colr.len() {
                return Err(format!(
                    "font face {face_index} COLR v1 BaseGlyphList exceeds table bounds"
                ));
            }
            let mut base_glyph_paints = HashMap::with_capacity(num_records);
            let mut root_entries = Vec::with_capacity(num_records);
            for i in 0..num_records {
                let rec_off = base_list_off + 4 + i * 6;
                let gid = read_u16_be(colr, rec_off).unwrap_or(u16::MAX);
                let rel = read_u32_be(colr, rec_off + 2).unwrap_or(0) as usize;
                if (gid as usize) >= num_glyphs {
                    return Err(format!(
                        "font face {face_index} COLR v1 base glyph {gid} exceeds numGlyphs {num_glyphs}"
                    ));
                }
                if rel == 0 {
                    return Err(format!(
                        "font face {face_index} COLR v1 base glyph {gid} has null Paint offset"
                    ));
                }
                let paint_off = base_list_off.checked_add(rel).ok_or_else(|| {
                    format!("font face {face_index} COLR v1 Paint offset overflows")
                })?;
                if paint_off >= colr.len() {
                    return Err(format!(
                        "font face {face_index} COLR v1 base glyph {gid} Paint offset out of bounds"
                    ));
                }
                base_glyph_paints.insert(gid, paint_off);
                root_entries.push((gid, paint_off));
            }
            let mut ctx = ColrV1Ctx {
                colr,
                face_index,
                num_glyphs,
                num_palette_entries,
                num_color_records,
                layer_list_off,
                layer_count,
                base_glyph_paints,
                in_stack: HashSet::new(),
                memo: HashMap::new(),
                paint_visits: 0,
            };
            for (gid, root_off) in root_entries {
                let summary = ctx.validate_paint(root_off, 0)?;
                let has_clip_box = clipped_ranges.iter().any(|&(s, e)| gid >= s && gid <= e);
                if summary.has_unclipped_fill && !has_clip_box {
                    return Err(format!(
                        "font face {face_index} COLR v1 base glyph {gid} paints fill without an enclosing PaintGlyph or ClipBox"
                    ));
                }
            }
        }
    }

    Ok(())
}

fn validate_simple_glyph(
    glyph: &[u8],
    num_contours: usize,
    gid: usize,
    face_index: u32,
    flags_buf: &mut Vec<u8>,
) -> Result<(), String> {
    if num_contours == 0 {
        return Ok(());
    }
    let end_pts_end = 10usize
        .checked_add(num_contours * 2)
        .filter(|&end| end + 2 <= glyph.len())
        .ok_or_else(|| {
            format!("font face {face_index} simple glyph {gid} contour endpoints truncated")
        })?;

    let mut prev_end = 0u16;
    for c in 0..num_contours {
        let end_pt = read_u16_be(glyph, 10 + c * 2).unwrap_or(0);
        if c > 0 && end_pt < prev_end {
            return Err(format!(
                "font face {face_index} simple glyph {gid} contour {c} endpoint is non-monotonic"
            ));
        }
        prev_end = end_pt;
    }
    let num_points = prev_end as usize + 1;

    let instr_len = read_u16_be(glyph, end_pts_end).unwrap_or(0) as usize;
    let mut pos = end_pts_end + 2;
    pos = pos
        .checked_add(instr_len)
        .filter(|&end| end <= glyph.len())
        .ok_or_else(|| {
            format!("font face {face_index} simple glyph {gid} instructions exceed glyph record")
        })?;

    flags_buf.clear();
    flags_buf.reserve(num_points);
    let mut x_stream_len = 0usize;
    let mut y_stream_len = 0usize;
    while flags_buf.len() < num_points {
        let flag = *glyph.get(pos).ok_or_else(|| {
            format!("font face {face_index} simple glyph {gid} flags stream is truncated")
        })?;
        pos += 1;
        let count = if flag & 0x08 != 0 {
            let repeat = *glyph.get(pos).ok_or_else(|| {
                format!("font face {face_index} simple glyph {gid} repeat count is truncated")
            })?;
            pos += 1;
            repeat as usize + 1
        } else {
            1
        };
        if flags_buf.len() + count > num_points {
            return Err(format!(
                "font face {face_index} simple glyph {gid} repeat flags exceed point count"
            ));
        }
        let x_bytes = if flag & 0x02 != 0 {
            1usize
        } else if flag & 0x10 != 0 {
            0usize
        } else {
            2usize
        };
        let y_bytes = if flag & 0x04 != 0 {
            1usize
        } else if flag & 0x20 != 0 {
            0usize
        } else {
            2usize
        };
        x_stream_len += x_bytes * count;
        y_stream_len += y_bytes * count;
        flags_buf.resize(flags_buf.len() + count, flag);
    }

    let y_start = pos
        .checked_add(x_stream_len)
        .ok_or_else(|| format!("font face {face_index} simple glyph {gid} x stream overflows"))?;
    let coords_end = y_start
        .checked_add(y_stream_len)
        .filter(|&end| end <= glyph.len())
        .ok_or_else(|| {
            format!("font face {face_index} simple glyph {gid} coordinate stream is truncated")
        })?;
    let _ = coords_end;

    // Decode point coordinates to guard against computed `ttf_parser::Rect::width()`/`height()`
    // i16 subtraction overflow in debug SVG previews (`R4-20`).
    let mut x_pos = pos;
    let mut y_pos = y_start;
    let mut cur_x: i32 = 0;
    let mut cur_y: i32 = 0;
    let mut min_x: i32 = i32::MAX;
    let mut max_x: i32 = i32::MIN;
    let mut min_y: i32 = i32::MAX;
    let mut max_y: i32 = i32::MIN;

    for &flag in flags_buf.iter() {
        let dx: i32 = if flag & 0x02 != 0 {
            let v = glyph[x_pos] as i32;
            x_pos += 1;
            if flag & 0x10 != 0 { v } else { -v }
        } else if flag & 0x10 != 0 {
            0
        } else {
            let v = i16::from_be_bytes([glyph[x_pos], glyph[x_pos + 1]]) as i32;
            x_pos += 2;
            v
        };
        let dy: i32 = if flag & 0x04 != 0 {
            let v = glyph[y_pos] as i32;
            y_pos += 1;
            if flag & 0x20 != 0 { v } else { -v }
        } else if flag & 0x20 != 0 {
            0
        } else {
            let v = i16::from_be_bytes([glyph[y_pos], glyph[y_pos + 1]]) as i32;
            y_pos += 2;
            v
        };
        cur_x = cur_x.saturating_add(dx);
        cur_y = cur_y.saturating_add(dy);
        min_x = min_x.min(cur_x);
        max_x = max_x.max(cur_x);
        min_y = min_y.min(cur_y);
        max_y = max_y.max(cur_y);
    }

    if max_x - min_x > i16::MAX as i32 || max_y - min_y > i16::MAX as i32 {
        return Err(format!(
            "font face {face_index} simple glyph {gid} outline extent exceeds i16 bounding box range"
        ));
    }

    Ok(())
}

fn validate_composite_glyph(
    glyph: &[u8],
    gid: usize,
    num_glyphs: usize,
    face_index: u32,
    components_out: &mut Vec<u16>,
) -> Result<(), String> {
    const ARG_1_AND_2_ARE_WORDS: u16 = 0x0001;
    const WE_HAVE_A_SCALE: u16 = 0x0008;
    const MORE_COMPONENTS: u16 = 0x0020;
    const WE_HAVE_AN_X_AND_Y_SCALE: u16 = 0x0040;
    const WE_HAVE_A_TWO_BY_TWO: u16 = 0x0080;

    let mut pos = 10usize;
    loop {
        let flags = read_u16_be(glyph, pos).ok_or_else(|| {
            format!("font face {face_index} composite glyph {gid} component flags truncated")
        })?;
        let comp_gid = read_u16_be(glyph, pos + 2).ok_or_else(|| {
            format!("font face {face_index} composite glyph {gid} component glyph ID truncated")
        })?;
        pos += 4;

        if (comp_gid as usize) >= num_glyphs {
            return Err(format!(
                "font face {face_index} composite glyph {gid} references out-of-range component glyph {comp_gid} (numGlyphs {num_glyphs})"
            ));
        }
        components_out.push(comp_gid);

        let args_len = if flags & ARG_1_AND_2_ARE_WORDS != 0 {
            4usize
        } else {
            2usize
        };
        let xform_len = if flags & WE_HAVE_A_SCALE != 0 {
            2usize
        } else if flags & WE_HAVE_AN_X_AND_Y_SCALE != 0 {
            4usize
        } else if flags & WE_HAVE_A_TWO_BY_TWO != 0 {
            8usize
        } else {
            0usize
        };
        pos = pos
            .checked_add(args_len + xform_len)
            .filter(|&end| end <= glyph.len())
            .ok_or_else(|| {
                format!(
                    "font face {face_index} composite glyph {gid} component record is truncated"
                )
            })?;

        if flags & MORE_COMPONENTS == 0 {
            break;
        }
    }
    Ok(())
}

fn check_composite_acyclic(
    gid: u16,
    graph: &HashMap<u16, Vec<u16>>,
    depth: usize,
    in_stack: &mut HashSet<u16>,
    memo_height: &mut HashMap<u16, usize>,
    face_index: u32,
) -> Result<usize, String> {
    if depth > MAX_COMPOSITE_GLYPH_DEPTH {
        return Err(format!(
            "font face {face_index} composite glyph {gid} exceeds maximum nesting depth {MAX_COMPOSITE_GLYPH_DEPTH}"
        ));
    }
    let Some(children) = graph.get(&gid) else {
        return Ok(0);
    };
    if !in_stack.insert(gid) {
        return Err(format!(
            "font face {face_index} composite glyph {gid} contains a component cycle"
        ));
    }
    if let Some(&h) = memo_height.get(&gid) {
        in_stack.remove(&gid);
        if depth.saturating_add(h) > MAX_COMPOSITE_GLYPH_DEPTH {
            return Err(format!(
                "font face {face_index} composite glyph {gid} exceeds maximum nesting depth {MAX_COMPOSITE_GLYPH_DEPTH}"
            ));
        }
        return Ok(h);
    }
    let mut max_h = 0usize;
    for &child in children {
        let ch =
            check_composite_acyclic(child, graph, depth + 1, in_stack, memo_height, face_index)?;
        max_h = max_h.max(ch + 1);
    }
    in_stack.remove(&gid);
    memo_height.insert(gid, max_h);
    Ok(max_h)
}

/// Validates TrueType `loca` + every glyph record in `glyf` (`R4-08`, `R4-20`).
fn validate_glyf_and_loca(
    glyf: &[u8],
    loca: &[u8],
    index_to_loc_format: i16,
    num_glyphs: usize,
    face_index: u32,
) -> Result<(), String> {
    let entry_size: usize = match index_to_loc_format {
        0 => 2,
        1 => 4,
        other => {
            return Err(format!(
                "font face {face_index} has invalid head.indexToLocFormat ({other})"
            ));
        }
    };
    let entry_count = num_glyphs + 1;
    let required_loca_len = entry_count * entry_size;
    if loca.len() < required_loca_len {
        return Err(format!(
            "font face {face_index} loca table is truncated ({} < {required_loca_len} bytes for {num_glyphs} glyphs)",
            loca.len()
        ));
    }
    if glyf.is_empty() {
        return Err(format!("font face {face_index} has an empty glyf table"));
    }

    let read_loca = |i: usize| -> usize {
        if index_to_loc_format == 0 {
            (u16::from_be_bytes([loca[i * 2], loca[i * 2 + 1]]) as usize) * 2
        } else {
            u32::from_be_bytes([
                loca[i * 4],
                loca[i * 4 + 1],
                loca[i * 4 + 2],
                loca[i * 4 + 3],
            ]) as usize
        }
    };

    let mut prev_off = read_loca(0);
    let mut flags_buf = Vec::new();
    let mut composite_graph: HashMap<u16, Vec<u16>> = HashMap::new();

    for gid in 0..num_glyphs {
        let next_off = read_loca(gid + 1);
        if next_off < prev_off {
            return Err(format!(
                "font face {face_index} loca table is non-monotonic at glyph {} ({next_off} < {prev_off})",
                gid + 1
            ));
        }
        if next_off > glyf.len() {
            return Err(format!(
                "font face {face_index} loca end offset {next_off} exceeds glyf table length {}",
                glyf.len()
            ));
        }
        if next_off > prev_off {
            let glyph = &glyf[prev_off..next_off];
            if glyph.len() < 10 {
                return Err(format!(
                    "font face {face_index} glyph {gid} header is truncated ({} bytes)",
                    glyph.len()
                ));
            }
            let num_contours = i16::from_be_bytes([glyph[0], glyph[1]]);
            let x_min = i16::from_be_bytes([glyph[2], glyph[3]]);
            let y_min = i16::from_be_bytes([glyph[4], glyph[5]]);
            let x_max = i16::from_be_bytes([glyph[6], glyph[7]]);
            let y_max = i16::from_be_bytes([glyph[8], glyph[9]]);
            if !rect_has_safe_i16_extent(x_min, y_min, x_max, y_max) {
                return Err(format!(
                    "font face {face_index} glyph {gid} bounding box extent overflows i16"
                ));
            }
            if num_contours >= 0 {
                validate_simple_glyph(
                    glyph,
                    num_contours as usize,
                    gid,
                    face_index,
                    &mut flags_buf,
                )?;
            } else {
                let mut comps = Vec::new();
                validate_composite_glyph(glyph, gid, num_glyphs, face_index, &mut comps)?;
                if let Ok(gid_u16) = u16::try_from(gid) {
                    composite_graph.insert(gid_u16, comps);
                }
            }
        }
        prev_off = next_off;
    }

    if !composite_graph.is_empty() {
        let mut in_stack = HashSet::new();
        let mut memo_height = HashMap::new();
        for &gid in composite_graph.keys() {
            check_composite_acyclic(
                gid,
                &composite_graph,
                0,
                &mut in_stack,
                &mut memo_height,
                face_index,
            )?;
        }
    }

    Ok(())
}

/// Fast structural SFNT table check run on every face BEFORE `Font::new` / Typst / `krilla`
/// (`R3A-02`, `R3B-08`, `R4-01`, `R4-02`, `R4-08`, `R4-09`, `R4-20`):
/// 1. Every table record satisfies `offset + length <= bytes.len()`.
/// 2. `cmap` encoding records and subtables (including format 4/10/12/13) stay within Unicode bounds
///    so `FontInfo::from_ttf` can never OOM on a 4.5 KB range bomb.
/// 3. `head`, `maxp`, `hhea`, `hmtx`, and `post` headers/arrays stay within bounds and `head`
///    `fontBBox` does not overflow `i16` subtraction.
/// 4. For TrueType (`glyf`/`loca`), validates `loca` monotonicity and EVERY simple/composite glyph
///    record (`component_gid < numGlyphs`, acyclic composite graph, coordinate stream bounds, and
///    header + outline bbox `i16` extent safety).
/// 5. For `COLR` (v0 and v1) and `CPAL`, validates all base/layer/paint records, glyph IDs, palette
///    indices, and paint graph cycles/depth so `krilla` can never panic/abort on `Surface::drop`.
/// 6. For CFF / CFF2, validates table bounds and header size.
/// 7. Returns a `FaceProbeSignature` hashing the face's ENTIRE sorted SFNT table directory so `.ttc`
///    sibling faces with ANY differing table record are never skipped.
pub(super) fn validate_sfnt_face_tables(
    bytes: &[u8],
    face_index: u32,
) -> Result<FaceProbeSignature, String> {
    validate_sfnt_face_tables_inner(bytes, face_index, true)
}

/// Fast pre-parse SFNT safety validation for host OS system fonts (`add_system_font_bytes`).
/// Strictly validates crash/OOM tables (`cmap`, `COLR`/`CPAL`, `head`, `maxp`, `hhea`, `hmtx`,
/// `post`, `CFF`/`CFF2`) while tolerating out-of-bounds optional tables such as `OS/2` (which
/// `ttf_parser` ignores for local rendering and `font_file_embed_policy` fails closed on).
pub(super) fn validate_system_sfnt_face_tables(
    bytes: &[u8],
    face_index: u32,
) -> Result<(), String> {
    validate_sfnt_face_tables_inner(bytes, face_index, false).map(|_| ())
}

fn validate_sfnt_face_tables_inner(
    bytes: &[u8],
    face_index: u32,
    strict_full: bool,
) -> Result<FaceProbeSignature, String> {
    let dir_offset = if bytes.starts_with(b"ttcf") {
        let Some(count_bytes) = bytes.get(8..12) else {
            return Err("font collection header is truncated".into());
        };
        let num_fonts = u32::from_be_bytes([
            count_bytes[0],
            count_bytes[1],
            count_bytes[2],
            count_bytes[3],
        ]);
        if face_index >= num_fonts {
            return Err(format!(
                "font collection face index {face_index} out of range ({num_fonts})"
            ));
        }
        let pos = (face_index as usize)
            .checked_mul(4)
            .and_then(|o| o.checked_add(12))
            .ok_or_else(|| "font collection offset overflows".to_string())?;
        let off_bytes = bytes
            .get(pos..pos + 4)
            .ok_or_else(|| "font collection offset table is truncated".to_string())?;
        u32::from_be_bytes([off_bytes[0], off_bytes[1], off_bytes[2], off_bytes[3]]) as usize
    } else if face_index == 0 {
        0
    } else {
        return Err(format!(
            "single-face font cannot address face index {face_index}"
        ));
    };

    let header = dir_offset
        .checked_add(12)
        .and_then(|end| bytes.get(dir_offset..end))
        .ok_or_else(|| format!("font face {face_index} SFNT header is truncated"))?;
    if !matches!(
        &header[..4],
        b"\x00\x01\x00\x00" | b"OTTO" | b"true" | b"typ1"
    ) {
        return Err(format!(
            "font face {face_index} has unrecognized SFNT signature"
        ));
    }
    let num_tables = u16::from_be_bytes([header[4], header[5]]) as usize;
    if num_tables == 0 {
        return Err(format!("font face {face_index} table directory is empty"));
    }
    let records_start = dir_offset
        .checked_add(12)
        .ok_or_else(|| format!("font face {face_index} table directory offset overflows"))?;
    let records_end = num_tables
        .checked_mul(16)
        .and_then(|n| records_start.checked_add(n))
        .ok_or_else(|| format!("font face {face_index} table directory overflows"))?;
    let records = bytes
        .get(records_start..records_end)
        .ok_or_else(|| format!("font face {face_index} table directory is truncated"))?;

    let mut glyf: Option<(u32, u32)> = None;
    let mut loca: Option<(u32, u32)> = None;
    let mut head: Option<(u32, u32)> = None;
    let mut maxp: Option<(u32, u32)> = None;
    let mut hhea: Option<(u32, u32)> = None;
    let mut hmtx: Option<(u32, u32)> = None;
    let mut post: Option<(u32, u32)> = None;
    let mut cff: Option<(u32, u32)> = None;
    let mut cff2: Option<(u32, u32)> = None;
    let mut cmap: Option<(u32, u32)> = None;
    let mut colr: Option<(u32, u32)> = None;
    let mut cpal: Option<(u32, u32)> = None;

    let mut all_records: Vec<([u8; 4], u32, u32)> = Vec::with_capacity(num_tables);
    for rec in records.as_chunks::<16>().0 {
        let tag = [rec[0], rec[1], rec[2], rec[3]];
        let raw_off = u32::from_be_bytes([rec[8], rec[9], rec[10], rec[11]]);
        let raw_len = u32::from_be_bytes([rec[12], rec[13], rec[14], rec[15]]);
        let off = raw_off as usize;
        let len = raw_len as usize;
        let in_bounds = off.checked_add(len).is_some_and(|end| end <= bytes.len());
        let is_checked_table = matches!(
            &tag,
            b"glyf"
                | b"loca"
                | b"head"
                | b"maxp"
                | b"hhea"
                | b"hmtx"
                | b"post"
                | b"CFF "
                | b"CFF2"
                | b"cmap"
                | b"COLR"
                | b"CPAL"
        );
        if !in_bounds {
            if strict_full || is_checked_table {
                return Err(format!(
                    "font face {face_index} table '{}' exceeds file bounds",
                    String::from_utf8_lossy(&tag)
                ));
            }
            continue;
        }
        all_records.push((tag, raw_off, raw_len));
        match &tag {
            b"glyf" => glyf = Some((raw_off, raw_len)),
            b"loca" => loca = Some((raw_off, raw_len)),
            b"head" => head = Some((raw_off, raw_len)),
            b"maxp" => maxp = Some((raw_off, raw_len)),
            b"hhea" => hhea = Some((raw_off, raw_len)),
            b"hmtx" => hmtx = Some((raw_off, raw_len)),
            b"post" => post = Some((raw_off, raw_len)),
            b"CFF " => cff = Some((raw_off, raw_len)),
            b"CFF2" => cff2 = Some((raw_off, raw_len)),
            b"cmap" => cmap = Some((raw_off, raw_len)),
            b"COLR" => colr = Some((raw_off, raw_len)),
            b"CPAL" => cpal = Some((raw_off, raw_len)),
            _ => {}
        }
    }

    // Reject duplicate 4-byte SFNT table tags (`F1`): parsers disagree on whether first or last
    // duplicate wins (`read-fonts`/`krilla` picks the first unsorted match), so any duplicate tag
    // can smuggle an unvalidated `CPAL`/`COLR`/`glyf`/`cmap` table past validation.
    all_records.sort_unstable();
    for pair in all_records.windows(2) {
        if pair[0].0 == pair[1].0 {
            return Err(format!(
                "font face {face_index} has duplicate SFNT table tag '{}'",
                String::from_utf8_lossy(&pair[0].0)
            ));
        }
    }

    let table_slice = |entry: (u32, u32)| -> &[u8] {
        let start = entry.0 as usize;
        &bytes[start..start + entry.1 as usize]
    };

    if let Some(cmap_entry) = cmap {
        validate_cmap_table(table_slice(cmap_entry), face_index)?;
    }

    let mut head_loca_fmt: Option<i16> = None;
    if let Some(head_entry) = head {
        let head_slice = table_slice(head_entry);
        if head_slice.len() < 54 {
            return Err(format!("font face {face_index} head table is truncated"));
        }
        let upem = u16::from_be_bytes([head_slice[18], head_slice[19]]);
        if upem == 0 {
            return Err(format!("font face {face_index} head.unitsPerEm is zero"));
        }
        let x_min = i16::from_be_bytes([head_slice[36], head_slice[37]]);
        let y_min = i16::from_be_bytes([head_slice[38], head_slice[39]]);
        let x_max = i16::from_be_bytes([head_slice[40], head_slice[41]]);
        let y_max = i16::from_be_bytes([head_slice[42], head_slice[43]]);
        if !rect_has_safe_i16_extent(x_min, y_min, x_max, y_max) {
            return Err(format!(
                "font face {face_index} head fontBBox extent overflows i16"
            ));
        }
        head_loca_fmt = Some(i16::from_be_bytes([head_slice[50], head_slice[51]]));
    }

    let mut num_glyphs_opt: Option<usize> = None;
    if let Some(maxp_entry) = maxp {
        let maxp_slice = table_slice(maxp_entry);
        if maxp_slice.len() < 6 {
            return Err(format!("font face {face_index} maxp table is truncated"));
        }
        let n = u16::from_be_bytes([maxp_slice[4], maxp_slice[5]]) as usize;
        if n == 0 {
            return Err(format!("font face {face_index} maxp declares zero glyphs"));
        }
        num_glyphs_opt = Some(n);
    }

    if let Some(hhea_entry) = hhea {
        let hhea_slice = table_slice(hhea_entry);
        if hhea_slice.len() < 36 {
            return Err(format!("font face {face_index} hhea table is truncated"));
        }
        let num_h_metrics = u16::from_be_bytes([hhea_slice[34], hhea_slice[35]]) as usize;
        if num_h_metrics == 0 {
            return Err(format!(
                "font face {face_index} hhea.numberOfHMetrics is zero"
            ));
        }
        if let Some(num_glyphs) = num_glyphs_opt {
            if num_h_metrics > num_glyphs {
                return Err(format!(
                    "font face {face_index} hhea.numberOfHMetrics ({num_h_metrics}) exceeds numGlyphs ({num_glyphs})"
                ));
            }
            if let Some(hmtx_entry) = hmtx {
                let required_hmtx = num_h_metrics * 4 + (num_glyphs - num_h_metrics) * 2;
                if (hmtx_entry.1 as usize) < required_hmtx {
                    return Err(format!(
                        "font face {face_index} hmtx table is truncated ({} < {required_hmtx} bytes)",
                        hmtx_entry.1
                    ));
                }
            }
        }
    }

    if let Some(post_entry) = post {
        let post_slice = table_slice(post_entry);
        if post_slice.len() < 32 {
            return Err(format!("font face {face_index} post table is truncated"));
        }
        let post_version =
            u32::from_be_bytes([post_slice[0], post_slice[1], post_slice[2], post_slice[3]]);
        if post_version == 0x0002_0000 {
            let post_num_glyphs = read_u16_be(post_slice, 32)
                .ok_or_else(|| format!("font face {face_index} post v2.0 header is truncated"))?
                as usize;
            let required_post = 34usize + post_num_glyphs * 2;
            if post_slice.len() < required_post {
                return Err(format!(
                    "font face {face_index} post v2.0 glyphNameIndex array is truncated"
                ));
            }
        }
    }

    if strict_full && (glyf.is_some() || loca.is_some()) {
        let glyf_entry =
            glyf.ok_or_else(|| format!("font face {face_index} is missing glyf table"))?;
        let loca_entry =
            loca.ok_or_else(|| format!("font face {face_index} is missing loca table"))?;
        let index_to_loc_format =
            head_loca_fmt.ok_or_else(|| format!("font face {face_index} is missing head table"))?;
        let num_glyphs = num_glyphs_opt
            .ok_or_else(|| format!("font face {face_index} is missing maxp table"))?;
        validate_glyf_and_loca(
            table_slice(glyf_entry),
            table_slice(loca_entry),
            index_to_loc_format,
            num_glyphs,
            face_index,
        )?;
    }

    if let Some(cff_entry) = cff {
        let cff_slice = table_slice(cff_entry);
        if cff_slice.len() < 4 {
            return Err(format!("font face {face_index} CFF table is truncated"));
        }
        let hdr_size = cff_slice[2] as usize;
        if cff_slice[0] != 1
            || hdr_size < 4
            || hdr_size > cff_slice.len()
            || !(1..=4).contains(&cff_slice[3])
        {
            return Err(format!("font face {face_index} has invalid CFF header"));
        }
    }

    if let Some(cff2_entry) = cff2 {
        let cff2_slice = table_slice(cff2_entry);
        if cff2_slice.len() < 5 {
            return Err(format!("font face {face_index} CFF2 table is truncated"));
        }
        let hdr_size = cff2_slice[2] as usize;
        if cff2_slice[0] != 2 || hdr_size < 5 || hdr_size > cff2_slice.len() {
            return Err(format!("font face {face_index} has invalid CFF2 header"));
        }
    }

    let cpal_info = if let Some(cpal_entry) = cpal {
        Some(validate_cpal_table(table_slice(cpal_entry), face_index)?)
    } else {
        None
    };

    if let Some(colr_entry) = colr {
        let cpal_info = cpal_info
            .ok_or_else(|| format!("font face {face_index} has COLR table without a CPAL table"))?;
        let num_glyphs = num_glyphs_opt
            .ok_or_else(|| format!("font face {face_index} COLR table requires maxp table"))?;
        validate_colr_table(table_slice(colr_entry), cpal_info, num_glyphs, face_index)?;
    }

    let mut digest_input = Vec::with_capacity(4 + all_records.len() * 12);
    digest_input.extend_from_slice(&header[..4]);
    for (tag, raw_off, raw_len) in all_records {
        digest_input.extend_from_slice(&tag);
        digest_input.extend_from_slice(&raw_off.to_be_bytes());
        digest_input.extend_from_slice(&raw_len.to_be_bytes());
    }
    let table_dir_digest = sha256_bytes(&digest_input);

    Ok(FaceProbeSignature {
        table_dir_digest,
        has_outlines: glyf.is_some() || cff.is_some() || cff2.is_some(),
        #[cfg(test)]
        glyf,
        #[cfg(test)]
        loca,
    })
}

struct NoopOutlineBuilder;

impl ttf_parser::OutlineBuilder for NoopOutlineBuilder {
    fn move_to(&mut self, _x: f32, _y: f32) {}
    fn line_to(&mut self, _x: f32, _y: f32) {}
    fn quad_to(&mut self, _x1: f32, _y1: f32, _x: f32, _y: f32) {}
    fn curve_to(&mut self, _x1: f32, _y1: f32, _x2: f32, _y2: f32, _x: f32, _y: f32) {}
    fn close(&mut self) {}
}

/// Validates computed outline bounding boxes for CFF/CFF2 fonts (plus every CFF CharString) and
/// composite TrueType glyphs so shifted composite or CFF outlines cannot overflow `ttf_parser::Rect`
/// subtraction in debug SVG previews or fail subsetting outside the 4 sample glyphs (`R4-08`, `R4-20`).
pub(super) fn validate_face_outlines_and_bboxes(
    ttf_face: &ttf_parser::Face<'_>,
) -> Result<(), String> {
    let global = ttf_face.global_bounding_box();
    if !rect_has_safe_i16_extent(global.x_min, global.y_min, global.x_max, global.y_max) {
        return Err("font global bounding box extent overflows i16".into());
    }
    let num_glyphs = ttf_face.number_of_glyphs();
    if let Some(ref cff) = ttf_face.tables().cff {
        let mut sink = NoopOutlineBuilder;
        for gid in 0..num_glyphs {
            match cff.outline(ttf_parser::GlyphId(gid), &mut sink) {
                Ok(rect) => {
                    if !rect_has_safe_i16_extent(rect.x_min, rect.y_min, rect.x_max, rect.y_max) {
                        return Err(format!(
                            "font CFF glyph {gid} bounding box extent overflows i16"
                        ));
                    }
                }
                Err(ttf_parser::CFFError::ZeroBBox) => {}
                Err(_) => {
                    return Err(format!("font CFF glyph {gid} has an unreadable CharString"));
                }
            }
        }
    } else if let Some(ref cff2) = ttf_face.tables().cff2 {
        let mut sink = NoopOutlineBuilder;
        let coords = ttf_face.variation_coordinates();
        for gid in 0..num_glyphs {
            match cff2.outline(coords, ttf_parser::GlyphId(gid), &mut sink) {
                Ok(rect) => {
                    if !rect_has_safe_i16_extent(rect.x_min, rect.y_min, rect.x_max, rect.y_max) {
                        return Err(format!(
                            "font CFF2 glyph {gid} bounding box extent overflows i16"
                        ));
                    }
                }
                Err(ttf_parser::CFFError::ZeroBBox) => {}
                Err(_) => {
                    return Err(format!(
                        "font CFF2 glyph {gid} has an unreadable CharString"
                    ));
                }
            }
        }
    } else if ttf_face.tables().glyf.is_some() {
        // Simple glyph headers and coordinates were already validated in `validate_sfnt_face_tables`;
        // verify composite glyph outlines via `ttf_parser` so shifted component offsets also stay
        // within safe `i16` bbox extent.
        if let (Some(glyf), Some(loca), Some(head)) = (
            ttf_face
                .raw_face()
                .table(ttf_parser::Tag::from_bytes(b"glyf")),
            ttf_face
                .raw_face()
                .table(ttf_parser::Tag::from_bytes(b"loca")),
            ttf_face
                .raw_face()
                .table(ttf_parser::Tag::from_bytes(b"head")),
        ) && head.len() >= 52
        {
            let fmt = i16::from_be_bytes([head[50], head[51]]);
            let mut sink = NoopOutlineBuilder;
            for gid in 0..num_glyphs {
                let i = gid as usize;
                let (start, end) = if fmt == 0 {
                    let Some(s) = read_u16_be(loca, i * 2) else {
                        break;
                    };
                    let Some(e) = read_u16_be(loca, (i + 1) * 2) else {
                        break;
                    };
                    ((s as usize) * 2, (e as usize) * 2)
                } else {
                    let Some(s) = read_u32_be(loca, i * 4) else {
                        break;
                    };
                    let Some(e) = read_u32_be(loca, (i + 1) * 4) else {
                        break;
                    };
                    (s as usize, e as usize)
                };
                if end > start
                    && let Some(slice) = glyf.get(start..end)
                    && slice.len() >= 2
                    && i16::from_be_bytes([slice[0], slice[1]]) < 0
                    && let Some(rect) = ttf_face.outline_glyph(ttf_parser::GlyphId(gid), &mut sink)
                    && !rect_has_safe_i16_extent(rect.x_min, rect.y_min, rect.x_max, rect.y_max)
                {
                    return Err(format!(
                        "font composite glyph {gid} bounding box extent overflows i16"
                    ));
                }
            }
        }
    }
    Ok(())
}

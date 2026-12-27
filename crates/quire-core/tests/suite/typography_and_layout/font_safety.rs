#[cfg(not(debug_assertions))]
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::Command;
#[cfg(debug_assertions)]
use std::time::Instant;
#[cfg(not(debug_assertions))]
use std::time::{Duration, Instant};

use quire_core::policy::MAX_TTC_FACES;
use quire_core::testkit::{SeededRng, run_seeded};
use quire_core::typeset::{
    FontAdmissionErrorCode, FontColorFormat, admit_font_bytes, validate_font_for_typst,
};
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration as TypstDuration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;
use typst_pdf::PdfOptions;

use crate::common;

type SfntTableList = Vec<([u8; 4], Vec<u8>)>;

fn unpack_sfnt(ttf: &[u8]) -> ([u8; 4], SfntTableList) {
    let ver = [ttf[0], ttf[1], ttf[2], ttf[3]];
    let n = u16::from_be_bytes([ttf[4], ttf[5]]) as usize;
    let mut tables = Vec::with_capacity(n);
    for i in 0..n {
        let rec = 12 + i * 16;
        let tag = [ttf[rec], ttf[rec + 1], ttf[rec + 2], ttf[rec + 3]];
        let off =
            u32::from_be_bytes([ttf[rec + 8], ttf[rec + 9], ttf[rec + 10], ttf[rec + 11]]) as usize;
        let len = u32::from_be_bytes([ttf[rec + 12], ttf[rec + 13], ttf[rec + 14], ttf[rec + 15]])
            as usize;
        tables.push((tag, ttf[off..off + len].to_vec()));
    }
    (ver, tables)
}

fn pack_sfnt_raw(ver: [u8; 4], tables: &SfntTableList) -> Vec<u8> {
    let n = tables.len() as u16;
    let mut out = Vec::new();
    out.extend_from_slice(&ver);
    out.extend_from_slice(&n.to_be_bytes());
    out.extend_from_slice(&[0u8; 6]);
    let dir_end = 12 + tables.len() * 16;
    let mut off = dir_end;
    let mut data = Vec::new();
    for (tag, body) in tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&(off as u32).to_be_bytes());
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        data.extend_from_slice(body);
        let pad = (4 - (body.len() % 4)) % 4;
        data.resize(data.len() + pad, 0);
        off = dir_end + data.len();
    }
    out.extend_from_slice(&data);
    out
}

fn pack_sfnt(ver: [u8; 4], mut tables: SfntTableList) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| *tag);
    pack_sfnt_raw(ver, &tables)
}

fn upsert_table(tables: &mut SfntTableList, tag: [u8; 4], body: Vec<u8>) {
    if let Some((_, existing)) = tables.iter_mut().find(|(t, _)| *t == tag) {
        *existing = body;
    } else {
        tables.push((tag, body));
    }
}

fn push_u24(buf: &mut Vec<u8>, val: u32) {
    assert!(val <= 0xFF_FFFF);
    buf.push(((val >> 16) & 0xFF) as u8);
    buf.push(((val >> 8) & 0xFF) as u8);
    buf.push((val & 0xFF) as u8);
}

fn build_cpal_v0(num_colors: u16) -> Vec<u8> {
    let mut cpal = Vec::new();
    cpal.extend_from_slice(&0u16.to_be_bytes()); // version 0
    cpal.extend_from_slice(&num_colors.to_be_bytes()); // numPaletteEntries
    cpal.extend_from_slice(&1u16.to_be_bytes()); // numPalettes
    cpal.extend_from_slice(&num_colors.to_be_bytes()); // numColorRecords
    cpal.extend_from_slice(&14u32.to_be_bytes()); // colorRecordsArrayOffset
    cpal.extend_from_slice(&0u16.to_be_bytes()); // colorRecordIndices[0]
    for i in 0..num_colors {
        let c = ((i * 53) & 0xFF) as u8;
        cpal.extend_from_slice(&[c, 0x40, 0xA0, 0xFF]);
    }
    cpal
}

fn build_colr_v1_full(
    base_list: &[u8],
    layer_list: Option<&[u8]>,
    clip_list: Option<&[u8]>,
    item_var_store: Option<&[u8]>,
) -> Vec<u8> {
    let mut colr = Vec::new();
    colr.extend_from_slice(&1u16.to_be_bytes()); // version 1
    colr.extend_from_slice(&0u16.to_be_bytes()); // numBaseGlyphRecords (v0)
    colr.extend_from_slice(&0u32.to_be_bytes()); // baseGlyphRecordsOffset
    colr.extend_from_slice(&0u32.to_be_bytes()); // layerRecordsOffset
    colr.extend_from_slice(&0u16.to_be_bytes()); // numLayerRecords
    let base_off = 34u32;
    let mut cursor = base_off + base_list.len() as u32;
    let layer_off = layer_list.map_or(0, |ll| {
        let o = cursor;
        cursor += ll.len() as u32;
        o
    });
    let clip_off = clip_list.map_or(0, |cl| {
        let o = cursor;
        cursor += cl.len() as u32;
        o
    });
    let ivs_off = item_var_store.map_or(0, |ivs| {
        let o = cursor;
        cursor += ivs.len() as u32;
        o
    });
    colr.extend_from_slice(&base_off.to_be_bytes());
    colr.extend_from_slice(&layer_off.to_be_bytes());
    colr.extend_from_slice(&clip_off.to_be_bytes());
    colr.extend_from_slice(&0u32.to_be_bytes()); // varIndexMapOffset
    colr.extend_from_slice(&ivs_off.to_be_bytes()); // itemVariationStoreOffset
    colr.extend_from_slice(base_list);
    if let Some(ll) = layer_list {
        colr.extend_from_slice(ll);
    }
    if let Some(cl) = clip_list {
        colr.extend_from_slice(cl);
    }
    if let Some(ivs) = item_var_store {
        colr.extend_from_slice(ivs);
    }
    colr
}

fn build_colr_v1(base_list: &[u8], layer_list: Option<&[u8]>, clip_list: Option<&[u8]>) -> Vec<u8> {
    build_colr_v1_full(base_list, layer_list, clip_list, None)
}

/// Minimal valid 1-axis `ItemVariationStore` adding +16384 (F2Dot14 +1.0) at axis coord +1.0
/// for delta index 0 (`outer=0, inner=0`).
fn build_single_axis_ivs() -> Vec<u8> {
    let mut ivs = Vec::new();
    // Header (12 bytes): format=1, varRegionListOffset=12, itemVariationDataCount=1, dataOffsets[0]=22
    ivs.extend_from_slice(&1u16.to_be_bytes());
    ivs.extend_from_slice(&12u32.to_be_bytes());
    ivs.extend_from_slice(&1u16.to_be_bytes());
    ivs.extend_from_slice(&22u32.to_be_bytes());
    // VariationRegionList (10 bytes): axisCount=1, regionCount=1, region0=(0.0, 1.0, 1.0)
    ivs.extend_from_slice(&1u16.to_be_bytes());
    ivs.extend_from_slice(&1u16.to_be_bytes());
    ivs.extend_from_slice(&0i16.to_be_bytes());
    ivs.extend_from_slice(&0x4000i16.to_be_bytes());
    ivs.extend_from_slice(&0x4000i16.to_be_bytes());
    // ItemVariationData: itemCount=1, wordDeltaCount=1, regionIndexCount=1, regionIndices=[0], delta=[+0x4000]
    ivs.extend_from_slice(&1u16.to_be_bytes());
    ivs.extend_from_slice(&1u16.to_be_bytes());
    ivs.extend_from_slice(&1u16.to_be_bytes());
    ivs.extend_from_slice(&0u16.to_be_bytes());
    ivs.extend_from_slice(&0x4000i16.to_be_bytes());
    ivs
}

/// Builds a `PaintVarLinearGradient` (format 5) with `extend = Repeat` whose two stops both start
/// at offset `0.0` at default coord `0.0` (so `skrifa` skips painting at default), while stop 1
/// varies to `+1.0` at axis coord `+1.0`.
fn paint_var_linear_gradient_hidden_at_default(stop0_palette: u16, stop1_palette: u16) -> Vec<u8> {
    let mut out = vec![5u8]; // PaintVarLinearGradient
    push_u24(&mut out, 20); // colorLineOffset relative to Paint start
    out.extend_from_slice(&0i16.to_be_bytes()); // x0
    out.extend_from_slice(&0i16.to_be_bytes()); // y0
    out.extend_from_slice(&100i16.to_be_bytes()); // x1
    out.extend_from_slice(&0i16.to_be_bytes()); // y1
    out.extend_from_slice(&0i16.to_be_bytes()); // x2
    out.extend_from_slice(&100i16.to_be_bytes()); // y2
    out.extend_from_slice(&0xFFFF_FFFFu32.to_be_bytes()); // varIndexBase (no coord deltas)
    // VarColorLine (offset 20): extend=1 (Repeat), numStops=2
    out.push(1u8);
    out.extend_from_slice(&2u16.to_be_bytes());
    // Stop 0: offset=0.0, alpha=1.0, no delta
    out.extend_from_slice(&0i16.to_be_bytes());
    out.extend_from_slice(&stop0_palette.to_be_bytes());
    out.extend_from_slice(&0x4000i16.to_be_bytes());
    out.extend_from_slice(&0xFFFF_FFFFu32.to_be_bytes());
    // Stop 1: offset=0.0 at default, +1.0 via varIndexBase=0 at coord +1.0
    out.extend_from_slice(&0i16.to_be_bytes());
    out.extend_from_slice(&stop1_palette.to_be_bytes());
    out.extend_from_slice(&0x4000i16.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out
}

fn paint_glyph_wrapping(gid: u16, child: &[u8]) -> Vec<u8> {
    let mut out = vec![10u8]; // PaintGlyph
    push_u24(&mut out, 6);
    out.extend_from_slice(&gid.to_be_bytes());
    out.extend_from_slice(child);
    out
}

fn paint_linear_gradient(p0: u16, p1: u16) -> Vec<u8> {
    let mut out = vec![4u8]; // PaintLinearGradient
    push_u24(&mut out, 16); // colorLineOffset
    out.extend_from_slice(&0i16.to_be_bytes());
    out.extend_from_slice(&0i16.to_be_bytes());
    out.extend_from_slice(&100i16.to_be_bytes());
    out.extend_from_slice(&0i16.to_be_bytes());
    out.extend_from_slice(&0i16.to_be_bytes());
    out.extend_from_slice(&100i16.to_be_bytes());
    // ColorLine: extend=0 (Pad), numStops=2
    out.push(0u8);
    out.extend_from_slice(&2u16.to_be_bytes());
    out.extend_from_slice(&0i16.to_be_bytes());
    out.extend_from_slice(&p0.to_be_bytes());
    out.extend_from_slice(&0x4000i16.to_be_bytes());
    out.extend_from_slice(&0x4000i16.to_be_bytes());
    out.extend_from_slice(&p1.to_be_bytes());
    out.extend_from_slice(&0x4000i16.to_be_bytes());
    out
}

fn paint_solid(palette_index: u16) -> Vec<u8> {
    let mut out = vec![2u8]; // PaintSolid
    out.extend_from_slice(&palette_index.to_be_bytes());
    out.extend_from_slice(&0x4000i16.to_be_bytes()); // alpha = 1.0
    out
}

fn paint_glyph_solid(gid: u16, palette_index: u16) -> Vec<u8> {
    let mut out = vec![10u8]; // PaintGlyph
    push_u24(&mut out, 6); // paintOffset relative to PaintGlyph start
    out.extend_from_slice(&gid.to_be_bytes());
    out.extend_from_slice(&paint_solid(palette_index));
    out
}

fn build_clip_list(clips: &[(u16, u16, bool)]) -> Vec<u8> {
    let mut out = vec![1u8]; // format 1
    out.extend_from_slice(&(clips.len() as u32).to_be_bytes());
    let box_off = (5 + clips.len() * 7) as u32;
    for &(start, end, valid_box) in clips {
        out.extend_from_slice(&start.to_be_bytes());
        out.extend_from_slice(&end.to_be_bytes());
        push_u24(&mut out, if valid_box { box_off } else { 0 });
    }
    // Shared valid ClipBoxFormat1: [0, 0, 500, 700]
    out.push(1u8);
    out.extend_from_slice(&0i16.to_be_bytes());
    out.extend_from_slice(&0i16.to_be_bytes());
    out.extend_from_slice(&500i16.to_be_bytes());
    out.extend_from_slice(&700i16.to_be_bytes());
    out
}

/// Extends `maxp`, `hmtx`, and `loca` on a TrueType SFNT table list so the font has at least
/// `target_glyphs` valid empty glyphs beyond its original glyph count.
fn extend_sfnt_glyph_count(tables: &mut SfntTableList, target_glyphs: u16) {
    let maxp = &mut tables.iter_mut().find(|(t, _)| t == b"maxp").unwrap().1;
    let old_glyphs = u16::from_be_bytes([maxp[4], maxp[5]]);
    if target_glyphs <= old_glyphs {
        return;
    }
    let added = (target_glyphs - old_glyphs) as usize;
    maxp[4..6].copy_from_slice(&target_glyphs.to_be_bytes());

    let hmtx = &mut tables.iter_mut().find(|(t, _)| t == b"hmtx").unwrap().1;
    hmtx.resize(hmtx.len() + added * 2, 0);

    let head = tables.iter().find(|(t, _)| t == b"head").unwrap().1.clone();
    let is_long = i16::from_be_bytes([head[50], head[51]]) == 1;
    let glyf_len = tables.iter().find(|(t, _)| t == b"glyf").unwrap().1.len() as u32;
    let loca = &mut tables.iter_mut().find(|(t, _)| t == b"loca").unwrap().1;
    if is_long {
        for _ in 0..added {
            loca.extend_from_slice(&glyf_len.to_be_bytes());
        }
    } else {
        let half = (glyf_len / 2) as u16;
        for _ in 0..added {
            loca.extend_from_slice(&half.to_be_bytes());
        }
    }
}

/// Builds a synthetic emoji-scale COLR v1 + CPAL font matching real-world Noto Color Emoji
/// proportions (4,012 base glyphs, >350,000 expanded visits, 6,688-visit heavy glyph) while
/// exercising gradients with stops, `PaintComposite`, `PaintColrGlyph`, and `ClipList`.
fn build_emoji_scale_colr_v1_font(base: &[u8]) -> Vec<u8> {
    let (ver, mut tables) = unpack_sfnt(base);
    let base_glyph_count: u16 = 4_012;
    extend_sfnt_glyph_count(&mut tables, base_glyph_count + 2);

    // LayerList layout:
    //   indices 0..22:   22 sub-groups, each PaintColrLayers(num=152, first=22)
    //   indices 22..174: 152 leaf entries (mix of PaintGlyph->PaintSolid and PaintGlyph->LinearGradient)
    let layer_count = 22usize + 152usize;
    let mut layer_list = Vec::new();
    layer_list.extend_from_slice(&(layer_count as u32).to_be_bytes());
    let subgroup_off = (4 + layer_count * 4) as u32;
    let solid_leaf = paint_glyph_solid(36, 0);
    let grad_leaf = paint_glyph_wrapping(36, &paint_linear_gradient(0, 1));
    let solid_leaf_off = subgroup_off + 6;
    let grad_leaf_off = solid_leaf_off + solid_leaf.len() as u32;
    for _ in 0..22 {
        layer_list.extend_from_slice(&subgroup_off.to_be_bytes());
    }
    for i in 0..152 {
        let off = if i % 8 == 0 {
            grad_leaf_off
        } else {
            solid_leaf_off
        };
        layer_list.extend_from_slice(&off.to_be_bytes());
    }
    // PaintColrLayers(num=152, first=22)
    layer_list.push(1u8);
    layer_list.push(152u8);
    layer_list.extend_from_slice(&22u32.to_be_bytes());
    layer_list.extend_from_slice(&solid_leaf);
    layer_list.extend_from_slice(&grad_leaf);

    let mut base_list = Vec::new();
    base_list.extend_from_slice(&(u32::from(base_glyph_count)).to_be_bytes());
    let std_paint_off = 4 + u32::from(base_glyph_count) * 6;
    let composite_paint_off = std_paint_off + 6;
    let composite_body = {
        let mut c = vec![32u8]; // PaintComposite
        push_u24(&mut c, 8); // source
        c.push(3u8); // SRC_OVER
        push_u24(&mut c, 8 + solid_leaf.len() as u32); // backdrop
        c.extend_from_slice(&solid_leaf);
        c.extend_from_slice(&grad_leaf);
        c
    };
    let colr_glyph_paint_off = composite_paint_off + composite_body.len() as u32;
    let colr_glyph_body = [11u8, 0, 2]; // PaintColrGlyph(gid = 2, pointing to composite glyph)
    let heavy_paint_off = colr_glyph_paint_off + colr_glyph_body.len() as u32;

    for gid in 1..base_glyph_count {
        let off = match gid {
            2 => composite_paint_off,
            3 => colr_glyph_paint_off,
            _ => std_paint_off,
        };
        base_list.extend_from_slice(&gid.to_be_bytes());
        base_list.extend_from_slice(&off.to_be_bytes());
    }
    base_list.extend_from_slice(&base_glyph_count.to_be_bytes());
    base_list.extend_from_slice(&heavy_paint_off.to_be_bytes());

    // Standard root: PaintColrLayers(num=44, first=22)
    base_list.push(1u8);
    base_list.push(44u8);
    base_list.extend_from_slice(&22u32.to_be_bytes());
    // Composite root (gid 2) & ColrGlyph root (gid 3)
    base_list.extend_from_slice(&composite_body);
    base_list.extend_from_slice(&colr_glyph_body);
    // Heavy root (gid 4012): PaintColrLayers(num=22, first=0)
    base_list.push(1u8);
    base_list.push(22u8);
    base_list.extend_from_slice(&0u32.to_be_bytes());

    let clip_list = build_clip_list(&[(1, 3, true), (36, 36, true)]);
    let colr = build_colr_v1(&base_list, Some(&layer_list), Some(&clip_list));
    upsert_table(&mut tables, *b"CPAL", build_cpal_v0(2));
    upsert_table(&mut tables, *b"COLR", colr);
    pack_sfnt(ver, tables)
}

fn build_single_colr_v1_font(
    base: &[u8],
    gid: u16,
    root_paint: &[u8],
    layer_list: Option<&[u8]>,
    clip_list: Option<&[u8]>,
    cpal_colors: u16,
) -> Vec<u8> {
    let (ver, mut tables) = unpack_sfnt(base);
    let mut base_list = Vec::new();
    base_list.extend_from_slice(&1u32.to_be_bytes());
    base_list.extend_from_slice(&gid.to_be_bytes());
    base_list.extend_from_slice(&10u32.to_be_bytes());
    base_list.extend_from_slice(root_paint);
    let colr = build_colr_v1(&base_list, layer_list, clip_list);
    upsert_table(&mut tables, *b"CPAL", build_cpal_v0(cpal_colors));
    upsert_table(&mut tables, *b"COLR", colr);
    pack_sfnt(ver, tables)
}

fn build_composite_dag_colr_v1_font(base: &[u8], depth: usize) -> Vec<u8> {
    let mut paints = Vec::new();
    for _ in 0..depth {
        paints.push(32u8); // PaintComposite
        push_u24(&mut paints, 8); // source -> next node
        paints.push(3u8); // SRC_OVER
        push_u24(&mut paints, 8); // backdrop -> next node
    }
    paints.extend_from_slice(&paint_glyph_solid(36, 0));
    build_single_colr_v1_font(base, 36, &paints, None, None, 2)
}

fn build_nested_glyph_dag_colr_v1_font(base: &[u8], depth: usize) -> Vec<u8> {
    let mut paints = Vec::new();
    for _ in 0..depth {
        paints.push(10u8); // PaintGlyph
        push_u24(&mut paints, 6); // child -> next PaintGlyph
        paints.extend_from_slice(&36u16.to_be_bytes());
    }
    paints.extend_from_slice(&paint_solid(0));
    build_single_colr_v1_font(base, 36, &paints, None, None, 2)
}

fn build_cyclic_layers_colr_v1_font(base: &[u8]) -> Vec<u8> {
    let mut layer_list = Vec::new();
    layer_list.extend_from_slice(&1u32.to_be_bytes());
    layer_list.extend_from_slice(&8u32.to_be_bytes());
    // Layer 0: PaintColrLayers(num=1, first=0) -> direct self-cycle
    layer_list.push(1u8);
    layer_list.push(1u8);
    layer_list.extend_from_slice(&0u32.to_be_bytes());
    let root = [1u8, 1, 0, 0, 0, 0];
    build_single_colr_v1_font(base, 36, &root, Some(&layer_list), None, 2)
}

struct RawFontWorld {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    font: Font,
    main: FileId,
    source: Source,
}

impl RawFontWorld {
    fn new(font: Font, body: &str) -> Self {
        let mut book = FontBook::new();
        let family = font.info().family.clone();
        book.push(font.info().clone());
        let main =
            RootedPath::new(VirtualRoot::Project, VirtualPath::new("/main.typ").unwrap()).intern();
        let markup = format!(
            "#set page(width: 100mm, height: 100mm)\n#set text(font: \"{family}\", fallback: false)\n{body}\n"
        );
        Self {
            library: LazyHash::new(Library::default()),
            book: LazyHash::new(book),
            font,
            main,
            source: Source::new(main, markup),
        }
    }
}

impl World for RawFontWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }
    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }
    fn main(&self) -> FileId {
        self.main
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.main {
            Ok(Bytes::from_string(self.source.text().to_owned()))
        } else {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }
    fn font(&self, index: usize) -> Option<Font> {
        (index == 0).then(|| self.font.clone())
    }
    fn today(&self, _: Option<TypstDuration>) -> Option<Datetime> {
        Datetime::from_ymd(2026, 11, 25)
    }
}

/// Compiles `sample_text` with `font_bytes` and exercises BOTH `typst_svg::svg` and
/// `typst_pdf::pdf`, asserting zero Rust panics (clean `Ok` or clean `Err` only).
fn render_font_svg_and_pdf_without_panic(
    label: &str,
    font_bytes: Vec<u8>,
    sample_text: &str,
    require_ok: bool,
) {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let Some(font) = Font::new(Bytes::new(font_bytes), 0) else {
            assert!(!require_ok, "{label}: Font::new returned None");
            return;
        };
        comemo::evict(0);
        let world = RawFontWorld::new(font, sample_text);
        let doc = match typst::compile::<PagedDocument>(&world).output {
            Ok(d) => d,
            Err(e) => {
                assert!(!require_ok, "{label}: typst::compile failed: {e:?}");
                return;
            }
        };
        for page in doc.pages() {
            let svg = typst_svg::svg(page, &typst_svg::SvgOptions::default());
            assert!(!svg.is_empty(), "{label}: empty SVG output");
        }
        let pdf_res = typst_pdf::pdf(&doc, &PdfOptions::default());
        if require_ok {
            let pdf = pdf_res.unwrap_or_else(|e| panic!("{label}: typst_pdf failed: {e:?}"));
            assert!(pdf.starts_with(b"%PDF-"), "{label}: invalid PDF header");
        }
        comemo::evict(0);
    }));
    assert!(
        outcome.is_ok(),
        "{label}: font render/export panicked inside Typst, SVG, or PDF export"
    );
}

fn mutate_sfnt_for_seed(base: &[u8], rng: &mut SeededRng) -> Vec<u8> {
    let (ver, mut tables) = unpack_sfnt(base);
    match rng.range(10) {
        0 => {
            // Duplicate SFNT table tag injection
            if let Some(first) = tables.first().cloned() {
                tables.push(first);
            }
            pack_sfnt_raw(ver, &tables)
        }
        1 => {
            // Corrupt table directory offset or length out of bounds
            let mut raw = pack_sfnt(ver, tables);
            let idx = rng.range(4).min(2);
            let rec_off = 12 + idx * 16 + if rng.bool_pct(50) { 8 } else { 12 };
            if rec_off + 4 <= raw.len() {
                raw[rec_off..rec_off + 4].copy_from_slice(&0x7FFF_FFFFu32.to_be_bytes());
            }
            raw
        }
        2 => {
            // head mutations: zero unitsPerEm, bad indexToLocFormat, or wide bbox
            if let Some((_, head)) = tables.iter_mut().find(|(t, _)| t == b"head") {
                match rng.range(3) {
                    0 => head[18..20].copy_from_slice(&0u16.to_be_bytes()),
                    1 => head[50..52].copy_from_slice(&2i16.to_be_bytes()),
                    _ => {
                        head[36..38].copy_from_slice(&(-24_000i16).to_be_bytes());
                        head[40..42].copy_from_slice(&24_000i16.to_be_bytes());
                    }
                }
            }
            pack_sfnt(ver, tables)
        }
        3 => {
            // maxp / hhea / hmtx boundary mutations
            match rng.range(3) {
                0 => {
                    if let Some((_, maxp)) = tables.iter_mut().find(|(t, _)| t == b"maxp") {
                        maxp[4..6].copy_from_slice(&0u16.to_be_bytes());
                    }
                }
                1 => {
                    if let Some((_, hhea)) = tables.iter_mut().find(|(t, _)| t == b"hhea") {
                        hhea[34..36].copy_from_slice(&0xFFFFu16.to_be_bytes());
                    }
                }
                _ => {
                    if let Some((_, hmtx)) = tables.iter_mut().find(|(t, _)| t == b"hmtx") {
                        let cut = hmtx.len() / 2;
                        hmtx.truncate(cut);
                    }
                }
            }
            pack_sfnt(ver, tables)
        }
        4 => {
            // loca monotonicity / upper-bound / truncation mutation
            if let Some((_, loca)) = tables.iter_mut().find(|(t, _)| t == b"loca") {
                match rng.range(3) {
                    0 if loca.len() >= 16 => {
                        loca[8..12].copy_from_slice(&100u32.to_be_bytes());
                        loca[12..16].copy_from_slice(&50u32.to_be_bytes());
                    }
                    1 if loca.len() >= 8 => {
                        loca[4..8].copy_from_slice(&0x7FFF_FFFFu32.to_be_bytes());
                    }
                    _ => loca.truncate(loca.len() / 2),
                }
            }
            pack_sfnt(ver, tables)
        }
        5 => {
            // cmap format-12 range bomb or truncated cmap
            let mut cmap = Vec::new();
            cmap.extend_from_slice(&0u16.to_be_bytes()); // version
            cmap.extend_from_slice(&1u16.to_be_bytes()); // numTables
            cmap.extend_from_slice(&3u16.to_be_bytes()); // Windows
            cmap.extend_from_slice(&10u16.to_be_bytes()); // UCS-4
            cmap.extend_from_slice(&12u32.to_be_bytes()); // offset
            cmap.extend_from_slice(&12u16.to_be_bytes()); // format 12
            cmap.extend_from_slice(&0u16.to_be_bytes());
            cmap.extend_from_slice(&28u32.to_be_bytes()); // length
            cmap.extend_from_slice(&0u32.to_be_bytes()); // language
            cmap.extend_from_slice(&1u32.to_be_bytes()); // numGroups
            let (start, end) = if rng.bool_pct(50) {
                (0u32, 0xFFFF_FFFFu32)
            } else {
                (0x100u32, 0x20u32)
            };
            cmap.extend_from_slice(&start.to_be_bytes());
            cmap.extend_from_slice(&end.to_be_bytes());
            cmap.extend_from_slice(&1u32.to_be_bytes());
            upsert_table(&mut tables, *b"cmap", cmap);
            pack_sfnt(ver, tables)
        }
        6 => {
            // post v2.0 truncation
            if let Some((_, post)) = tables.iter_mut().find(|(t, _)| t == b"post")
                && post.len() > 36
            {
                post[0..4].copy_from_slice(&0x0002_0000u32.to_be_bytes());
                post.truncate(36);
            }
            pack_sfnt(ver, tables)
        }
        7 => {
            // COLR v1 + CPAL with random byte bitflips inside COLR or CPAL
            let mut colr_font = build_single_colr_v1_font(
                base,
                36,
                &paint_glyph_solid(36, 0),
                None,
                Some(&build_clip_list(&[(36, 36, true)])),
                2,
            );
            let (cver, mut ctables) = unpack_sfnt(&colr_font);
            let target = if rng.bool_pct(70) { *b"COLR" } else { *b"CPAL" };
            if let Some((_, body)) = ctables.iter_mut().find(|(t, _)| *t == target)
                && !body.is_empty()
            {
                let flips = 1 + rng.range(3);
                for _ in 0..flips {
                    let pos = rng.range(body.len());
                    body[pos] ^= 1u8 << rng.range(8);
                }
            }
            colr_font = pack_sfnt(cver, ctables);
            colr_font
        }
        8 => {
            // Drop a random non-essential or essential table
            if !tables.is_empty() {
                let idx = rng.range(tables.len());
                tables.remove(idx);
            }
            pack_sfnt(ver, tables)
        }
        _ => {
            // Random truncation of the full container
            let mut raw = pack_sfnt(ver, tables);
            let cut = 12 + rng.range(raw.len().saturating_sub(12).max(1));
            raw.truncate(cut);
            raw
        }
    }
}

#[test]
fn colr_v1_admits_emoji_scale_font_within_latency_budget() {
    let base = common::load_test_font_bytes().expect("bundled Liberation Serif");
    let emoji_font = build_emoji_scale_colr_v1_font(&base);

    let t0 = Instant::now();
    let rec = admit_font_bytes(&emoji_font).expect("emoji-scale COLR v1 font must be admitted");
    let elapsed = t0.elapsed();

    assert_eq!(rec.face_count, 1);
    assert_eq!(rec.color_format, FontColorFormat::ColrV1);
    eprintln!(
        "[font_safety] emoji-scale COLR v1 (4,012 glyphs incl. gradients/composite/ColrGlyph/ClipList): {:.2} ms",
        elapsed.as_secs_f64() * 1000.0
    );

    #[cfg(not(debug_assertions))]
    assert!(
        elapsed < Duration::from_millis(500),
        "release COLR v1 admission of emoji-scale font took {:.2} ms (ceiling 500 ms)",
        elapsed.as_secs_f64() * 1000.0
    );

    render_font_svg_and_pdf_without_panic("emoji-scale-colr-v1", emoji_font, "A", true);
}

#[test]
fn variable_colr_v1_admission_holds_at_all_variation_coordinates() {
    let base = common::load_test_font_bytes().expect("bundled Liberation Serif");
    let ivs = build_single_axis_ivs();
    let build_var_font = |root_paint: &[u8]| -> Vec<u8> {
        let (ver, mut tables) = unpack_sfnt(&base);
        let mut base_list = Vec::new();
        base_list.extend_from_slice(&1u32.to_be_bytes());
        base_list.extend_from_slice(&36u16.to_be_bytes());
        base_list.extend_from_slice(&10u32.to_be_bytes());
        base_list.extend_from_slice(root_paint);
        let colr = build_colr_v1_full(&base_list, None, None, Some(&ivs));
        upsert_table(&mut tables, *b"CPAL", build_cpal_v0(2));
        upsert_table(&mut tables, *b"COLR", colr);
        pack_sfnt(ver, tables)
    };

    // 1. Unclipped VarLinearGradient hidden at default coord 0.0 (zero stop range, extend=Repeat)
    //    that activates at coord +1.0 -> MUST be rejected with UnclippedColrFill.
    let unclipped_var = build_var_font(&paint_var_linear_gradient_hidden_at_default(0, 1));
    assert_eq!(
        admit_font_bytes(&unclipped_var).unwrap_err().code(),
        FontAdmissionErrorCode::UnclippedColrFill
    );

    // 2. Clipped VarLinearGradient hidden at default coord 0.0 carrying an OOB palette_index=999
    //    that activates at coord +1.0 -> MUST be rejected with InvalidPaletteIndex.
    let oob_palette_var = build_var_font(&paint_glyph_wrapping(
        36,
        &paint_var_linear_gradient_hidden_at_default(0, 999),
    ));
    assert_eq!(
        admit_font_bytes(&oob_palette_var).unwrap_err().code(),
        FontAdmissionErrorCode::InvalidPaletteIndex
    );

    // 3. Valid clipped VarLinearGradient IS admitted and renders cleanly through Typst/PDF.
    let valid_var = build_var_font(&paint_glyph_wrapping(
        36,
        &paint_var_linear_gradient_hidden_at_default(0, 1),
    ));
    let rec = admit_font_bytes(&valid_var).expect("valid variable COLR v1 must be admitted");
    assert_eq!(rec.color_format, FontColorFormat::ColrV1);
    render_font_svg_and_pdf_without_panic("valid-var-colr-v1", valid_var, "A", true);
}

#[test]
fn font_admission_rejects_malformed_colr_cliplist_cmap_and_sfnt_with_typed_codes() {
    let base = common::load_test_font_bytes().expect("bundled Liberation Serif");

    // 1. Unsorted ClipList with unclipped PaintSolid:
    //    (a) 3-entry descending ClipList causes binary search to miss gid 36 -> UnclippedColrFill.
    //    (b) 2-entry descending ClipList where midpoint hits gid 36 still rejected -> InvalidColr.
    let unsorted_clip_miss = build_single_colr_v1_font(
        &base,
        36,
        &paint_solid(0),
        None,
        Some(&build_clip_list(&[
            (50, 50, true),
            (40, 40, true),
            (36, 36, true),
        ])),
        2,
    );
    assert_eq!(
        admit_font_bytes(&unsorted_clip_miss).unwrap_err().code(),
        FontAdmissionErrorCode::UnclippedColrFill
    );
    let unsorted_clip_hit = build_single_colr_v1_font(
        &base,
        36,
        &paint_solid(0),
        None,
        Some(&build_clip_list(&[(40, 40, true), (36, 36, true)])),
        2,
    );
    assert_eq!(
        admit_font_bytes(&unsorted_clip_hit).unwrap_err().code(),
        FontAdmissionErrorCode::InvalidColr
    );

    // 2. Null ClipBox offset with PaintSolid -> read-fonts returns None -> UnclippedColrFill
    let null_clip = build_single_colr_v1_font(
        &base,
        36,
        &paint_solid(0),
        None,
        Some(&build_clip_list(&[(36, 36, false)])),
        2,
    );
    assert_eq!(
        admit_font_bytes(&null_clip).unwrap_err().code(),
        FontAdmissionErrorCode::UnclippedColrFill
    );

    // 3. Unclipped PaintSolid with no ClipList -> UnclippedColrFill
    let unclipped_solid = build_single_colr_v1_font(&base, 36, &paint_solid(0), None, None, 2);
    assert_eq!(
        admit_font_bytes(&unclipped_solid).unwrap_err().code(),
        FontAdmissionErrorCode::UnclippedColrFill
    );

    // 4. Cyclic PaintColrLayers -> ColrCycleOrDepth
    let cyclic = build_cyclic_layers_colr_v1_font(&base);
    assert_eq!(
        admit_font_bytes(&cyclic).unwrap_err().code(),
        FontAdmissionErrorCode::ColrCycleOrDepth
    );

    // 5. Exponential PaintComposite DAG (2^20) -> ColrBudgetExceeded in linear time
    let comp_dag = build_composite_dag_colr_v1_font(&base, 20);
    #[cfg(not(debug_assertions))]
    let t_dag = Instant::now();
    assert_eq!(
        admit_font_bytes(&comp_dag).unwrap_err().code(),
        FontAdmissionErrorCode::ColrBudgetExceeded
    );
    #[cfg(not(debug_assertions))]
    assert!(t_dag.elapsed() < Duration::from_secs(1));

    // 6. Exponential nested PaintGlyph DAG (2^20 fallback expansion) -> ColrBudgetExceeded
    let glyph_dag = build_nested_glyph_dag_colr_v1_font(&base, 20);
    assert_eq!(
        admit_font_bytes(&glyph_dag).unwrap_err().code(),
        FontAdmissionErrorCode::ColrBudgetExceeded
    );

    // 7. Out-of-bounds CPAL paletteIndex -> InvalidPaletteIndex
    let bad_palette =
        build_single_colr_v1_font(&base, 36, &paint_glyph_solid(36, 99), None, None, 2);
    assert_eq!(
        admit_font_bytes(&bad_palette).unwrap_err().code(),
        FontAdmissionErrorCode::InvalidPaletteIndex
    );

    // 8. Duplicate 4-byte SFNT table tags -> DuplicateTableTag
    let (ver, mut dup_tables) = unpack_sfnt(&base);
    let head_dup = dup_tables
        .iter()
        .find(|(t, _)| t == b"head")
        .unwrap()
        .clone();
    dup_tables.push(head_dup);
    let dup_sfnt = pack_sfnt_raw(ver, &dup_tables);
    assert_eq!(
        admit_font_bytes(&dup_sfnt).unwrap_err().code(),
        FontAdmissionErrorCode::DuplicateTableTag
    );

    // 9. cmap format-12 0xFFFFFFFF range bomb -> InvalidCmap
    let (ver, mut cmap_tables) = unpack_sfnt(&base);
    let mut bomb_cmap = Vec::new();
    bomb_cmap.extend_from_slice(&0u16.to_be_bytes());
    bomb_cmap.extend_from_slice(&1u16.to_be_bytes());
    bomb_cmap.extend_from_slice(&3u16.to_be_bytes());
    bomb_cmap.extend_from_slice(&10u16.to_be_bytes());
    bomb_cmap.extend_from_slice(&12u32.to_be_bytes());
    bomb_cmap.extend_from_slice(&12u16.to_be_bytes());
    bomb_cmap.extend_from_slice(&0u16.to_be_bytes());
    bomb_cmap.extend_from_slice(&28u32.to_be_bytes());
    bomb_cmap.extend_from_slice(&0u32.to_be_bytes());
    bomb_cmap.extend_from_slice(&1u32.to_be_bytes());
    bomb_cmap.extend_from_slice(&0u32.to_be_bytes());
    bomb_cmap.extend_from_slice(&0xFFFF_FFFFu32.to_be_bytes());
    bomb_cmap.extend_from_slice(&1u32.to_be_bytes());
    upsert_table(&mut cmap_tables, *b"cmap", bomb_cmap);
    let bomb_font = pack_sfnt(ver, cmap_tables);
    assert_eq!(
        admit_font_bytes(&bomb_font).unwrap_err().code(),
        FontAdmissionErrorCode::InvalidCmap
    );

    // 10. Malformed .ttc numFonts headers (0xFFFFFFFF and MAX_TTC_FACES + 1)
    for bad_count in [0xFFFF_FFFFu32, (MAX_TTC_FACES as u32) + 1] {
        let mut ttc = Vec::new();
        ttc.extend_from_slice(b"ttcf");
        ttc.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        ttc.extend_from_slice(&bad_count.to_be_bytes());
        assert_eq!(
            admit_font_bytes(&ttc).unwrap_err().code(),
            FontAdmissionErrorCode::TooManyCollectionFaces
        );
    }

    // 11. Valid PaintGlyph-clipped AND valid sorted ClipBox-clipped COLR v1 fonts are admitted
    //     and compile + export cleanly through both typst_svg and typst_pdf.
    let valid_paint_glyph =
        build_single_colr_v1_font(&base, 36, &paint_glyph_solid(36, 0), None, None, 2);
    let rec1 = admit_font_bytes(&valid_paint_glyph).expect("PaintGlyph COLR v1 must be admitted");
    assert_eq!(rec1.color_format, FontColorFormat::ColrV1);
    render_font_svg_and_pdf_without_panic(
        "valid-paint-glyph-colr-v1",
        valid_paint_glyph,
        "A",
        true,
    );

    let valid_clip_box = build_single_colr_v1_font(
        &base,
        36,
        &paint_solid(0),
        None,
        Some(&build_clip_list(&[(36, 36, true)])),
        2,
    );
    let rec2 = admit_font_bytes(&valid_clip_box).expect("ClipBox COLR v1 must be admitted");
    assert_eq!(rec2.color_format, FontColorFormat::ColrV1);
    render_font_svg_and_pdf_without_panic("valid-clip-box-colr-v1", valid_clip_box, "A", true);
}

#[test]
fn seeded_sfnt_table_mutations_never_panic_and_admitted_fonts_render_cleanly() {
    let base = common::load_test_font_bytes().expect("bundled Liberation Serif");
    let mut admitted_count = 0usize;
    let mut rejected_count = 0usize;

    run_seeded("font_sfnt_mutations", 48, |seed, rng| {
        let mutated = mutate_sfnt_for_seed(&base, rng);
        let check = catch_unwind(AssertUnwindSafe(|| admit_font_bytes(&mutated)));
        let res =
            check.unwrap_or_else(|_| panic!("admit_font_bytes panicked on seed 0x{seed:016x}"));
        match res {
            Ok(_) => {
                admitted_count += 1;
                render_font_svg_and_pdf_without_panic(
                    &format!("seeded-mutation-0x{seed:016x}"),
                    mutated,
                    "A",
                    false,
                );
            }
            Err(_) => {
                rejected_count += 1;
            }
        }
    });

    assert!(
        rejected_count > 0,
        "mutation generator must produce rejected cases (admitted={admitted_count}, rejected={rejected_count})"
    );
}

/// Builds a font with an out-of-range composite glyph component (`gid = 65000`) and wide-extent
/// glyph outline coordinates to exercise downstream `ttf-parser` / `subsetter` safety directly in
/// release subprocess verification.
#[cfg(not(debug_assertions))]
fn build_extreme_glyf_variants(base: &[u8]) -> Vec<(&'static str, Vec<u8>, String)> {
    let (ver, base_tables) = unpack_sfnt(base);
    let face = ttf_parser::Face::parse(base, 0).expect("parse base font");
    let num_glyphs = face.number_of_glyphs() as usize;
    let mut gid_to_char: HashMap<usize, char> = HashMap::new();
    for cp in 0x0021u32..=0x024Fu32 {
        if let Some(ch) = char::from_u32(cp)
            && let Some(gid) = face.glyph_index(ch)
        {
            gid_to_char.entry(gid.0 as usize).or_insert(ch);
        }
    }
    let loca_table = &base_tables.iter().find(|(t, _)| t == b"loca").unwrap().1;
    let glyf_table = &base_tables.iter().find(|(t, _)| t == b"glyf").unwrap().1;
    let head_table = &base_tables.iter().find(|(t, _)| t == b"head").unwrap().1;
    let is_long = i16::from_be_bytes([head_table[50], head_table[51]]) == 1;
    let loca_off = |i: usize| -> usize {
        if is_long {
            u32::from_be_bytes([
                loca_table[i * 4],
                loca_table[i * 4 + 1],
                loca_table[i * 4 + 2],
                loca_table[i * 4 + 3],
            ]) as usize
        } else {
            (u16::from_be_bytes([loca_table[i * 2], loca_table[i * 2 + 1]]) as usize) * 2
        }
    };

    let mut out = Vec::new();
    // 1. Out-of-range composite glyph component ID.
    if let Some((comp_gid, comp_ch)) = (1..num_glyphs).find_map(|gid| {
        let ch = *gid_to_char.get(&gid)?;
        let (s, e) = (loca_off(gid), loca_off(gid + 1));
        (e >= s + 14 && i16::from_be_bytes([glyf_table[s], glyf_table[s + 1]]) < 0)
            .then_some((gid, ch))
    }) {
        let mut tables = base_tables.clone();
        let g = &mut tables.iter_mut().find(|(t, _)| t == b"glyf").unwrap().1;
        let off = loca_off(comp_gid);
        g[off + 12..off + 14].copy_from_slice(&65_000u16.to_be_bytes());
        out.push((
            "composite-oob-component",
            pack_sfnt(ver, tables),
            comp_ch.to_string(),
        ));
    }

    // 2. Wide-extent outline coordinates (`xMin = -20000`, `xMax = +20000`, width > i16::MAX).
    let a_gid = face.glyph_index('A').unwrap().0 as usize;
    let off = loca_off(a_gid);
    let mut tables = base_tables;
    let g = &mut tables.iter_mut().find(|(t, _)| t == b"glyf").unwrap().1;
    g[off + 2..off + 4].copy_from_slice(&(-20_000i16).to_be_bytes());
    g[off + 6..off + 8].copy_from_slice(&20_000i16.to_be_bytes());
    out.push(("wide-outline-bbox", pack_sfnt(ver, tables), "A".into()));
    out
}

const PROBE_COMPLETE: &str = "font render probe completed";

#[test]
#[ignore]
fn subprocess_render_probe() {
    if std::env::var("QUIRE_FONT_SUBPROCESS_PROBE").as_deref() != Ok("1") {
        return;
    }
    let base = common::load_test_font_bytes().expect("bundled Liberation Serif");

    // Valid COLR v1 variants and emoji-scale font must compile and export without aborting.
    let valid_pg = build_single_colr_v1_font(&base, 36, &paint_glyph_solid(36, 0), None, None, 2);
    assert!(validate_font_for_typst(&valid_pg).is_ok());
    render_font_svg_and_pdf_without_panic("subprocess-paint-glyph", valid_pg, "A", true);

    let valid_cb = build_single_colr_v1_font(
        &base,
        36,
        &paint_solid(0),
        None,
        Some(&build_clip_list(&[(36, 36, true)])),
        2,
    );
    assert!(validate_font_for_typst(&valid_cb).is_ok());
    render_font_svg_and_pdf_without_panic("subprocess-clip-box", valid_cb, "A", true);

    // Nested PaintColrGlyph whose target glyph carries its own ClipBox (root has no ClipBox)
    // must be admitted and render cleanly.
    let nested_clipped = build_nested_clipped_colr_glyph_font(&base);
    assert!(admit_font_bytes(&nested_clipped).is_ok());
    render_font_svg_and_pdf_without_panic("subprocess-nested-colr-clip", nested_clipped, "A", true);

    // PaintGlyph whose clip glyph has an empty outline (space glyph gid 3) must never panic
    // in Typst/krilla rendering.
    let empty_clip_pg =
        build_single_colr_v1_font(&base, 36, &paint_glyph_solid(3, 0), None, None, 2);
    assert!(admit_font_bytes(&empty_clip_pg).is_ok());
    render_font_svg_and_pdf_without_panic(
        "subprocess-empty-outline-paint-glyph",
        empty_clip_pg,
        "A",
        false,
    );

    let emoji = build_emoji_scale_colr_v1_font(&base);
    assert!(admit_font_bytes(&emoji).is_ok());
    render_font_svg_and_pdf_without_panic("subprocess-emoji-scale", emoji, "A", true);

    // Seeded mutations admitted by `admit_font_bytes` must never SIGABRT in Typst/SVG/PDF.
    run_seeded("font_subprocess_mutations", 16, |seed, rng| {
        let mutated = mutate_sfnt_for_seed(&base, rng);
        if admit_font_bytes(&mutated).is_ok() {
            render_font_svg_and_pdf_without_panic(
                &format!("subprocess-seed-0x{seed:016x}"),
                mutated,
                "A",
                false,
            );
        }
    });

    // In release builds, verify extreme glyf/bbox inputs return clean errors or render without aborting.
    #[cfg(not(debug_assertions))]
    for (label, bytes, text) in build_extreme_glyf_variants(&base) {
        render_font_svg_and_pdf_without_panic(label, bytes, &text, false);
    }
    println!("{PROBE_COMPLETE}");
}

#[test]
fn subprocess_verifies_admitted_and_extreme_fonts_never_abort() {
    let exe = std::env::current_exe().expect("locate current test executable");
    let output = Command::new(exe)
        .env("QUIRE_FONT_SUBPROCESS_PROBE", "1")
        .args([
            "--exact",
            "typography_and_layout::font_safety::subprocess_render_probe",
            "--ignored",
            "--nocapture",
        ])
        .output()
        .expect("spawn font safety subprocess probe");
    // The test runner also exits successfully when a stale filter matches zero tests.
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains(PROBE_COMPLETE),
        "font safety subprocess did not finish the render probe (status={:?}):\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

fn upsert_sfnt_table(tables: &mut SfntTableList, tag: [u8; 4], data: Vec<u8>) {
    if let Some((_, existing)) = tables.iter_mut().find(|(t, _)| *t == tag) {
        *existing = data;
    } else {
        tables.push((tag, data));
    }
}

/// Builds a COLR v1 font where base glyph 36 (`'A'`, with NO ClipBox) references base glyph 37
/// via `PaintColrGlyph(37)`, and glyph 37 paints an unclipped `PaintSolid(0)` guarded by glyph
/// 37's own `ClipBox` in `ClipList`.
fn build_nested_clipped_colr_glyph_font(base: &[u8]) -> Vec<u8> {
    let (ver, mut tables) = unpack_sfnt(base);
    let paint_colr_glyph = vec![11u8, 0u8, 37u8]; // PaintColrGlyph(gid = 37)
    let paint_child_solid = paint_solid(0);
    // BaseGlyphList: 2 sorted records (gid 36 -> PaintColrGlyph(37), gid 37 -> PaintSolid(0))
    let mut bgl = Vec::new();
    bgl.extend_from_slice(&2u32.to_be_bytes());
    let off0 = (4 + 2 * 6) as u32;
    let off1 = off0 + paint_colr_glyph.len() as u32;
    bgl.extend_from_slice(&36u16.to_be_bytes());
    bgl.extend_from_slice(&off0.to_be_bytes());
    bgl.extend_from_slice(&37u16.to_be_bytes());
    bgl.extend_from_slice(&off1.to_be_bytes());
    bgl.extend_from_slice(&paint_colr_glyph);
    bgl.extend_from_slice(&paint_child_solid);

    let clip_list = build_clip_list(&[(37, 37, true)]);
    let colr = build_colr_v1_full(&bgl, None, Some(&clip_list), None);
    let cpal = build_cpal_v0(2);
    upsert_sfnt_table(&mut tables, *b"COLR", colr);
    upsert_sfnt_table(&mut tables, *b"CPAL", cpal);
    pack_sfnt_raw(ver, &tables)
}

#[test]
fn colr_v1_nested_colr_glyph_clipbox_and_empty_outline_paint_glyph_are_safe() {
    let base = common::load_test_font_bytes().expect("bundled Liberation Serif");

    // Root without ClipBox referencing a clipped nested ColrGlyph must be admitted and render.
    let nested_clipped = build_nested_clipped_colr_glyph_font(&base);
    assert!(
        admit_font_bytes(&nested_clipped).is_ok(),
        "nested ColrGlyph with its own ClipBox must be admitted"
    );
    render_font_svg_and_pdf_without_panic("nested-colr-clip", nested_clipped, "A", true);

    // PaintGlyph whose clip glyph has an empty outline (space glyph gid 3) must never panic.
    let empty_clip_pg =
        build_single_colr_v1_font(&base, 36, &paint_glyph_solid(3, 0), None, None, 2);
    assert!(admit_font_bytes(&empty_clip_pg).is_ok());
    render_font_svg_and_pdf_without_panic("empty-outline-paint-glyph", empty_clip_pg, "A", false);
}

fn rename_liberation_family_16(base: &[u8], new_family_16: &str) -> Vec<u8> {
    assert_eq!(new_family_16.len(), "Liberation Serif".len());
    let mut out = base.to_vec();
    let replace_bytes = |buf: &mut [u8], old: &[u8], new: &[u8]| {
        assert_eq!(old.len(), new.len());
        for i in 0..=buf.len().saturating_sub(old.len()) {
            if &buf[i..i + old.len()] == old {
                buf[i..i + new.len()].copy_from_slice(new);
            }
        }
    };
    let to_utf16_be =
        |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(|u| u.to_be_bytes()).collect() };
    replace_bytes(&mut out, b"Liberation Serif", new_family_16.as_bytes());
    replace_bytes(
        &mut out,
        &to_utf16_be("Liberation Serif"),
        &to_utf16_be(new_family_16),
    );
    // Also rewrite the 15-byte PostScript stem (`LiberationSerif`) in `name` ID 6 so PDF
    // `/BaseFont` subsets identify the synthetic family rather than colliding with bundled
    // `LiberationSerif`.
    let mut ps_15: String = new_family_16
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    while ps_15.len() < "LiberationSerif".len() {
        ps_15.push('0');
    }
    ps_15.truncate("LiberationSerif".len());
    replace_bytes(&mut out, b"LiberationSerif", ps_15.as_bytes());
    replace_bytes(
        &mut out,
        &to_utf16_be("LiberationSerif"),
        &to_utf16_be(&ps_15),
    );
    out
}

/// Replaces `cmap` with a valid Format 4 subtable mapping ASCII `'A'` (U+0041) and Thai `'ก'`
/// (U+0E01) to glyph 36 so the synthetic font reports Thai script coverage.
fn with_thai_sample_cmap(base: &[u8]) -> Vec<u8> {
    let (ver, mut tables) = unpack_sfnt(base);
    // Format 4 subtable with 3 segments: [0x0041..=0x0041 -> gid 36], [0x0E01..=0x0E01 -> gid 36], [0xFFFF..=0xFFFF -> 0]
    let seg_count: u16 = 3;
    let mut sub = Vec::new();
    sub.extend_from_slice(&4u16.to_be_bytes()); // format
    sub.extend_from_slice(&0u16.to_be_bytes()); // length placeholder
    sub.extend_from_slice(&0u16.to_be_bytes()); // language
    sub.extend_from_slice(&(seg_count * 2).to_be_bytes()); // segCountX2
    sub.extend_from_slice(&4u16.to_be_bytes()); // searchRange
    sub.extend_from_slice(&1u16.to_be_bytes()); // entrySelector
    sub.extend_from_slice(&2u16.to_be_bytes()); // rangeShift
    for end in [0x0041u16, 0x0E01u16, 0xFFFFu16] {
        sub.extend_from_slice(&end.to_be_bytes());
    }
    sub.extend_from_slice(&0u16.to_be_bytes()); // reservedPad
    for start in [0x0041u16, 0x0E01u16, 0xFFFFu16] {
        sub.extend_from_slice(&start.to_be_bytes());
    }
    for delta in [36i16.wrapping_sub(0x0041), 36i16.wrapping_sub(0x0E01), 1i16] {
        sub.extend_from_slice(&delta.to_be_bytes());
    }
    for _ in 0..3 {
        sub.extend_from_slice(&0u16.to_be_bytes()); // idRangeOffset
    }
    let sub_len = sub.len() as u16;
    sub[2..4].copy_from_slice(&sub_len.to_be_bytes());

    let mut cmap = Vec::new();
    cmap.extend_from_slice(&0u16.to_be_bytes()); // version
    cmap.extend_from_slice(&1u16.to_be_bytes()); // numTables
    cmap.extend_from_slice(&3u16.to_be_bytes()); // platformID = Windows
    cmap.extend_from_slice(&1u16.to_be_bytes()); // encodingID = Unicode BMP
    cmap.extend_from_slice(&12u32.to_be_bytes()); // subtable offset
    cmap.extend_from_slice(&sub);

    upsert_sfnt_table(&mut tables, *b"cmap", cmap);
    pack_sfnt_raw(ver, &tables)
}

#[test]
fn font_attribution_covers_body_script_fallback_even_when_heading_font_covers_same_script() {
    use quire_core::archive::export_project_archive;
    use quire_core::export::ExportManuscriptArgs;
    use quire_core::model::{
        AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
    };
    use quire_core::session::{QuireSession, TypographyPatch};
    use quire_core::typeset::font_bytes_digest;

    let base = common::load_test_font_bytes().expect("bundled Liberation Serif");
    let thai_base = with_thai_sample_cmap(&base);
    let thai_heading = rename_liberation_family_16(&thai_base, "ThaiHeadingFonts");
    let thai_fallback = rename_liberation_family_16(&thai_base, "Noto Looped Thai");
    let heading_digest = font_bytes_digest(&thai_heading);
    let fallback_digest = font_bytes_digest(&thai_fallback);

    let work = Work {
        metadata: WorkMetadata {
            title: "ก".into(),
            language: Some("th".into()),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "ก".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("ก".into())])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let mut project = Project::from_work(work);
    project.volumes[0].layout.font_family = "Liberation Serif".into();
    project.volumes[0].layout.chapter_heading_font = Some("ThaiHeadingFonts".into());

    let mut session = QuireSession::new();
    session.add_font_bytes(base);
    assert!(session.add_user_font_bytes("ThaiHeading.ttf", thai_heading) > 0);
    assert!(session.add_user_font_bytes("NotoLoopedThai.ttf", thai_fallback) > 0);
    let archive = export_project_archive(&project).unwrap();
    session.load_project_archive(&archive).unwrap();

    // Verify Typst markup exported for the volume actually emits "Noto Looped Thai" in the body
    // font list even though ThaiHeadingFonts covers Thai for chapter headings.
    let export_args: ExportManuscriptArgs =
        serde_json::from_str(r#"{"format":"typst_bundle","volume_id":1}"#).unwrap();
    let bundle = session.export_manuscript(&export_args).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bundle.bytes)).unwrap();
    let mut main_typ = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("main.typ").unwrap(), &mut main_typ).unwrap();
    assert!(
        main_typ.contains("\"Noto Looped Thai\""),
        "body Typst font stack must emit Noto Looped Thai fallback"
    );

    let refs = session.referenced_active_font_refs(Some(1), &[]);
    let digests: Vec<&str> = refs.iter().map(|r| r.digest.as_str()).collect();
    assert!(
        digests.contains(&heading_digest.as_str()),
        "heading font must be attributed: {refs:?}"
    );
    assert!(
        digests.contains(&fallback_digest.as_str()),
        "body Thai fallback font must be attributed even when heading font covers Thai: {refs:?}"
    );

    // Repeated call hits cache identically; changing typography invalidates cache cleanly.
    assert_eq!(session.referenced_active_font_refs(Some(1), &[]), refs);
    session
        .set_typography(
            1,
            TypographyPatch {
                chapter_heading_font: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
    let after_unset = session.referenced_active_font_refs(Some(1), &[]);
    let after_digests: Vec<&str> = after_unset.iter().map(|r| r.digest.as_str()).collect();
    assert!(
        !after_digests.contains(&heading_digest.as_str()),
        "clearing chapter_heading_font must invalidate cached font attribution"
    );
    assert!(after_digests.contains(&fallback_digest.as_str()));
}

/// Opens `tree` as an English book in the bundled font, beside a user font that only Thai text
/// needs. Returns the session and that font's digest.
fn session_with_thai_fallback(
    tree: Vec<quire_core::model::LiteraryNode>,
    set_layout: impl FnOnce(&mut quire_core::model::LayoutSpec),
) -> (quire_core::session::QuireSession, String) {
    use quire_core::model::{Project, Work, WorkMetadata};

    let base = common::load_test_font_bytes().expect("bundled Liberation Serif");
    let thai = rename_liberation_family_16(&with_thai_sample_cmap(&base), "Noto Looped Thai");
    let thai_digest = quire_core::typeset::font_bytes_digest(&thai);
    let mut project = Project::from_work(Work {
        metadata: WorkMetadata {
            title: "Two scripts".into(),
            language: Some("en".into()),
            ..Default::default()
        },
        tree,
        ..Default::default()
    });
    let layout = &mut project.volumes[0].layout;
    layout.font_family = "Liberation Serif".into();
    set_layout(layout);
    let mut session = quire_core::session::QuireSession::new();
    session.add_font_bytes(base);
    assert!(session.add_user_font_bytes("NotoLoopedThai.ttf", thai) > 0);
    session
        .load_project_archive(&quire_core::archive::export_project_archive(&project).unwrap())
        .unwrap();
    (session, thai_digest)
}

fn text_chapter(
    id: u32,
    text: &str,
    children: Vec<quire_core::model::LiteraryNode>,
) -> quire_core::model::LiteraryNode {
    use quire_core::model::{Block, Inline, LiteraryNode, NodeId, NodeKind};
    LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        // Not "Chapter N": such a title is its own label, so no label prints.
        title: "Opening".into(),
        blocks: vec![Block::paragraph(vec![Inline::Text(text.into())])],
        children,
    }
}

fn part(
    id: u32,
    title: &str,
    children: Vec<quire_core::model::LiteraryNode>,
) -> quire_core::model::LiteraryNode {
    use quire_core::model::{LiteraryNode, NodeId, NodeKind};
    LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Part,
        title: title.into(),
        blocks: Vec::new(),
        children,
    }
}

/// A preview typesets its resolved target (a chapter, an implicit divider, or the first chapter
/// of the volume), so its crash record names only that target's fonts rather than the whole book.
#[test]
fn preview_font_attribution_follows_the_previewed_chapter() {
    use quire_core::model::NodeId;
    use quire_core::session::QuireSession;

    let chapters = vec![
        text_chapter(2, "Plain English.", Vec::new()),
        text_chapter(3, "ก", Vec::new()),
    ];
    let (mut session, thai_digest) =
        session_with_thai_fallback(vec![part(1, "Part", chapters)], |_| {});

    let names_thai = |session: &QuireSession, node: Option<u32>| {
        session
            .preview_active_font_refs(1, node.map(NodeId))
            .iter()
            .any(|font| font.digest == thai_digest)
    };
    // Asked twice in alternation, so one target's cached answer is never served for another.
    for _ in 0..2 {
        assert!(!names_thai(&session, Some(2)));
        assert!(names_thai(&session, Some(3)));
        // `None` previews the volume's first chapter (NodeId(2), Latin only).
        assert!(!names_thai(&session, None));
        // `Some(1)` previews Part 1's own divider page ("Part", Latin only).
        assert!(!names_thai(&session, Some(1)));
        // Whole-volume attribution still includes Chapter 3's Thai font.
        assert!(
            session
                .referenced_active_font_refs(Some(1), &[])
                .iter()
                .any(|font| font.digest == thai_digest)
        );
    }

    session
        .edit_block(NodeId(2), 0, "Now with ก.".into())
        .unwrap();
    assert!(names_thai(&session, Some(2)));
    assert!(names_thai(&session, None));
}

/// A part title prints only on its divider page. The crash record of the book and of the divider's
/// own preview must name the font it needs, although no chapter uses that font.
#[test]
fn font_attribution_includes_a_font_only_a_part_title_needs() {
    use quire_core::model::NodeId;

    let chapter = text_chapter(2, "Plain English.", Vec::new());
    let (session, thai_digest) =
        session_with_thai_fallback(vec![part(1, "ก", vec![chapter])], |_| {});
    let names_thai = |refs: Vec<quire_core::typeset::ActiveFontRef>| {
        refs.iter().any(|font| font.digest == thai_digest)
    };

    assert!(names_thai(
        session.referenced_active_font_refs(Some(1), &[])
    ));
    assert!(names_thai(
        session.preview_active_font_refs(1, Some(NodeId(1)))
    ));
    // The chapter's preview prints no divider, so the title is the only reason for the font.
    assert!(!names_thai(
        session.preview_active_font_refs(1, Some(NodeId(2)))
    ));
}

/// A chapter with sub-chapters at depth < 2 opens a divider page and suppresses its chapter
/// heading/label in both the printed book and single-chapter preview. A leaf chapter or a
/// container nested past the two divider levels keeps its chapter label, so its preview crash
/// record must attribute the label's font.
#[test]
fn preview_font_attribution_matches_chapter_label_suppression_across_container_depths() {
    use quire_core::model::{ChapterLabelMode, NodeId};

    let leaf_deep = text_chapter(4, "Plain English.", Vec::new());
    let deep_container = text_chapter(3, "Plain English.", vec![leaf_deep]);
    let mid_container = text_chapter(2, "Plain English.", vec![deep_container]);
    let outer_container = text_chapter(1, "Plain English.", vec![mid_container]);
    let (session, thai_digest) = session_with_thai_fallback(vec![outer_container], |layout| {
        layout.chapter_label_mode = ChapterLabelMode::LabeledNumber;
        layout.chapter_label_text = Some("ก".into());
    });

    // Depths 0 and 1 open their own divider pages and suppress chapter headings/labels.
    for id in [1, 2] {
        let refs = session.preview_active_font_refs(1, Some(NodeId(id)));
        assert!(
            !refs.iter().any(|font| font.digest == thai_digest),
            "divider-opening chapter {id} suppresses its label and must not attribute Thai: {refs:?}"
        );
    }
    // Depth 2 container (beyond 2 divider levels) and depth 3 leaf both print the chapter label.
    for id in [3, 4] {
        let refs = session.preview_active_font_refs(1, Some(NodeId(id)));
        assert!(
            refs.iter().any(|font| font.digest == thai_digest),
            "labeled chapter {id} must attribute Thai label font: {refs:?}"
        );
    }
}

#[test]
fn quarantined_archive_font_survives_save_without_parsing_and_restores_on_reenable() {
    use std::collections::HashSet;

    use quire_core::archive::{export_project_archive, import_project_archive};
    use quire_core::model::{
        AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work,
    };
    use quire_core::session::QuireSession;
    use quire_core::typeset::font_bytes_digest;

    let base = common::load_test_font_bytes().expect("bundled Liberation Serif");
    let custom_bytes = rename_liberation_family_16(&base, "ArchiveKeepFonts");
    let custom_digest = font_bytes_digest(&custom_bytes);

    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("Hello".into())])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let mut project = Project::from_work(work);
    project.volumes[0].layout.font_family = "ArchiveKeepFonts".into();
    project
        .custom_fonts
        .insert("ArchiveKeep.ttf", "font/ttf", custom_bytes.clone());
    let initial_archive = export_project_archive(&project).unwrap();

    // 1. Open archive while the embedded font is already quarantined: it must NOT be loaded into
    //    `font_families()`, and saving `.quire` must preserve its bytes losslessly.
    let mut session = QuireSession::new();
    session.set_quarantined_font_digests(HashSet::from([custom_digest.clone()]));
    session.load_project_archive(&initial_archive).unwrap();
    assert!(
        session.font_families().is_empty(),
        "quarantined archive font must stay skipped on open: {:?}",
        session.font_families()
    );

    let resaved = session.export_project_archive().unwrap();
    let reopened_raw = import_project_archive(&resaved).unwrap();
    assert!(
        reopened_raw
            .custom_fonts
            .items
            .values()
            .any(|asset| asset.bytes == custom_bytes),
        "saving .quire while an archive font is quarantined must preserve its bytes"
    );

    // 2. Re-enabling lifts quarantine and hydrates the unparsed archive font immediately.
    assert!(session.set_quarantined_font_digests(HashSet::new()));
    assert!(
        session
            .font_families()
            .iter()
            .any(|f| f.eq_ignore_ascii_case("ArchiveKeepFonts")),
        "re-enabling must restore the archived font family: {:?}",
        session.font_families()
    );

    // 3. Quarantining mid-session (after already parsed) and saving must ALSO preserve its bytes.
    assert!(session.set_quarantined_font_digests(HashSet::from([custom_digest])));
    assert!(session.font_families().is_empty());
    let saved_mid_session = session.export_project_archive().unwrap();
    let reopened_mid = import_project_archive(&saved_mid_session).unwrap();
    assert!(
        reopened_mid
            .custom_fonts
            .items
            .values()
            .any(|asset| asset.bytes == custom_bytes),
        "mid-session quarantine must not strip an embedded archive font on save"
    );
}

#[test]
fn fallback_font_attribution_discovers_late_scripts_past_many_uncovered_blocks_and_stays_bounded() {
    use quire_core::archive::export_project_archive;
    use quire_core::model::{
        AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
    };
    use quire_core::session::QuireSession;
    use quire_core::typeset::font_bytes_digest;

    let base = common::load_test_font_bytes().expect("bundled Liberation Serif");
    let thai_custom =
        rename_liberation_family_16(&with_thai_sample_cmap(&base), "CustomThaiBook01");
    let thai_digest = font_bytes_digest(&thai_custom);

    // Build a 3,000-chapter book whose opening chapter carries >320 uncovered code points across
    // >100 distinct non-profiled Unicode blocks plus >8 uncovered Thai code points before the
    // final chapter uses Thai 'ก' (U+0E01), which is covered only by the custom fallback font.
    let mut noise = String::with_capacity(1024);
    for cp in (0x10000u32..0x18000u32).step_by(96) {
        if let Some(ch) = char::from_u32(cp) {
            noise.push(ch);
        }
    }
    for cp in [
        0x0E02u32, 0x0E03, 0x0E04, 0x0E05, 0x0E06, 0x0E07, 0x0E3B, 0x0E3C, 0x0E3D, 0x0E3E,
    ] {
        if let Some(ch) = char::from_u32(cp) {
            noise.push(ch);
        }
    }

    let mut chapters = Vec::with_capacity(3_000);
    chapters.push(LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Chapter,
        title: "Ch 1".into(),
        blocks: vec![Block::paragraph(vec![Inline::Text(noise)])],
        children: Vec::new(),
    });
    for i in 2..3_000u32 {
        chapters.push(LiteraryNode {
            id: NodeId(i),
            kind: NodeKind::Chapter,
            title: format!("Ch {i}"),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Standard Latin prose for linear scaling verification.".into(),
            )])],
            children: Vec::new(),
        });
    }
    chapters.push(LiteraryNode {
        id: NodeId(3_000),
        kind: NodeKind::Chapter,
        title: "Ch 3000".into(),
        blocks: vec![Block::paragraph(vec![Inline::Text(
            "Final Thai glyph ก.".into(),
        )])],
        children: Vec::new(),
    });

    let work = Work {
        metadata: WorkMetadata {
            title: "Large Multi-Script Book".into(),
            ..Default::default()
        },
        tree: chapters,
        assets: AssetStore::default(),
        ..Default::default()
    };
    let project = Project::from_work(work);
    let archive = export_project_archive(&project).unwrap();

    let mut session = QuireSession::new();
    session.add_font_bytes(base);
    assert!(session.add_user_font_bytes("CustomThaiBook01.ttf", thai_custom) > 0);
    session.load_project_archive(&archive).unwrap();

    let started = Instant::now();
    let refs = session.referenced_active_font_refs(Some(1), &[]);
    let elapsed = started.elapsed();

    assert!(
        refs.iter().any(|r| r.digest == thai_digest),
        "late Thai fallback font must still be attributed past >300 uncovered blocks and >8 Thai misses: {refs:?}"
    );
    assert!(
        elapsed.as_secs_f64() < 1.0,
        "3,000-chapter fallback attribution scan took too long: {elapsed:?}"
    );
}

#[test]
fn single_chapter_preview_attributes_part_running_head_font_and_skips_suppressed_part_intro_title()
{
    use quire_core::archive::export_project_archive;
    use quire_core::model::{
        AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, RunningHeadRecto, Work,
        WorkMetadata,
    };
    use quire_core::session::QuireSession;
    use quire_core::typeset::{PreviewFormat, font_bytes_digest};

    let base = common::load_test_font_bytes().expect("bundled Liberation Serif");
    let thai_custom =
        rename_liberation_family_16(&with_thai_sample_cmap(&base), "CustomThaiPart01");
    let thai_digest = font_bytes_digest(&thai_custom);

    let work = Work {
        metadata: WorkMetadata {
            title: "Part Head Preview".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(10),
            kind: NodeKind::Part,
            title: "Part ก".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Latin-only part introduction prose.".into(),
            )])],
            children: vec![LiteraryNode {
                id: NodeId(11),
                kind: NodeKind::Chapter,
                title: "Harbour".into(),
                blocks: (0..40)
                    .map(|i| {
                        Block::paragraph(vec![Inline::Text(format!(
                            "Harbour paragraph {i} with Latin text spanning multiple pages for running heads."
                        ))])
                    })
                    .collect(),
                children: Vec::new(),
            }],
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let mut project = Project::from_work(work);
    {
        let l = &mut project.volumes[0].layout;
        l.include_title_page = false;
        l.include_end_page = false;
        l.running_headers = true;
        l.running_head_recto = RunningHeadRecto::PartAndChapter;
    }
    let archive = export_project_archive(&project).unwrap();

    let mut session = QuireSession::new();
    session.add_font_bytes(base);
    assert!(session.add_user_font_bytes("CustomThaiPart01.ttf", thai_custom) > 0);
    session.load_project_archive(&archive).unwrap();

    // 1. Single-chapter preview under PartAndChapter must attribute the Thai Part running-head
    //    fallback font AND compile cleanly without missing-glyph warnings.
    let chapter_refs = session.preview_active_font_refs(1, Some(NodeId(11)));
    assert!(
        chapter_refs.iter().any(|r| r.digest == thai_digest),
        "PartAndChapter single-chapter preview must attribute ancestor Part fallback font: {chapter_refs:?}"
    );
    let preview = session
        .preview_chapter_window(1, Some(NodeId(11)), 2, 0, false, PreviewFormat::Pdf)
        .expect("chapter preview compiles with Part Thai fallback");
    assert!(
        !preview
            .structured_warnings
            .iter()
            .any(|w| w.code == quire_core::diagnostics::WarningCode::MissingGlyphs),
        "ancestor Part Thai title must not emit missing-glyph warnings: {:?}",
        preview.structured_warnings
    );

    // 2. Single-chapter preview of the Part intro suppresses its heading and running head, so it
    //    must NOT attribute the Thai font when its body blocks are Latin-only.
    let intro_refs = session.preview_active_font_refs(1, Some(NodeId(10)));
    assert!(
        !intro_refs.iter().any(|r| r.digest == thai_digest),
        "Part intro single-chapter preview suppresses its title and must not attribute Thai font: {intro_refs:?}"
    );

    // 3. Explicit DividerPage preview of the SAME Part prints its Thai title, so selector-aware
    //    attribution MUST include the Thai font AND the divider preview itself must compile with
    //    zero missing-glyph warnings.
    let divider_refs = session.preview_active_font_refs_for(
        1,
        Some(NodeId(10)),
        Some(quire_core::typeset::PreviewPageKind::DividerPage),
        None,
    );
    assert!(
        divider_refs.iter().any(|r| r.digest == thai_digest),
        "explicit DividerPage preview must attribute the Thai Part title font: {divider_refs:?}"
    );
    let divider_preview = session
        .preview_chapter_with_page_kind(
            1,
            Some(NodeId(10)),
            1,
            0,
            true,
            PreviewFormat::Pdf,
            Some(quire_core::typeset::PreviewPageKind::DividerPage),
        )
        .expect("explicit DividerPage preview compiles cleanly");
    assert!(
        !divider_preview
            .structured_warnings
            .iter()
            .any(|w| w.code == quire_core::diagnostics::WarningCode::MissingGlyphs),
        "explicit DividerPage preview must include Thai fallback in preamble: {:?}",
        divider_preview.structured_warnings
    );

    // 4. Excluded chapter with Thai prose is omitted from whole-volume attribution but MUST be
    //    attributed when explicitly targeted for chapter preview / Test Print.
    let mut excl_work = Work {
        metadata: WorkMetadata {
            title: "Excluded Proof".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Assigned".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Plain Latin.".into())])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Excluded".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Thai ก prose.".into())])],
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };
    excl_work.metadata.language = Some("en".into());
    let mut excl_project = Project::from_work(excl_work);
    excl_project.volumes[0].node_ids = vec![NodeId(1)];
    let excl_archive = export_project_archive(&excl_project).unwrap();
    let mut excl_session = QuireSession::new();
    let base2 = common::load_test_font_bytes().expect("bundled Liberation Serif");
    let thai2 = rename_liberation_family_16(&with_thai_sample_cmap(&base2), "CustomThaiExcl01");
    let thai2_digest = font_bytes_digest(&thai2);
    excl_session.add_font_bytes(base2);
    assert!(excl_session.add_user_font_bytes("CustomThaiExcl01.ttf", thai2) > 0);
    excl_session.load_project_archive(&excl_archive).unwrap();

    assert!(
        !excl_session
            .referenced_active_font_refs(Some(1), &[])
            .iter()
            .any(|r| r.digest == thai2_digest),
        "assigned volume alone does not use excluded chapter's Thai font"
    );
    assert!(
        excl_session
            .preview_active_font_refs_for(1, Some(NodeId(2)), None, None)
            .iter()
            .any(|r| r.digest == thai2_digest),
        "explicit chapter proof / preview for excluded chapter must attribute its Thai font"
    );
}

fn with_thai_range_cmap(base: &[u8], end_cp: u16) -> Vec<u8> {
    let (ver, mut tables) = unpack_sfnt(base);
    let seg_count: u16 = 3;
    let mut sub = Vec::new();
    sub.extend_from_slice(&4u16.to_be_bytes());
    sub.extend_from_slice(&0u16.to_be_bytes());
    sub.extend_from_slice(&0u16.to_be_bytes());
    sub.extend_from_slice(&(seg_count * 2).to_be_bytes());
    sub.extend_from_slice(&4u16.to_be_bytes());
    sub.extend_from_slice(&1u16.to_be_bytes());
    sub.extend_from_slice(&2u16.to_be_bytes());
    for end in [0x0041u16, end_cp, 0xFFFFu16] {
        sub.extend_from_slice(&end.to_be_bytes());
    }
    sub.extend_from_slice(&0u16.to_be_bytes());
    for start in [0x0041u16, 0x0E01u16, 0xFFFFu16] {
        sub.extend_from_slice(&start.to_be_bytes());
    }
    for delta in [36i16.wrapping_sub(0x0041), 36i16.wrapping_sub(0x0E01), 1i16] {
        sub.extend_from_slice(&delta.to_be_bytes());
    }
    for _ in 0..3 {
        sub.extend_from_slice(&0u16.to_be_bytes());
    }
    let sub_len = sub.len() as u16;
    sub[2..4].copy_from_slice(&sub_len.to_be_bytes());
    let mut cmap = Vec::new();
    cmap.extend_from_slice(&0u16.to_be_bytes());
    cmap.extend_from_slice(&1u16.to_be_bytes());
    cmap.extend_from_slice(&3u16.to_be_bytes());
    cmap.extend_from_slice(&1u16.to_be_bytes());
    cmap.extend_from_slice(&12u32.to_be_bytes());
    cmap.extend_from_slice(&sub);
    upsert_table(&mut tables, *b"cmap", cmap);
    pack_sfnt(ver, tables)
}

#[test]
fn preview_font_attribution_covers_implicit_dividers_added_pages_empty_leaves_and_special_pages() {
    use quire_core::archive::export_project_archive;
    use quire_core::model::{
        AddedPage, AddedPageKind, AddedPagePosition, AssetStore, Block, Inline, LiteraryNode,
        NodeId, NodeKind, Project, Work, WorkMetadata,
    };
    use quire_core::session::QuireSession;
    use quire_core::typeset::{PreviewPageKind, font_bytes_digest};

    let base = common::load_test_font_bytes().expect("bundled Liberation Serif");
    // Noto Looped Thai (curated Thai candidate) covers only U+0E01 ('ก'); CustomThaiSans01 covers
    // U+0E01..=U+0E02 ('ก','ข'). Scanning page A ('ข') before page B ('ก') would pick
    // CustomThaiSans01 and shadow Noto Looped Thai unless page B is scanned in isolation.
    let serif_thai =
        rename_liberation_family_16(&with_thai_range_cmap(&base, 0x0E01), "Noto Looped Thai");
    let sans_thai =
        rename_liberation_family_16(&with_thai_range_cmap(&base, 0x0E02), "CustomThaiSans01");
    let serif_digest = font_bytes_digest(&serif_thai);
    let sans_digest = font_bytes_digest(&sans_thai);

    // Depth-3 pure container (Volume 1 -> Part 2 -> Book 3 titled "ก" -> Leaf 4 Latin),
    // plus an unassigned pure Part (NodeId 10, titled "ก", blocks: [], children: [11]),
    // plus an unassigned empty-block leaf chapter (NodeId 20, titled "ก", blocks: [], children: []).
    let work = Work {
        metadata: WorkMetadata {
            title: "Selector Matrix".into(),
            language: Some("en".into()),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Part,
                title: "Vol I".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Part,
                    title: "Part I".into(),
                    blocks: Vec::new(),
                    children: vec![LiteraryNode {
                        id: NodeId(3),
                        kind: NodeKind::Part,
                        title: "ก".into(),
                        blocks: Vec::new(),
                        children: vec![LiteraryNode {
                            id: NodeId(4),
                            kind: NodeKind::Chapter,
                            title: "Assigned Latin".into(),
                            blocks: vec![Block::paragraph(vec![Inline::Text(
                                "Plain Latin.".into(),
                            )])],
                            children: Vec::new(),
                        }],
                    }],
                }],
            },
            LiteraryNode {
                id: NodeId(10),
                kind: NodeKind::Part,
                title: "ก".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(11),
                    kind: NodeKind::Chapter,
                    title: "Excluded Child".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Excluded prose.".into(),
                    )])],
                    children: Vec::new(),
                }],
            },
            LiteraryNode {
                id: NodeId(20),
                kind: NodeKind::Chapter,
                title: "ก".into(),
                blocks: Vec::new(),
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let mut project = Project::from_work(work);
    project.volumes[0].node_ids = vec![NodeId(4)];
    project.volumes[0].layout.include_end_page = false;
    project.volumes[0].layout.end_page_title = Some("ก".into());
    project.volumes[0].layout.added_pages = vec![
        AddedPage {
            id: "page-a".into(),
            name: "Page A".into(),
            kind: AddedPageKind::Dedication,
            position: AddedPagePosition::AfterTitle,
            enabled: true,
            starts_on: Default::default(),
            heading: None,
            text: Some("ข".into()),
            source: None,
            asset_id: None,
            framing: Default::default(),
            list_in_contents: false,
        },
        AddedPage {
            id: "page-b".into(),
            name: "Page B".into(),
            kind: AddedPageKind::Dedication,
            position: AddedPagePosition::AfterTitle,
            enabled: true,
            starts_on: Default::default(),
            heading: None,
            text: Some("ก".into()),
            source: None,
            asset_id: None,
            framing: Default::default(),
            list_in_contents: false,
        },
    ];
    let archive = export_project_archive(&project).unwrap();
    let mut session = QuireSession::new();
    session.add_font_bytes(base);
    assert!(session.add_user_font_bytes("NotoLoopedThai.ttf", serif_thai) > 0);
    assert!(session.add_user_font_bytes("CustomThaiSans01.ttf", sans_thai) > 0);
    session.load_project_archive(&archive).unwrap();

    let has = |refs: Vec<quire_core::typeset::ActiveFontRef>, digest: &str| {
        refs.iter().any(|r| r.digest == digest)
    };

    // 1. Implicit divider preview (`page_kind: None`) for BOTH unassigned Part (10) AND depth-3
    //    assigned pure container (3) must attribute Noto Serif Thai.
    assert!(has(
        session.preview_active_font_refs_for(1, Some(NodeId(10)), None, None),
        &serif_digest
    ));
    assert!(has(
        session.preview_active_font_refs_for(1, Some(NodeId(3)), None, None),
        &serif_digest
    ));

    // 2. Excluded empty-block leaf chapter (20) titled "ก" must attribute Noto Serif Thai.
    assert!(has(
        session.preview_active_font_refs_for(1, Some(NodeId(20)), None, None),
        &serif_digest
    ));

    // 3. AddedPage attribution must isolate the selected page_id: page-b selects Serif (not
    //    shadowed by page-a's Sans), while page-a selects Sans (not Serif). Also verify the actual
    //    compiled PDF embeds Noto Serif Thai (proving preamble stack == attribution stack).
    let page_b_refs = session.preview_active_font_refs_for(
        1,
        None,
        Some(PreviewPageKind::AddedPage),
        Some("page-b"),
    );
    assert!(
        has(page_b_refs.clone(), &serif_digest) && !has(page_b_refs, &sans_digest),
        "page-b must attribute only Noto Serif Thai without shadowing from page-a"
    );
    let page_b_pdf = session
        .preview_chapter_with_selector(
            1,
            None,
            1,
            0,
            true,
            quire_core::typeset::PreviewFormat::Pdf,
            Some(PreviewPageKind::AddedPage),
            Some("page-b"),
        )
        .expect("page-b preview compiles")
        .pdf_bytes
        .expect("page-b pdf bytes");
    let embedded_fonts = |pdf: &[u8]| -> Vec<String> {
        let doc = lopdf::Document::load_mem(pdf).unwrap();
        doc.objects
            .values()
            .filter_map(|o| o.as_dict().ok())
            .filter_map(|d| d.get(b"BaseFont").ok())
            .filter_map(|n| n.as_name().ok())
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .collect()
    };
    let page_b_fonts = embedded_fonts(&page_b_pdf);
    assert!(
        page_b_fonts.iter().any(|f| f.contains("NotoLoopedThai0"))
            && !page_b_fonts.iter().any(|f| f.contains("CustomThaiSans0")),
        "page-b PDF must embed NotoLoopedThai0 (matching attribution), got: {page_b_fonts:?}"
    );
    let page_a_pdf = session
        .preview_chapter_with_selector(
            1,
            None,
            1,
            0,
            true,
            quire_core::typeset::PreviewFormat::Pdf,
            Some(PreviewPageKind::AddedPage),
            Some("page-a"),
        )
        .expect("page-a preview compiles")
        .pdf_bytes
        .expect("page-a pdf bytes");
    let page_a_fonts = embedded_fonts(&page_a_pdf);
    assert!(
        page_a_fonts.iter().any(|f| f.contains("CustomThaiSans0"))
            && !page_a_fonts.iter().any(|f| f.contains("NotoLoopedThai0")),
        "page-a PDF must embed CustomThaiSans0 (matching attribution), got: {page_a_fonts:?}"
    );
    let div_pdf = session
        .preview_chapter_with_selector(
            1,
            Some(NodeId(10)),
            1,
            0,
            true,
            quire_core::typeset::PreviewFormat::Pdf,
            Some(PreviewPageKind::DividerPage),
            None,
        )
        .expect("unassigned divider preview compiles")
        .pdf_bytes
        .expect("divider pdf bytes");
    let div_fonts = embedded_fonts(&div_pdf);
    assert!(
        div_fonts.iter().any(|f| f.contains("NotoLoopedThai0")),
        "divider PDF preamble must embed NotoLoopedThai0 (matching attribution), got: {div_fonts:?}"
    );
    let page_a_refs = session.preview_active_font_refs_for(
        1,
        None,
        Some(PreviewPageKind::AddedPage),
        Some("page-a"),
    );
    assert!(
        has(page_a_refs.clone(), &sans_digest) && !has(page_a_refs, &serif_digest),
        "page-a must attribute only Noto Sans Thai"
    );

    // 4. Special pages isolate their own text: EndPage (even toggled off) attributes Serif;
    //    TitlePage (Latin only) attributes neither Thai font.
    assert!(has(
        session.preview_active_font_refs_for(1, None, Some(PreviewPageKind::EndPage), None),
        &serif_digest
    ));
    let title_refs =
        session.preview_active_font_refs_for(1, None, Some(PreviewPageKind::TitlePage), None);
    assert!(
        !has(title_refs.clone(), &serif_digest) && !has(title_refs, &sans_digest),
        "Latin TitlePage preview must not pull in added-page or end-page Thai fonts"
    );
}

#[test]
fn preview_font_attribution_matches_embedded_pdf_across_default_shifted_and_clipped_windows() {
    use quire_core::archive::export_project_archive;
    use quire_core::model::{
        AddedPage, AddedPageKind, AddedPagePosition, AssetStore, Block, Inline, LiteraryNode,
        NodeId, NodeKind, Project, Work, WorkMetadata,
    };
    use quire_core::session::QuireSession;
    use quire_core::typeset::{PreviewFormat, font_bytes_digest};

    let base = common::load_test_font_bytes().expect("bundled Liberation Serif");
    let serif_thai =
        rename_liberation_family_16(&with_thai_range_cmap(&base, 0x0E01), "Noto Looped Thai");
    let sans_thai =
        rename_liberation_family_16(&with_thai_range_cmap(&base, 0x0E02), "CustomThaiSans01");
    let serif_digest = font_bytes_digest(&serif_thai);
    let sans_digest = font_bytes_digest(&sans_thai);

    let embedded_fonts = |pdf: &[u8]| -> Vec<String> {
        let doc = lopdf::Document::load_mem(pdf).unwrap();
        doc.objects
            .values()
            .filter_map(|o| o.as_dict().ok())
            .filter_map(|d| d.get(b"BaseFont").ok())
            .filter_map(|n| n.as_name().ok())
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .collect()
    };

    // Chapter 1: small chapter with 'ก' only, while an enabled AddedPage has 'ข'.
    // Default selector (`node_id: None, page_kind: None, added_page_id: None`) must attribute AND
    // embed NotoLoopedThai0 (not CustomThaiSans0 from the added page).
    let ch1 = LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Chapter,
        title: "Opening".into(),
        blocks: vec![Block::paragraph(vec![Inline::Text("ก".into())])],
        children: Vec::new(),
    };
    // Chapter 2: 600 short paragraphs exceeding MAX_PREVIEW_BLOCKS (500) so `page_offset = 4`
    // slides past block 0 ('ข'). Both attribution and shifted PDF must embed CustomThaiSans0.
    let mut shifted_blocks = Vec::with_capacity(600);
    shifted_blocks.push(Block::paragraph(vec![Inline::Text("ข".into())]));
    for i in 1..600 {
        shifted_blocks.push(Block::paragraph(vec![Inline::Text(format!(
            "Paragraph {i} ก repeated prose to advance past opening pages."
        ))]));
    }
    let ch2 = LiteraryNode {
        id: NodeId(2),
        kind: NodeKind::Chapter,
        title: "Shifted".into(),
        blocks: shifted_blocks,
        children: Vec::new(),
    };
    // Chapter 3: 600 short paragraphs with 'ก' at block 0 and 'ข' in the clipped tail (block 550).
    // Every embedded non-bundled PDF font on page 0 must be covered by attribution.
    let mut tail_blocks = Vec::with_capacity(600);
    for i in 0..600 {
        let glyph = if i == 550 { "ข" } else { "ก" };
        tail_blocks.push(Block::paragraph(vec![Inline::Text(format!(
            "Paragraph {i} {glyph} clipped tail coverage check."
        ))]));
    }
    let ch3 = LiteraryNode {
        id: NodeId(3),
        kind: NodeKind::Chapter,
        title: "Tail".into(),
        blocks: tail_blocks,
        children: Vec::new(),
    };

    let work = Work {
        metadata: WorkMetadata {
            title: "Window Attribution".into(),
            language: Some("en".into()),
            ..Default::default()
        },
        tree: vec![ch1, ch2, ch3],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let mut project = Project::from_work(work);
    project.volumes[0].layout.added_pages = vec![AddedPage {
        id: "ded-x".into(),
        name: "Dedication".into(),
        kind: AddedPageKind::Dedication,
        position: AddedPagePosition::AfterTitle,
        enabled: true,
        starts_on: Default::default(),
        heading: None,
        text: Some("ข".into()),
        source: None,
        asset_id: None,
        framing: Default::default(),
        list_in_contents: false,
    }];
    let archive = export_project_archive(&project).unwrap();
    let mut session = QuireSession::new();
    session.add_font_bytes(base);
    assert!(session.add_user_font_bytes("NotoLoopedThai.ttf", serif_thai) > 0);
    assert!(session.add_user_font_bytes("CustomThaiSans01.ttf", sans_thai) > 0);
    session.load_project_archive(&archive).unwrap();

    let has = |refs: &[quire_core::typeset::ActiveFontRef], digest: &str| {
        refs.iter().any(|r| r.digest == digest)
    };

    // 1. Default selector preview (`None, None, None`).
    let default_refs = session.preview_active_font_refs_for(1, None, None, None);
    let default_pdf = session
        .preview_chapter_with_selector(1, None, 1, 0, false, PreviewFormat::Pdf, None, None)
        .expect("default preview compiles")
        .pdf_bytes
        .expect("default pdf");
    let default_fonts = embedded_fonts(&default_pdf);
    assert!(
        has(&default_refs, &serif_digest) && !has(&default_refs, &sans_digest),
        "default selector attribution must pick NotoLoopedThai0, got {default_refs:?}"
    );
    assert!(
        default_fonts.iter().any(|f| f.contains("NotoLoopedThai0"))
            && !default_fonts.iter().any(|f| f.contains("CustomThaiSans0")),
        "default selector PDF must embed NotoLoopedThai0, got {default_fonts:?}"
    );

    // 2. Shifted sliced chapter preview (`page_offset = 4`, block 0 skipped from rendered slice).
    let shifted_refs = session.preview_active_font_refs_for(1, Some(NodeId(2)), None, None);
    let shifted_preview = session
        .preview_chapter_with_selector(
            1,
            Some(NodeId(2)),
            1,
            4,
            false,
            PreviewFormat::Pdf,
            None,
            None,
        )
        .expect("shifted sliced preview compiles");
    assert!(
        shifted_preview.truncated,
        "chapter 2 must slice at 600 blocks"
    );
    let shifted_fonts = embedded_fonts(&shifted_preview.pdf_bytes.expect("shifted pdf"));
    assert!(
        has(&shifted_refs, &sans_digest),
        "shifted chapter attribution must include CustomThaiSans0, got {shifted_refs:?}"
    );
    assert!(
        shifted_fonts.iter().any(|f| f.contains("CustomThaiSans0"))
            && !shifted_fonts.iter().any(|f| f.contains("NotoLoopedThai0")),
        "shifted sliced PDF must keep chapter font CustomThaiSans0 (matching attribution), got {shifted_fonts:?}"
    );

    // 3. Clipped-tail chapter preview (`page_offset = 0`, block 550 clipped).
    let tail_refs = session.preview_active_font_refs_for(1, Some(NodeId(3)), None, None);
    let tail_preview = session
        .preview_chapter_with_selector(
            1,
            Some(NodeId(3)),
            1,
            0,
            false,
            PreviewFormat::Pdf,
            None,
            None,
        )
        .expect("clipped tail preview compiles");
    assert!(
        tail_preview.truncated,
        "chapter 3 must clip tail at 600 blocks"
    );
    let tail_fonts = embedded_fonts(&tail_preview.pdf_bytes.expect("tail pdf"));
    assert!(
        has(&tail_refs, &serif_digest) && has(&tail_refs, &sans_digest),
        "clipped-tail attribution must track both Thai fallbacks used by chapter 3, got {tail_refs:?}"
    );
    assert!(
        tail_fonts.iter().any(|f| f.contains("NotoLoopedThai0"))
            && !tail_fonts.iter().any(|f| f.contains("CustomThaiSans0")),
        "clipped-tail page 0 (containing only 'ก') must embed NotoLoopedThai0, got {tail_fonts:?}"
    );

    // 4. Shifted slice must never cut between a visible full-page plate and its suppressed paired
    //    caption (`Fig. 2: ก`), which would resurrect the suppressed text and embed an unrecorded
    //    fallback font.
    let mut plate_blocks = Vec::with_capacity(560);
    plate_blocks.push(Block::Image {
        asset_id: quire_core::model::AssetId("plate1.png".into()),
        alt: "Plate 1".into(),
        caption: None,
    });
    plate_blocks.push(Block::Image {
        asset_id: quire_core::model::AssetId("plate2.png".into()),
        alt: "Plate 2".into(),
        caption: None,
    });
    plate_blocks.push(Block::paragraph(vec![Inline::Text("Fig. 2: ก".into())]));
    for i in 0..550 {
        plate_blocks.push(Block::paragraph(vec![Inline::Text(format!(
            "Plain English prose paragraph {i} continuing well past two plates."
        ))]));
    }
    let ch4 = LiteraryNode {
        id: NodeId(4),
        kind: NodeKind::Chapter,
        title: "Suppressed Caption".into(),
        blocks: plate_blocks,
        children: Vec::new(),
    };
    let mut work4 = Work {
        metadata: WorkMetadata {
            title: "Suppressed Caption Boundary".into(),
            language: Some("en".into()),
            ..Default::default()
        },
        tree: vec![ch4],
        assets: AssetStore::default(),
        ..Default::default()
    };
    // Tiny valid 1x1 PNG so both full-page plates load cleanly.
    let tiny_png: Vec<u8> = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    for id in ["plate1.png", "plate2.png"] {
        work4.assets.insert(id, "image/png", tiny_png.clone());
    }
    let mut proj4 = Project::from_work(work4);
    for id in ["plate1.png", "plate2.png"] {
        proj4.image_overrides.insert(
            quire_core::model::AssetId(id.into()),
            quire_core::model::ImageSpec {
                placement: quire_core::model::ImagePlacement::FullPagePlate,
                caption_override: Some(String::new()),
                ..Default::default()
            },
        );
    }
    let archive4 = export_project_archive(&proj4).unwrap();
    session.load_project_archive(&archive4).unwrap();
    let cap_refs = session.preview_active_font_refs_for(1, Some(NodeId(4)), None, None);
    assert!(
        !has(&cap_refs, &serif_digest) && !has(&cap_refs, &sans_digest),
        "suppressed paired caption must not require Thai fonts, got {cap_refs:?}"
    );
    let cap_preview = session
        .preview_chapter_with_selector(
            1,
            Some(NodeId(4)),
            1,
            4,
            false,
            PreviewFormat::Pdf,
            None,
            None,
        )
        .expect("shifted preview past plates compiles");
    let cap_fonts = embedded_fonts(&cap_preview.pdf_bytes.expect("cap pdf"));
    assert!(
        !cap_fonts
            .iter()
            .any(|f| f.contains("NotoLoopedThai0") || f.contains("CustomThaiSans0")),
        "shifted preview must not resurrect suppressed paired caption or embed unrecorded Thai font, got {cap_fonts:?}"
    );
}

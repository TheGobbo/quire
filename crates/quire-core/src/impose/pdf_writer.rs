//! Zero-clone, 64-bit streaming PDF serializer over an immutable base [`lopdf::Document`] plus a
//! sparse overlay of newly created or modified objects.
//!
//! Why this exists alongside `lopdf`:
//! 1. **Zero full-document cloning:** imposing a 1 GB source PDF into sheets or signatures never
//!    clones source image/font streams or calls `Document::prune_objects()` / `renumber_objects()`.
//! 2. **64-bit cross-reference offsets:** tracks byte offsets as `u64` (formatting standard 10-digit
//!    XRef tables up to 9.31 GiB and PDF 1.5 XRef streams with 8-byte offsets past 9.31 GiB),
//!    avoiding `lopdf`'s `u32` wraparound above 4 GiB.
//! 3. **Linear-time string writing:** escapes literal PDF strings in O(N) instead of `lopdf`'s
//!    quadratic string writer.
//! 4. **True streaming output:** writes directly to any `impl Write` (e.g. `BufWriter<File>` on
//!    native or `Vec<u8>` in memory) without double-buffering giant output PDFs.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{self, Write};

use flate2::{Compression, write::ZlibEncoder};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};

use crate::pdf::ImposeError;

/// An object stored in a [`PdfOverlay`], either newly owned or borrowing raw stream bytes
/// directly from the immutable base [`Document`].
pub(crate) enum OverlayObject<'a> {
    Owned(Object),
    /// Newly constructed stream dictionary paired with borrowed raw bytes from `base` (zero copy).
    BorrowedStream {
        dict: Dictionary,
        content: &'a [u8],
    },
}

/// Sparse copy-on-write overlay over an immutable base [`Document`].
pub(crate) struct PdfOverlay<'a> {
    base: &'a Document,
    overrides: BTreeMap<ObjectId, OverlayObject<'a>>,
    next_id: u32,
}

impl<'a> PdfOverlay<'a> {
    pub(crate) fn new(base: &'a Document) -> Self {
        let next_id = base
            .max_id
            .max(base.objects.keys().map(|&(id, _)| id).max().unwrap_or(0))
            .saturating_add(1)
            .max(1);
        Self {
            base,
            overrides: BTreeMap::new(),
            next_id,
        }
    }

    pub(crate) fn new_object_id(&mut self) -> ObjectId {
        let id = (self.next_id, 0);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    pub(crate) fn add_object(&mut self, obj: impl Into<Object>) -> ObjectId {
        let id = self.new_object_id();
        self.overrides.insert(id, OverlayObject::Owned(obj.into()));
        id
    }

    pub(crate) fn add_borrowed_stream(&mut self, dict: Dictionary, content: &'a [u8]) -> ObjectId {
        let id = self.new_object_id();
        self.overrides
            .insert(id, OverlayObject::BorrowedStream { dict, content });
        id
    }

    pub(crate) fn insert(&mut self, id: ObjectId, obj: impl Into<Object>) {
        self.overrides.insert(id, OverlayObject::Owned(obj.into()));
    }

    /// Resolves a direct or indirect dictionary against both the overlay and the base document.
    pub(crate) fn dereference_dict<'b>(&'b self, obj: &'b Object) -> Option<&'b Dictionary> {
        match obj {
            Object::Dictionary(d) => Some(d),
            Object::Reference(id) => match self.get_overlay_or_base(*id) {
                Some(ResolvedObj::Object(Object::Dictionary(d))) => Some(d),
                _ => None,
            },
            _ => None,
        }
    }

    fn get_overlay_or_base(&self, id: ObjectId) -> Option<ResolvedObj<'_>> {
        if let Some(ov) = self.overrides.get(&id) {
            Some(match ov {
                OverlayObject::Owned(o) => ResolvedObj::Object(o),
                OverlayObject::BorrowedStream { dict, content } => {
                    ResolvedObj::BorrowedStream { dict, content }
                }
            })
        } else {
            self.base.objects.get(&id).map(ResolvedObj::Object)
        }
    }

    /// Walks all objects reachable from `trailer` (pruning orphaned pages/objects automatically),
    /// compacts their object IDs to `1..=K`, and streams a valid PDF directly into `out`.
    pub(crate) fn write_to<W: Write>(
        &self,
        trailer: &Dictionary,
        version: &str,
        out: &mut W,
    ) -> Result<(), ImposeError> {
        self.write_to_with_base_offset(trailer, version, out, 0)
    }

    fn write_to_with_base_offset<W: Write>(
        &self,
        trailer: &Dictionary,
        version: &str,
        out: &mut W,
        initial_offset: u64,
    ) -> Result<(), ImposeError> {
        let mut remap: HashMap<ObjectId, u32> = HashMap::with_capacity(256);
        let mut order: Vec<ObjectId> = Vec::with_capacity(256);
        let mut queue: VecDeque<ObjectId> = VecDeque::with_capacity(256);

        // Seed reachability from filtered trailer entries (skipping XRef-stream-only keys).
        for (k, v) in trailer.iter() {
            if is_xref_only_trailer_key(k) {
                continue;
            }
            enqueue_object_refs(v, &mut queue, 0);
        }

        let mut estimated_stream_bytes = initial_offset;
        while let Some(id) = queue.pop_front() {
            if remap.contains_key(&id) {
                continue;
            }
            let Some(resolved) = self.get_overlay_or_base(id) else {
                continue;
            };
            let new_num = (order.len() as u32)
                .checked_add(1)
                .ok_or_else(|| ImposeError::TooLarge("PDF exceeds maximum object count".into()))?;
            remap.insert(id, new_num);
            order.push(id);
            match resolved {
                ResolvedObj::Object(obj) => {
                    if let Object::Stream(st) = obj {
                        estimated_stream_bytes =
                            estimated_stream_bytes.saturating_add(st.content.len() as u64);
                    }
                    enqueue_object_refs(obj, &mut queue, 0);
                }
                ResolvedObj::BorrowedStream { dict, content } => {
                    estimated_stream_bytes =
                        estimated_stream_bytes.saturating_add(content.len() as u64);
                    for (_, v) in dict.iter() {
                        enqueue_object_refs(v, &mut queue, 0);
                    }
                }
            }
        }

        // Cross-reference streams (used when offsets exceed the 10-digit classic XRef ceiling of
        // 9.31 GiB) require PDF 1.5+. Bump the declared header only when output can approach it.
        let pdf_version =
            if version.is_empty() || (estimated_stream_bytes > 9_000_000_000 && version < "1.5") {
                "1.5"
            } else {
                version
            };
        let mut w = CountingWriter::with_base_offset(out, initial_offset);
        w.write_all(b"%PDF-")?;
        w.write_all(pdf_version.as_bytes())?;
        w.write_all(b"\n%\xE2\xE3\xCF\xD3\n")?;

        let mut offsets: Vec<u64> = Vec::with_capacity(order.len());
        let mut num_buf = String::with_capacity(32);

        for (idx, &old_id) in order.iter().enumerate() {
            let new_num = (idx as u32) + 1;
            offsets.push(w.pos);
            writeln!(w, "{new_num} 0 obj")?;
            match self
                .get_overlay_or_base(old_id)
                .expect("reachable object present")
            {
                ResolvedObj::Object(obj) => write_object(&mut w, obj, &remap, &mut num_buf)?,
                ResolvedObj::BorrowedStream { dict, content } => {
                    write_stream(&mut w, dict, content, &remap, &mut num_buf)?;
                }
            }
            w.write_all(b"\nendobj\n")?;
        }

        let xref_offset = w.pos;
        let max_offset = offsets.iter().copied().max().unwrap_or(0).max(xref_offset);
        let obj_count = order.len() as u32;

        if max_offset <= 9_999_999_999 {
            // Classic ISO 32000-1 §7.5.4 XRef table (10-digit decimal offsets, valid up to 9.31 GiB).
            write!(w, "xref\n0 {}\n0000000000 65535 f \n", obj_count + 1)?;
            for &off in &offsets {
                writeln!(w, "{off:010} 00000 n ")?;
            }
            w.write_all(b"trailer\n<<")?;
            write!(w, "/Size {}", obj_count + 1)?;
            for (k, v) in trailer.iter() {
                if is_xref_only_trailer_key(k) {
                    continue;
                }
                write_name(&mut w, k)?;
                if needs_separator_before(v) {
                    w.write_all(b" ")?;
                }
                write_object(&mut w, v, &remap, &mut num_buf)?;
            }
            w.write_all(b">>\nstartxref\n")?;
            write!(w, "{xref_offset}\n%%EOF\n")?;
        } else {
            // PDF 1.5 Cross-Reference Stream with 8-byte u64 offsets for files > 9.31 GiB.
            let xref_obj_num = obj_count + 1;
            let total_entries = xref_obj_num + 1;
            let mut raw = Vec::with_capacity((total_entries as usize) * 11);
            // Entry 0: free head (type 0, next 0, gen 65535).
            raw.push(0u8);
            raw.extend_from_slice(&0u64.to_be_bytes());
            raw.extend_from_slice(&65535u16.to_be_bytes());
            for &off in &offsets {
                raw.push(1u8);
                raw.extend_from_slice(&off.to_be_bytes());
                raw.extend_from_slice(&0u16.to_be_bytes());
            }
            // Entry for the XRef stream itself.
            raw.push(1u8);
            raw.extend_from_slice(&xref_offset.to_be_bytes());
            raw.extend_from_slice(&0u16.to_be_bytes());

            let compressed = compress_fast(&raw)?;
            write!(w, "{xref_obj_num} 0 obj\n<<")?;
            write!(
                w,
                "/Type/XRef/Size {total_entries}/W[1 8 2]/Filter/FlateDecode/Length {}",
                compressed.len()
            )?;
            for (k, v) in trailer.iter() {
                if is_xref_only_trailer_key(k) {
                    continue;
                }
                write_name(&mut w, k)?;
                if needs_separator_before(v) {
                    w.write_all(b" ")?;
                }
                write_object(&mut w, v, &remap, &mut num_buf)?;
            }
            w.write_all(b">>\nstream\n")?;
            w.write_all(&compressed)?;
            w.write_all(b"\nendstream\nendobj\nstartxref\n")?;
            write!(w, "{xref_offset}\n%%EOF\n")?;
        }

        w.flush()?;
        Ok(())
    }
}

/// Compresses `data` with zlib Deflate level 1 (`Compression::fast()`), which is ~3-5x faster
/// than `lopdf`'s default level-9 compression on sheet content streams.
pub(crate) fn compress_fast(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder =
        ZlibEncoder::new(Vec::with_capacity(data.len() / 2 + 64), Compression::fast());
    encoder.write_all(data)?;
    encoder.finish()
}

/// Builds a fast-compressed FlateDecode [`Stream`] for generated PDF content operators.
pub(crate) fn fast_compressed_stream(dict: Dictionary, raw: Vec<u8>) -> Stream {
    let mut dict = dict;
    match compress_fast(&raw) {
        Ok(compressed) if compressed.len() < raw.len() => {
            dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
            dict.set("Length", Object::Integer(compressed.len() as i64));
            Stream::new(dict, compressed)
        }
        _ => {
            dict.set("Length", Object::Integer(raw.len() as i64));
            Stream::new(dict, raw)
        }
    }
}

enum ResolvedObj<'a> {
    Object(&'a Object),
    BorrowedStream {
        dict: &'a Dictionary,
        content: &'a [u8],
    },
}

fn is_xref_only_trailer_key(key: &[u8]) -> bool {
    matches!(
        key,
        b"Size"
            | b"Prev"
            | b"XRefStm"
            | b"Type"
            | b"W"
            | b"Index"
            | b"Length"
            | b"Filter"
            | b"DecodeParms"
    )
}

fn enqueue_object_refs(obj: &Object, queue: &mut VecDeque<ObjectId>, depth: usize) {
    if depth > 64 {
        return;
    }
    match obj {
        Object::Reference(id) => queue.push_back(*id),
        Object::Array(items) => {
            for item in items {
                enqueue_object_refs(item, queue, depth + 1);
            }
        }
        Object::Dictionary(dict) => {
            for (_, v) in dict.iter() {
                enqueue_object_refs(v, queue, depth + 1);
            }
        }
        Object::Stream(stream) => {
            for (_, v) in stream.dict.iter() {
                enqueue_object_refs(v, queue, depth + 1);
            }
        }
        _ => {}
    }
}

struct CountingWriter<W> {
    inner: W,
    pos: u64,
}

impl<W: Write> CountingWriter<W> {
    fn with_base_offset(inner: W, pos: u64) -> Self {
        Self { inner, pos }
    }
}

impl<W: Write> Write for CountingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.pos = self.pos.saturating_add(n as u64);
        Ok(n)
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.inner.write_all(buf)?;
        self.pos = self.pos.saturating_add(buf.len() as u64);
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn needs_separator_before(obj: &Object) -> bool {
    !matches!(
        obj,
        Object::Name(_) | Object::Array(_) | Object::Dictionary(_) | Object::String(_, _)
    )
}

fn write_name<W: Write>(w: &mut W, bytes: &[u8]) -> io::Result<()> {
    w.write_all(b"/")?;
    let mut run_start = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        let must_escape = !(0x21..=0x7E).contains(&b)
            || matches!(
                b,
                b'#' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
            );
        if must_escape {
            if run_start < i {
                w.write_all(&bytes[run_start..i])?;
            }
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            let esc = [b'#', HEX[(b >> 4) as usize], HEX[(b & 0x0F) as usize]];
            w.write_all(&esc)?;
            run_start = i + 1;
        }
    }
    if run_start < bytes.len() {
        w.write_all(&bytes[run_start..])?;
    }
    Ok(())
}

fn write_string<W: Write>(w: &mut W, bytes: &[u8], format: StringFormat) -> io::Result<()> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    match format {
        StringFormat::Hexadecimal => {
            w.write_all(b"<")?;
            let mut chunk = [0u8; 256];
            for slice in bytes.chunks(128) {
                for (i, &b) in slice.iter().enumerate() {
                    chunk[i * 2] = HEX[(b >> 4) as usize];
                    chunk[i * 2 + 1] = HEX[(b & 0x0F) as usize];
                }
                w.write_all(&chunk[..slice.len() * 2])?;
            }
            w.write_all(b">")
        }
        StringFormat::Literal => {
            w.write_all(b"(")?;
            let mut run_start = 0usize;
            for (i, &b) in bytes.iter().enumerate() {
                let esc: Option<&[u8]> = match b {
                    b'\\' => Some(b"\\\\"),
                    b'(' => Some(b"\\("),
                    b')' => Some(b"\\)"),
                    b'\r' => Some(b"\\r"),
                    b'\n' => Some(b"\\n"),
                    _ => None,
                };
                if let Some(rep) = esc {
                    if run_start < i {
                        w.write_all(&bytes[run_start..i])?;
                    }
                    w.write_all(rep)?;
                    run_start = i + 1;
                }
            }
            if run_start < bytes.len() {
                w.write_all(&bytes[run_start..])?;
            }
            w.write_all(b")")
        }
    }
}

fn write_dictionary<W: Write>(
    w: &mut W,
    dict: &Dictionary,
    remap: &HashMap<ObjectId, u32>,
    num_buf: &mut String,
) -> io::Result<()> {
    w.write_all(b"<<")?;
    for (k, v) in dict.iter() {
        write_name(w, k)?;
        if needs_separator_before(v) {
            w.write_all(b" ")?;
        }
        write_object(w, v, remap, num_buf)?;
    }
    w.write_all(b">>")
}

fn write_stream<W: Write>(
    w: &mut W,
    dict: &Dictionary,
    content: &[u8],
    remap: &HashMap<ObjectId, u32>,
    num_buf: &mut String,
) -> io::Result<()> {
    w.write_all(b"<<")?;
    for (k, v) in dict.iter() {
        if k == b"Length" {
            continue;
        }
        write_name(w, k)?;
        if needs_separator_before(v) {
            w.write_all(b" ")?;
        }
        write_object(w, v, remap, num_buf)?;
    }
    write!(w, "/Length {}>>\nstream\n", content.len())?;
    w.write_all(content)?;
    w.write_all(b"\nendstream")
}

fn write_object<W: Write>(
    w: &mut W,
    obj: &Object,
    remap: &HashMap<ObjectId, u32>,
    num_buf: &mut String,
) -> io::Result<()> {
    use std::fmt::Write as _;
    match obj {
        Object::Null => w.write_all(b"null"),
        Object::Boolean(true) => w.write_all(b"true"),
        Object::Boolean(false) => w.write_all(b"false"),
        Object::Integer(i) => {
            num_buf.clear();
            let _ = write!(num_buf, "{i}");
            w.write_all(num_buf.as_bytes())
        }
        Object::Real(f) => {
            if !f.is_finite() || *f == 0.0 {
                w.write_all(b"0")
            } else {
                num_buf.clear();
                let _ = write!(num_buf, "{f}");
                w.write_all(num_buf.as_bytes())
            }
        }
        Object::Name(bytes) => write_name(w, bytes),
        Object::String(bytes, fmt) => write_string(w, bytes, *fmt),
        Object::Array(items) => {
            w.write_all(b"[")?;
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 && needs_separator_before(item) {
                    w.write_all(b" ")?;
                }
                write_object(w, item, remap, num_buf)?;
            }
            w.write_all(b"]")
        }
        Object::Dictionary(dict) => write_dictionary(w, dict, remap, num_buf),
        Object::Stream(stream) => write_stream(w, &stream.dict, &stream.content, remap, num_buf),
        Object::Reference(old_id) => {
            if let Some(&new_num) = remap.get(old_id) {
                num_buf.clear();
                let _ = write!(num_buf, "{new_num} 0 R");
                w.write_all(num_buf.as_bytes())
            } else {
                w.write_all(b"null")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    #[test]
    fn overlay_writer_borrows_base_streams_and_prunes_unreachable_objects() {
        let mut base = Document::with_version("1.5");
        let kept_img = base.add_object(Stream::new(
            dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 1, "Height" => 1 },
            vec![0xAB, 0xCD, 0xEF],
        ));
        let _orphan_img = base.add_object(Stream::new(
            dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 100, "Height" => 100 },
            vec![0xFF; 8192],
        ));
        let content_id = base.add_object(Stream::new(Dictionary::new(), b"q /Im1 Do Q\n".to_vec()));
        let pages_id = base.new_object_id();
        let page_id = base.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => Object::Reference(pages_id),
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 300.into()],
            "Resources" => dictionary! { "XObject" => dictionary! { "Im1" => Object::Reference(kept_img) } },
            "Contents" => Object::Reference(content_id),
        });
        base.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = base.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
        });
        base.trailer.set("Root", Object::Reference(catalog_id));

        let overlay = PdfOverlay::new(&base);
        let mut out = Vec::new();
        overlay
            .write_to(&base.trailer, &base.version, &mut out)
            .unwrap();

        // Output must parse cleanly with lopdf and must NOT include the 8 KiB orphan stream.
        assert!(
            out.len() < 2048,
            "orphan stream should be pruned, got {} bytes",
            out.len()
        );
        let reparsed = Document::load_mem(&out).expect("reparsed PDF");
        assert_eq!(reparsed.get_pages().len(), 1);
    }

    #[test]
    fn literal_string_escaping_handles_parens_backslashes_and_newlines_linearly() {
        let mut out = Vec::new();
        write_string(
            &mut out,
            b"Hello (world) \\ \r\n end",
            StringFormat::Literal,
        )
        .unwrap();
        assert_eq!(out, b"(Hello \\(world\\) \\\\ \\r\\n end)");
    }

    #[test]
    fn xref_switches_from_classic_table_to_pdf15_stream_across_ten_digit_boundary() {
        let mut base = Document::with_version("1.4");
        let pages_id = base.new_object_id();
        let page_id = base.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => Object::Reference(pages_id),
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 300.into()],
        });
        base.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = base.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
        });
        base.trailer.set("Root", Object::Reference(catalog_id));
        base.trailer.set(
            "ID",
            Object::Array(vec![
                Object::String(b"01234567".to_vec(), StringFormat::Hexadecimal),
                Object::String(b"89abcdef".to_vec(), StringFormat::Hexadecimal),
            ]),
        );

        let overlay = PdfOverlay::new(&base);

        // Below 10-digit threshold -> classic xref table, keeps declared PDF 1.4.
        let mut classic = Vec::new();
        overlay
            .write_to_with_base_offset(&base.trailer, &base.version, &mut classic, 0)
            .unwrap();
        let classic_str = String::from_utf8_lossy(&classic);
        assert!(classic_str.starts_with("%PDF-1.4\n"));
        assert!(classic_str.contains("\nxref\n0 4\n"));
        assert!(classic_str.contains("/Size 4"));
        assert!(classic_str.contains("/Root 1 0 R"));
        assert!(classic_str.contains("/ID["));

        // Past 10-digit threshold (9_999_999_999) -> PDF 1.5 XRef stream with 8-byte u64 offsets.
        let base_off: u64 = 10_000_000_000;
        let mut stream_out = Vec::new();
        overlay
            .write_to_with_base_offset(&base.trailer, &base.version, &mut stream_out, base_off)
            .unwrap();
        let stream_str = String::from_utf8_lossy(&stream_out);
        assert!(
            stream_str.starts_with("%PDF-1.5\n"),
            "PDF 1.5 XRef stream must declare at least %PDF-1.5"
        );
        assert!(stream_str.contains("4 0 obj\n<</Type/XRef/Size 5/W[1 8 2]/Filter/FlateDecode"));
        assert!(stream_str.contains("/Root 1 0 R"));
        assert!(stream_str.contains("/ID["));

        // Parse startxref and verify it matches the exact self-entry offset in the XRef stream.
        let startxref_marker = b"\nstartxref\n";
        let sx_pos = stream_out
            .windows(startxref_marker.len())
            .rposition(|w| w == startxref_marker)
            .expect("startxref marker");
        let after_sx = &stream_out[sx_pos + startxref_marker.len()..];
        let eof_pos = after_sx
            .iter()
            .position(|&b| b == b'\n')
            .expect("newline after startxref");
        let startxref: u64 = std::str::from_utf8(&after_sx[..eof_pos])
            .unwrap()
            .parse()
            .unwrap();
        assert!(startxref > 9_999_999_999);

        // Decompress the FlateDecode XRef stream and inspect all 5 x 11-byte entries.
        let stream_marker = b">>\nstream\n";
        let s_pos = stream_out
            .windows(stream_marker.len())
            .rposition(|w| w == stream_marker)
            .expect("stream start");
        let end_marker = b"\nendstream\n";
        let e_pos = stream_out
            .windows(end_marker.len())
            .rposition(|w| w == end_marker)
            .expect("stream end");
        let compressed = &stream_out[s_pos + stream_marker.len()..e_pos];
        let mut dec = flate2::read::ZlibDecoder::new(compressed);
        let mut raw = Vec::new();
        std::io::Read::read_to_end(&mut dec, &mut raw).expect("decompress xref stream");
        assert_eq!(raw.len(), 5 * 11, "5 entries x 11 bytes (/W [1 8 2])");
        // Entry 0: free head (type 0, off 0, gen 65535).
        assert_eq!(raw[0], 0);
        assert_eq!(u16::from_be_bytes([raw[9], raw[10]]), 65535);
        // Entry 4: XRef stream self-entry must equal startxref.
        let self_entry = &raw[4 * 11..5 * 11];
        assert_eq!(self_entry[0], 1);
        let self_off = u64::from_be_bytes(self_entry[1..9].try_into().unwrap());
        assert_eq!(self_off, startxref);
        assert_eq!(u16::from_be_bytes([self_entry[9], self_entry[10]]), 0);
    }
}

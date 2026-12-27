use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};

use crate::error::SessionError;
use crate::importer::postprocess::{collapse_ws, normalize_heading_compare};
use crate::model::{
    AddedPagePosition, AssetId, Block, Caption, ImageSpec, LiteraryNode, NodeId, NodeKind, Project,
    Work, image_source_caption,
};
use crate::policy::MAX_REPLACE_REVIEW_ROWS;
use crate::sha256::{sha256_bytes, sha256_hex};

use super::{
    AssetHashCaches, Bijection, ReplaceManuscriptStageReport, ReplaceMatchDecision,
    ReplaceMatchEvidence, ReplaceMatchReviewKind, ReplaceMatchReviewRow, block_prose_text,
    max_tree_node_id, push_capped, push_capped_limit, row_digest8, truncate_snippet,
};

const MAX_FINGERPRINT_CHARS: usize = 240;
const REVIEW_SNIPPET_CHARS: usize = 80;
/// Below this [`shared_prose_share`], a chapter matched by title alone counts as rewritten. 0.5
/// sits between the corpus maximum for unrelated chapters (0.27) and the minimum for edited
/// ones (0.72), and a rewritten chapter that keeps only a shared footer stays below it.
const MIN_SHARED_PROSE_FOR_TITLE_MATCH: f64 = 0.5;
/// Minimum non-boilerplate unique prose tokens required to auto-match a stateful chapter on a
/// shared title after repeated book footers/headers are removed.
const MIN_UNIQUE_PROSE_TOKENS_FOR_TITLE_MATCH: usize = 4;
/// Minimum trailing token run length considered a repeated cross-chapter footer suffix.
const REPEATED_SUFFIX_MIN_TOKENS: usize = 6;
/// Length above which a single whitespace-free token falls back to character-level tokens.
const LONG_UNSPACED_TOKEN_CHARS: usize = 24;

/// Matched old/new `NodeId` sets after monotonic ID rewriting (every matched node keeps `old_id`).
pub(crate) struct NodeMap {
    pub(crate) matched_leaves: HashSet<NodeId>,
    pub(crate) matched_containers: HashSet<NodeId>,
    /// Matched leaves paired only via an explicit `PositionalOnly` review `Keep`.
    pub(crate) positional_review_kept: HashSet<NodeId>,
    /// Unmatched monotonic positional leaf candidates (`old_leaf_id -> final_new_leaf_id`),
    /// used only to keep multi-volume boundaries stable when a boundary chapter is `Drop`ped.
    pub(crate) positional_boundary_anchors: HashMap<NodeId, NodeId>,
    /// Old nodes left out of print that the incoming file does not carry, in old reading order:
    /// leaves, and whole containers whose every leaf is such a leaf (the export drops a container
    /// with nothing printed in it). They stay in the book, still left out, so their leaves count
    /// as matched leaves and those containers as matched containers.
    pub(crate) kept_left_out: Vec<NodeId>,
    /// Matched containers whose own prose was left out of print: the default export writes them
    /// without it, around their printed chapters, so the prose goes back into them, still left
    /// out, and counts as a matched leaf.
    pub(crate) kept_prose: Vec<NodeId>,
}

type AncestorEntry = (usize, NodeId, NodeKind, String);

struct ContainerIndex<'a> {
    containers: Vec<(&'a LiteraryNode, usize)>,
    leaf_ancestors: HashMap<NodeId, Vec<AncestorEntry>>,
}

fn index_containers(nodes: &[LiteraryNode]) -> ContainerIndex<'_> {
    fn walk<'a>(
        nodes: &'a [LiteraryNode],
        depth: usize,
        trail: &mut Vec<AncestorEntry>,
        idx: &mut ContainerIndex<'a>,
    ) {
        for node in nodes {
            if node.children.is_empty() {
                idx.leaf_ancestors.insert(node.id, trail.clone());
            } else {
                if !node.blocks.is_empty() {
                    idx.leaf_ancestors.insert(node.id, trail.clone());
                }
                let ci = idx.containers.len();
                idx.containers.push((node, depth));
                trail.push((
                    ci,
                    node.id,
                    node.kind,
                    normalize_heading_compare(&node.title),
                ));
                walk(&node.children, depth + 1, trail, idx);
                trail.pop();
            }
        }
    }
    let mut idx = ContainerIndex {
        containers: Vec::new(),
        leaf_ancestors: HashMap::new(),
    };
    walk(nodes, 0, &mut Vec::new(), &mut idx);
    idx
}

fn non_empty_title(node: &LiteraryNode) -> Option<String> {
    let norm = normalize_heading_compare(&node.title);
    (!norm.is_empty()).then_some(norm)
}

/// The prose of each block, without picture captions: a picture's own caption, and the short
/// paragraph under a picture that print shows as its caption. Quire's own export writes a caption
/// set in Quire into the file in their place, so caption text differs between a book and its own
/// export; the prose around the pictures does not. Fingerprints read this, one block at a time
/// from either end, so they stop once they have what they need.
fn prose_without_captions(blocks: &[Block]) -> impl DoubleEndedIterator<Item = String> + '_ {
    (0..blocks.len()).map(move |i| match &blocks[i] {
        Block::Image { .. } => String::new(),
        Block::Paragraph { .. }
            if i > 0
                && matches!(
                    image_source_caption(blocks, i - 1),
                    Some(Caption::Paired(_))
                ) =>
        {
            String::new()
        }
        Block::BlockQuote(inner) => prose_without_captions(inner)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        other => block_prose_text(other),
    })
}

/// The opening text of a leaf, up to `max_chars`. Fingerprints leave captions out; review rows
/// keep them, so two plates under review still show what they are.
fn node_opening_text(node: &LiteraryNode, max_chars: usize, captions: bool) -> String {
    let pieces: Box<dyn Iterator<Item = String>> = if captions {
        Box::new(node.blocks.iter().map(block_prose_text))
    } else {
        Box::new(prose_without_captions(&node.blocks))
    };
    let mut out = String::new();
    for piece in pieces {
        let piece = collapse_ws(&piece);
        if piece.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(
            piece
                .chars()
                .take(max_chars.saturating_sub(out.chars().count())),
        );
        if out.chars().count() >= max_chars {
            break;
        }
    }
    out
}

fn node_closing_text(node: &LiteraryNode, max_chars: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut total = 0usize;
    for piece in prose_without_captions(&node.blocks).rev() {
        let piece = collapse_ws(&piece);
        if piece.is_empty() {
            continue;
        }
        let sep = usize::from(!parts.is_empty());
        if total + sep >= max_chars {
            break;
        }
        let need = max_chars - total - sep;
        let len = piece.chars().count();
        if len <= need {
            total += len + sep;
            parts.push(piece);
        } else {
            parts.push(piece.chars().skip(len - need).collect());
            break;
        }
    }
    parts.reverse();
    parts.join(" ")
}

fn img_hex_digest(
    work: &Work,
    aid: &AssetId,
    cache: &mut HashMap<AssetId, String>,
) -> Option<String> {
    if let Some(d) = cache.get(aid) {
        return Some(d.clone());
    }
    let d = sha256_hex(&work.assets.get(aid)?.bytes);
    cache.insert(aid.clone(), d.clone());
    Some(d)
}

/// The digest of a picture as its manuscript carries it. A picture replaced in Quire keeps the
/// digest of the bytes it replaced, so a picture-only leaf still matches its own source. The
/// result stays out of `cache`, which the asset plan shares for current bytes.
fn source_img_digest(
    work: &Work,
    aid: &AssetId,
    cache: &mut HashMap<AssetId, String>,
) -> Option<String> {
    let source = work
        .replaced_asset_source_hashes
        .get(aid)
        .filter(|_| work.replaced_asset_ids.contains(aid))
        .map(|h| h.trim().to_ascii_lowercase())
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    source.or_else(|| img_hex_digest(work, aid, cache))
}

/// Whether a leaf holds pictures and no prose besides their captions, counting the short
/// paragraph under a picture that print shows as its caption. Such a leaf is known by its picture
/// bytes alone (`DA-13` identity evidence): Quire's own export writes a caption set in Quire into
/// the file in place of that paragraph, so the incoming copy's caption text differs.
fn is_picture_only(blocks: &[Block]) -> bool {
    fn has_picture(blocks: &[Block]) -> bool {
        blocks.iter().any(|b| match b {
            Block::Image { .. } => true,
            Block::BlockQuote(inner) => has_picture(inner),
            _ => false,
        })
    }
    has_picture(blocks) && prose_without_captions(blocks).all(|p| collapse_ws(&p).is_empty())
}

/// Opening prose digest, or the picture byte digests of a picture-only leaf.
fn opening_content_fingerprint(
    node: &LiteraryNode,
    work: &Work,
    cache: &mut HashMap<AssetId, String>,
) -> Option<[u8; 32]> {
    fn push_imgs(
        blocks: &[Block],
        work: &Work,
        cache: &mut HashMap<AssetId, String>,
        buf: &mut Vec<u8>,
    ) {
        for b in blocks {
            match b {
                Block::Image { asset_id, .. } => {
                    if let Some(d) = source_img_digest(work, asset_id, cache) {
                        buf.extend_from_slice(d.as_bytes());
                    }
                }
                Block::BlockQuote(inner) => push_imgs(inner, work, cache, buf),
                _ => {}
            }
        }
    }
    if !is_picture_only(&node.blocks) {
        let text = node_opening_text(node, MAX_FINGERPRINT_CHARS, false);
        if !text.is_empty() {
            let mut buf = vec![b'P'];
            buf.extend_from_slice(text.to_lowercase().as_bytes());
            return Some(sha256_bytes(&buf));
        }
    }
    let mut buf = vec![b'I'];
    push_imgs(&node.blocks, work, cache, &mut buf);
    (buf.len() > 1).then(|| sha256_bytes(&buf))
}

fn picture_ids<'a>(blocks: &'a [Block], out: &mut Vec<&'a AssetId>) {
    for b in blocks {
        match b {
            Block::Image { asset_id, .. } => out.push(asset_id),
            Block::BlockQuote(inner) => picture_ids(inner, out),
            _ => {}
        }
    }
}

/// Pairs still-unmatched picture-only leaves that show the same pixels: the Word export writes
/// WebP pictures as PNG, so their bytes, and the opening digest of such a leaf, change. Only a
/// leaf with a WebP picture on the old side and one with a PNG picture on the new side decode,
/// and a pair needs a digest found once on each side.
fn pair_picture_only_by_pixels(
    bij: &mut Bijection,
    (old_leaves, old_work): (&[&LiteraryNode], &Work),
    (new_leaves, new_work): (&[&LiteraryNode], &Work),
) {
    fn candidates(
        leaves: &[&LiteraryNode],
        work: &Work,
        mime: &str,
        matched: impl Fn(usize) -> bool,
    ) -> Vec<usize> {
        (0..leaves.len())
            .filter(|&i| !matched(i) && is_picture_only(&leaves[i].blocks))
            .filter(|&i| {
                let mut ids = Vec::new();
                picture_ids(&leaves[i].blocks, &mut ids);
                ids.iter().any(|id| {
                    work.assets
                        .get(id)
                        .is_some_and(|a| a.mime.eq_ignore_ascii_case(mime))
                })
            })
            .collect()
    }
    fn digests(leaves: &[&LiteraryNode], work: &Work, picked: &[usize]) -> Vec<Option<[u8; 32]>> {
        let mut out = vec![None; leaves.len()];
        for &i in picked {
            let mut ids = Vec::new();
            picture_ids(&leaves[i].blocks, &mut ids);
            let mut buf = vec![b'X'];
            for id in ids {
                let Some(asset) = work.assets.get(id) else {
                    continue;
                };
                let raster = ["image/webp", "image/png"]
                    .iter()
                    .any(|m| asset.mime.eq_ignore_ascii_case(m));
                match raster
                    .then(|| super::assets::pixels_digest(asset))
                    .flatten()
                {
                    Some(d) => buf.extend_from_slice(&d),
                    None => buf.extend_from_slice(&sha256_bytes(&asset.bytes)),
                }
            }
            out[i] = Some(sha256_bytes(&buf));
        }
        out
    }
    let old_c = candidates(old_leaves, old_work, "image/webp", |i| {
        bij.is_old_matched(i)
    });
    if old_c.is_empty() {
        return;
    }
    let new_c = candidates(new_leaves, new_work, "image/png", |i| bij.is_new_matched(i));
    if new_c.is_empty() {
        return;
    }
    let old_d = digests(old_leaves, old_work, &old_c);
    let new_d = digests(new_leaves, new_work, &new_c);
    bij.pair_unique(&old_d, &new_d, |d| *d);
}

/// Closing prose digest so opening-sentence edits still corroborate renumbered chapters. A
/// picture-only leaf has none, because its only text is captions.
fn closing_content_fingerprint(node: &LiteraryNode) -> Option<[u8; 32]> {
    if is_picture_only(&node.blocks) {
        return None;
    }
    let text = node_closing_text(node, MAX_FINGERPRINT_CHARS);
    if text.is_empty() {
        return None;
    }
    let mut buf = vec![b'C'];
    buf.extend_from_slice(text.to_lowercase().as_bytes());
    Some(sha256_bytes(&buf))
}

/// Whether `ch` belongs to a script that writes running prose without spaces between words
/// (CJK, kana, Hangul, Thai, Lao, Tibetan, Myanmar, Khmer).
fn is_unspaced_script(ch: char) -> bool {
    ch >= '\u{2E80}'
        || ('\u{0E00}'..='\u{0EFF}').contains(&ch)
        || ('\u{0F00}'..='\u{0FFF}').contains(&ch)
        || ('\u{1000}'..='\u{109F}').contains(&ch)
        || ('\u{1780}'..='\u{17FF}').contains(&ch)
}

fn push_word_tokens(word: String, tokens: &mut Vec<String>) {
    if word.is_empty() {
        return;
    }
    if word.chars().count() >= LONG_UNSPACED_TOKEN_CHARS {
        for ch in word.chars() {
            tokens.push(ch.to_string());
        }
    } else {
        tokens.push(word);
    }
}

fn append_text_tokens(text: &str, tokens: &mut Vec<String>) {
    let mut word = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() && !is_unspaced_script(ch) {
            word.extend(ch.to_lowercase());
            continue;
        }
        if !word.is_empty() {
            push_word_tokens(std::mem::take(&mut word), tokens);
        }
        if ch.is_alphanumeric() {
            tokens.push(ch.to_string());
        }
    }
    if !word.is_empty() {
        push_word_tokens(word, tokens);
    }
}

fn normalized_block_digest(block: &Block) -> Option<[u8; 32]> {
    let norm = normalize_heading_compare(&block_prose_text(block));
    (!norm.is_empty()).then(|| sha256_bytes(norm.as_bytes()))
}

struct SharedBoilerplate {
    repeated_blocks: HashSet<[u8; 32]>,
    repeated_suffixes: HashSet<[u8; 32]>,
}

fn suffix_digest(tokens: &[String]) -> Option<[u8; 32]> {
    if tokens.len() < REPEATED_SUFFIX_MIN_TOKENS {
        return None;
    }
    let tail = &tokens[tokens.len() - REPEATED_SUFFIX_MIN_TOKENS..];
    let mut buf = Vec::new();
    for t in tail {
        buf.extend_from_slice(&(t.len() as u32).to_le_bytes());
        buf.extend_from_slice(t.as_bytes());
    }
    Some(sha256_bytes(&buf))
}

fn build_shared_boilerplate(
    old_leaves: &[&LiteraryNode],
    new_leaves: &[&LiteraryNode],
) -> SharedBoilerplate {
    let mut repeated_blocks = HashSet::new();
    let mut repeated_suffixes = HashSet::new();
    for side in [old_leaves, new_leaves] {
        if side.len() < 2 {
            continue;
        }
        let mut block_counts: HashMap<[u8; 32], usize> = HashMap::new();
        let mut suffix_counts: HashMap<[u8; 32], usize> = HashMap::new();
        for leaf in side {
            let mut seen_in_leaf = HashSet::new();
            for block in &leaf.blocks {
                if let Some(d) = normalized_block_digest(block)
                    && seen_in_leaf.insert(d)
                {
                    *block_counts.entry(d).or_default() += 1;
                }
            }
            let mut last_tokens = Vec::new();
            if let Some(last_block) = leaf
                .blocks
                .iter()
                .rev()
                .find(|b| !block_prose_text(b).trim().is_empty())
            {
                append_text_tokens(&block_prose_text(last_block), &mut last_tokens);
                if let Some(sd) = suffix_digest(&last_tokens) {
                    *suffix_counts.entry(sd).or_default() += 1;
                }
            }
        }
        for (d, count) in block_counts {
            if count >= 2 {
                repeated_blocks.insert(d);
            }
        }
        for (sd, count) in suffix_counts {
            if count >= 2 {
                repeated_suffixes.insert(sd);
            }
        }
    }
    SharedBoilerplate {
        repeated_blocks,
        repeated_suffixes,
    }
}

/// Lowercased word tokens of a leaf's non-boilerplate prose. Letters in scripts that do not
/// separate words with spaces (CJK, kana, Hangul, Thai, Lao, Tibetan, Myanmar, Khmer) are one
/// token each, and very long whitespace-free runs fall back to character tokens.
fn prose_tokens_filtered(
    node: &LiteraryNode,
    repeated_blocks: &HashSet<[u8; 32]>,
) -> (Vec<String>, bool, bool) {
    let mut tokens = Vec::new();
    let mut had_any_prose = false;
    let mut stripped_boilerplate = false;
    for block in &node.blocks {
        let Some(digest) = normalized_block_digest(block) else {
            continue;
        };
        had_any_prose = true;
        if repeated_blocks.contains(&digest) {
            stripped_boilerplate = true;
            continue;
        }
        append_text_tokens(&block_prose_text(block), &mut tokens);
    }
    (tokens, had_any_prose, stripped_boilerplate)
}

/// Dice coefficient over two leaves' word-bigram multisets (unigrams when either side has a
/// single token), after stripping book-wide repeated footer/header blocks and repeated inline
/// footer suffixes so a long shared footer cannot mask a rewritten short chapter.
fn shared_prose_share(
    old: &LiteraryNode,
    new: &LiteraryNode,
    boilerplate: &SharedBoilerplate,
) -> f64 {
    let (mut old_tokens, old_had_prose, old_stripped) =
        prose_tokens_filtered(old, &boilerplate.repeated_blocks);
    let (mut new_tokens, new_had_prose, new_stripped) =
        prose_tokens_filtered(new, &boilerplate.repeated_blocks);
    let mut stripped_any = old_stripped || new_stripped;

    // Also strip a shared trailing inline footer when the same trailing run ends multiple chapters.
    if suffix_digest(&old_tokens).is_some_and(|sd| {
        boilerplate.repeated_suffixes.contains(&sd) && suffix_digest(&new_tokens) == Some(sd)
    }) {
        let common_tail = old_tokens
            .iter()
            .rev()
            .zip(new_tokens.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        if common_tail >= REPEATED_SUFFIX_MIN_TOKENS {
            old_tokens.truncate(old_tokens.len() - common_tail);
            new_tokens.truncate(new_tokens.len() - common_tail);
            stripped_any = true;
        }
    }

    if !old_had_prose && !new_had_prose {
        return 1.0;
    }
    if old_tokens.is_empty() || new_tokens.is_empty() {
        return 0.0;
    }
    if stripped_any
        && (old_tokens.len() < MIN_UNIQUE_PROSE_TOKENS_FOR_TITLE_MATCH
            || new_tokens.len() < MIN_UNIQUE_PROSE_TOKENS_FOR_TITLE_MATCH)
        && old_tokens != new_tokens
    {
        return 0.0;
    }

    let width = if old_tokens.len() < 2 || new_tokens.len() < 2 {
        1
    } else {
        2
    };
    fn grams(tokens: &[String], width: usize) -> Vec<Vec<&str>> {
        tokens
            .windows(width)
            .map(|w| w.iter().map(String::as_str).collect())
            .collect()
    }
    let (old_grams, new_grams) = (grams(&old_tokens, width), grams(&new_tokens, width));
    let total = old_grams.len() + new_grams.len();
    if total == 0 {
        return 1.0;
    }
    let mut remaining: HashMap<&[&str], usize> = HashMap::new();
    for g in &new_grams {
        *remaining.entry(g.as_slice()).or_default() += 1;
    }
    let shared = old_grams
        .iter()
        .filter(|g| {
            remaining.get_mut(g.as_slice()).is_some_and(|n| {
                *n > 0 && {
                    *n -= 1;
                    true
                }
            })
        })
        .count();
    (2 * shared) as f64 / total as f64
}

/// Asset-ID-invariant SHA-256 digest of a leaf's normalized title and full block sequence, leaving
/// out the captions of a picture-only leaf.
fn full_block_digest(
    node: &LiteraryNode,
    work: &Work,
    cache: &mut HashMap<AssetId, String>,
) -> [u8; 32] {
    fn walk(
        blocks: &[Block],
        with_captions: bool,
        work: &Work,
        cache: &mut HashMap<AssetId, String>,
        buf: &mut Vec<u8>,
    ) {
        for block in blocks {
            match block {
                Block::Image {
                    asset_id, caption, ..
                } => {
                    buf.push(b'I');
                    if let Some(d) = img_hex_digest(work, asset_id, cache) {
                        buf.extend_from_slice(d.as_bytes());
                    }
                    if let Some(cap) = caption.as_ref().filter(|_| with_captions) {
                        buf.push(0);
                        buf.extend_from_slice(normalize_heading_compare(cap).as_bytes());
                    }
                }
                Block::BlockQuote(inner) => {
                    buf.push(b'Q');
                    walk(inner, with_captions, work, cache, buf);
                }
                Block::SceneBreak => buf.push(b'S'),
                _ => {
                    buf.push(b'T');
                    let norm = normalize_heading_compare(&block_prose_text(block));
                    buf.extend_from_slice(&(norm.len() as u64).to_le_bytes());
                    buf.extend_from_slice(norm.as_bytes());
                }
            }
            buf.push(0xff);
        }
    }
    let mut buf = Vec::new();
    let title = normalize_heading_compare(&node.title);
    buf.extend_from_slice(&(title.len() as u64).to_le_bytes());
    buf.extend_from_slice(title.as_bytes());
    walk(
        &node.blocks,
        !is_picture_only(&node.blocks),
        work,
        cache,
        &mut buf,
    );
    sha256_bytes(&buf)
}

/// Old leaf `NodeId`s whose migration outcome changes between `Drop` and `Keep`.
fn leaves_with_migratable_state(
    project: &Project,
    old_work: &Work,
    old_idx: &ContainerIndex<'_>,
    preserve_nudges: bool,
) -> HashSet<NodeId> {
    let mut stateful = HashSet::new();
    let old_inc = project.included_leaf_set(old_work);
    let old_def: HashSet<NodeId> = old_work.default_book_node_ids().into_iter().collect();
    let mut bound_conts = HashSet::new();
    for vol in &project.volumes {
        for (&nid, ov) in &vol.layout.chapter_overrides {
            if ov.drop_cap_asset.is_some()
                || (preserve_nudges
                    && (ov.leading_delta_pt.abs() >= 1e-9 || ov.tracking_em.abs() >= 1e-9))
            {
                stateful.insert(nid);
            }
        }
        bound_conts.extend(vol.layout.divider_page_assets.keys().copied());
        bound_conts.extend(vol.layout.divider_page_framings.keys().copied());
        for page in &vol.layout.added_pages {
            if let AddedPagePosition::AfterDivider { node_id } = page.position {
                bound_conts.insert(node_id);
            }
        }
        if let Some(node_id) = vol.layout.page_number_start.node_id() {
            stateful.insert(node_id);
        }
    }
    // Uniquely titled bound containers match by title without needing descendant anchors, so
    // only descendants of untitled or duplicate-titled bound containers depend on leaf matching.
    let mut cont_title_counts: HashMap<String, usize> = HashMap::new();
    for (cont, _) in &old_idx.containers {
        let norm = normalize_heading_compare(&cont.title);
        if !norm.is_empty() {
            *cont_title_counts.entry(norm).or_default() += 1;
        }
    }
    let leaf_dependent_conts: HashSet<NodeId> = old_idx
        .containers
        .iter()
        .filter(|(cont, _)| {
            bound_conts.contains(&cont.id) && {
                let norm = normalize_heading_compare(&cont.title);
                norm.is_empty() || cont_title_counts.get(&norm).copied().unwrap_or(0) > 1
            }
        })
        .map(|(cont, _)| cont.id)
        .collect();
    for leaf in old_work.reading_order_nodes() {
        if old_inc.contains(&leaf.id) != old_def.contains(&leaf.id)
            || (!leaf_dependent_conts.is_empty()
                && old_idx.leaf_ancestors.get(&leaf.id).is_some_and(|anc| {
                    anc.iter()
                        .any(|(_, cid, _, _)| leaf_dependent_conts.contains(cid))
                }))
        {
            stateful.insert(leaf.id);
        }
    }
    for spec in project.image_overrides.values() {
        for key in spec.occurrence_caption_overrides.keys() {
            if let Some((nid, _)) = ImageSpec::parse_occurrence_key(key) {
                stateful.insert(nid);
            }
        }
    }
    stateful
}

/// 1-to-1 positional candidates inside monotonic gaps bounded by evidence-matched anchors.
fn monotonic_positional_candidates(
    bij: &Bijection,
    old_len: usize,
    new_len: usize,
) -> Vec<(usize, usize)> {
    let anchors: Vec<(usize, usize)> = bij.pairs().collect();
    if !anchors.windows(2).all(|w| w[0].1 < w[1].1) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let (mut po, mut pn) = (0usize, 0usize);
    for &(oi, ni) in anchors.iter().chain(std::iter::once(&(old_len, new_len))) {
        let gap = oi.saturating_sub(po);
        if gap > 0 && gap == ni.saturating_sub(pn) {
            out.extend(
                (0..gap)
                    .map(|k| (po + k, pn + k))
                    .filter(|&(o, n)| !bij.is_old_matched(o) && !bij.is_new_matched(n)),
            );
        }
        po = oi.saturating_add(1);
        pn = ni.saturating_add(1);
    }
    out
}

fn rewrite_tree_node_ids(
    nodes: &mut [LiteraryNode],
    raw_to_final: &mut HashMap<NodeId, NodeId>,
    used: &mut HashSet<NodeId>,
    alloc_next: &mut u32,
) -> Result<(), SessionError> {
    let bump = |next: &mut u32| -> Result<u32, SessionError> {
        let cur = *next;
        *next = cur
            .checked_add(1)
            .ok_or_else(|| SessionError::InvalidInput("node identifier space exhausted".into()))?;
        Ok(cur)
    };
    for node in nodes {
        let final_id = if let Some(&mapped) = raw_to_final.get(&node.id) {
            mapped
        } else {
            let mut fresh = NodeId(bump(alloc_next)?);
            while !used.insert(fresh) {
                fresh = NodeId(bump(alloc_next)?);
            }
            raw_to_final.insert(node.id, fresh);
            fresh
        };
        node.id = final_id;
        rewrite_tree_node_ids(&mut node.children, raw_to_final, used, alloc_next)?;
    }
    Ok(())
}

type LeafKey = (Option<String>, Option<[u8; 32]>, Option<[u8; 32]>);

fn leaf_keys(
    leaves: &[&LiteraryNode],
    work: &Work,
    cache: &mut HashMap<AssetId, String>,
) -> Vec<LeafKey> {
    leaves
        .iter()
        .map(|n| {
            (
                non_empty_title(n),
                opening_content_fingerprint(n, work, cache),
                closing_content_fingerprint(n),
            )
        })
        .collect()
}

fn cont_keys<'a>(
    cidx: &ContainerIndex<'_>,
    leaves: &'a [Vec<NodeId>],
) -> Vec<(Option<String>, u8, &'a [NodeId])> {
    cidx.containers
        .iter()
        .zip(leaves)
        .map(|((n, _), ls)| (non_empty_title(n), n.kind as u8, ls.as_slice()))
        .collect()
}

fn globally_unique_digests(
    keys: &[LeafKey],
    pick: fn(&LeafKey) -> Option<[u8; 32]>,
) -> HashSet<[u8; 32]> {
    let mut counts: HashMap<[u8; 32], usize> = HashMap::new();
    for k in keys {
        if let Some(d) = pick(k) {
            *counts.entry(d).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .filter(|&(_, c)| c == 1)
        .map(|(d, _)| d)
        .collect()
}

fn has_renumbered_titles(
    bij: &Bijection,
    old_titles: &[Option<&str>],
    new_titles: &[Option<&str>],
) -> bool {
    let old_set: HashSet<&str> = old_titles.iter().flatten().copied().collect();
    let new_set: HashSet<&str> = new_titles.iter().flatten().copied().collect();
    bij.pairs().any(|(oi, ni)| {
        matches!(
            (old_titles[oi], new_titles[ni]),
            (Some(ot), Some(nt)) if ot != nt && (new_set.contains(ot) || old_set.contains(nt))
        )
    })
}

pub(crate) fn plan_nodes(
    project: &Project,
    old_work: &Work,
    old_resolved: &HashMap<NodeId, String>,
    incoming: &mut Work,
    hashes: &mut AssetHashCaches,
    report: &mut ReplaceManuscriptStageReport,
) -> Result<NodeMap, SessionError> {
    let old_leaves = old_work.reading_order_nodes();
    let old_cidx = index_containers(&old_work.tree);
    let stateful =
        leaves_with_migratable_state(project, old_work, &old_cidx, report.options.preserve_nudges);
    let label = |res: &HashMap<NodeId, String>, n: &LiteraryNode| {
        res.get(&n.id).cloned().unwrap_or_else(|| n.title.clone())
    };

    let (
        mut raw_to_final,
        matched_leaves,
        matched_containers,
        positional_review_kept,
        raw_pos_cands,
        kept_left_out,
        kept_prose,
    ) = {
        let new_leaves = incoming.reading_order_nodes();
        let new_resolved = super::incoming_titles(project, incoming);
        report.before_chapters = old_leaves.len();
        report.after_chapters = new_leaves.len();

        let old_k = leaf_keys(&old_leaves, old_work, &mut hashes.old);
        let new_k = leaf_keys(&new_leaves, incoming, &mut hashes.new);

        // Leaf evidence ladder: globally unique (title, opening) -> globally unique (title,
        // closing) -> globally unique opening -> globally unique closing (skipping shared
        // boilerplate across chapters) -> unique title (guarded against heading renumbering, and
        // against rewritten prose when the old chapter carries user state) -> exact full-block
        // match for identical duplicates. Ambiguous buckets, rewritten title-only pairs, and
        // positional gaps never apply silently.
        let mut leaf_bij = Bijection::new(old_leaves.len(), new_leaves.len());
        let unique_open: HashSet<[u8; 32]> = globally_unique_digests(&old_k, |k| k.1)
            .intersection(&globally_unique_digests(&new_k, |k| k.1))
            .copied()
            .collect();
        let unique_close: HashSet<[u8; 32]> = globally_unique_digests(&old_k, |k| k.2)
            .intersection(&globally_unique_digests(&new_k, |k| k.2))
            .copied()
            .collect();
        leaf_bij.pair_unique(&old_k, &new_k, |k| {
            k.0.as_deref().zip(k.1.filter(|d| unique_open.contains(d)))
        });
        leaf_bij.pair_unique(&old_k, &new_k, |k| {
            k.0.as_deref().zip(k.2.filter(|d| unique_close.contains(d)))
        });
        leaf_bij.pair_unique(&old_k, &new_k, |k| k.1.filter(|d| unique_open.contains(d)));
        leaf_bij.pair_unique(&old_k, &new_k, |k| k.2.filter(|d| unique_close.contains(d)));
        pair_picture_only_by_pixels(
            &mut leaf_bij,
            (&old_leaves, old_work),
            (&new_leaves, incoming),
        );

        let old_leaf_titles: Vec<Option<&str>> = old_k.iter().map(|k| k.0.as_deref()).collect();
        let new_leaf_titles: Vec<Option<&str>> = new_k.iter().map(|k| k.0.as_deref()).collect();
        let renumbered_headings =
            has_renumbered_titles(&leaf_bij, &old_leaf_titles, &new_leaf_titles);
        let is_st = |oi: usize| stateful.contains(&old_leaves[oi].id);
        let mut title_contradicted: Vec<(usize, usize)> = Vec::new();
        // A unique title alone carries user state only onto prose that is mostly the same; a
        // rewritten chapter under an unchanged title goes to review instead (`DA-13`).
        let mut title_only_rewritten: Vec<(usize, usize)> = Vec::new();
        let mut boilerplate: Option<SharedBoilerplate> = None;
        leaf_bij.pair_by_key(
            &old_k,
            &new_k,
            None,
            true,
            &|k| k.0.as_deref(),
            &mut |oi, ni| {
                let corroborated = old_k[oi]
                    .1
                    .is_some_and(|d| unique_open.contains(&d) && new_k[ni].1 == Some(d))
                    || old_k[oi]
                        .2
                        .is_some_and(|d| unique_close.contains(&d) && new_k[ni].2 == Some(d));
                if corroborated {
                    true
                } else if renumbered_headings {
                    title_contradicted.push((oi, ni));
                    false
                } else if is_st(oi) {
                    let bp = boilerplate
                        .get_or_insert_with(|| build_shared_boilerplate(&old_leaves, &new_leaves));
                    if shared_prose_share(old_leaves[oi], new_leaves[ni], bp)
                        < MIN_SHARED_PROSE_FOR_TITLE_MATCH
                    {
                        title_only_rewritten.push((oi, ni));
                        false
                    } else {
                        true
                    }
                } else {
                    true
                }
            },
        );
        if (0..old_leaves.len()).any(|i| !leaf_bij.is_old_matched(i))
            && (0..new_leaves.len()).any(|i| !leaf_bij.is_new_matched(i))
        {
            let old_full: Vec<Option<[u8; 32]>> = old_leaves
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    (!leaf_bij.is_old_matched(i))
                        .then(|| full_block_digest(n, old_work, &mut hashes.old))
                })
                .collect();
            let new_full: Vec<Option<[u8; 32]>> = new_leaves
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    (!leaf_bij.is_new_matched(i))
                        .then(|| full_block_digest(n, incoming, &mut hashes.new))
                })
                .collect();
            leaf_bij.pair_unique(&old_full, &new_full, |d| *d);
            leaf_bij.pair_equal_cardinality(&old_full, &new_full, |d| *d);
        }

        let mut positional_review_kept = HashSet::new();
        let emit_leaf_review =
            |oi: usize,
             ni: usize,
             evidence: ReplaceMatchEvidence,
             leaf_bij: &mut Bijection,
             positional_review_kept: &mut HashSet<NodeId>,
             report: &mut ReplaceManuscriptStageReport| {
                let (old_leaf, new_leaf) = (old_leaves[oi], new_leaves[ni]);
                let (old_label, new_label) = (
                    label(old_resolved, old_leaf),
                    label(&new_resolved, new_leaf),
                );
                let old_snip = node_opening_text(old_leaf, REVIEW_SNIPPET_CHARS + 8, true);
                let new_snip = node_opening_text(new_leaf, REVIEW_SNIPPET_CHARS + 8, true);
                let tag = row_digest8(&[&old_label, &new_label, &old_snip, &new_snip]);
                let row_id = format!("chapter:{}->{ni}:{tag}", old_leaf.id.0);
                // Rows past MAX_REPLACE_REVIEW_ROWS are omitted from the report and stay Drop.
                let decision = if report.review_rows.len() < MAX_REPLACE_REVIEW_ROWS {
                    report
                        .options
                        .match_overrides
                        .get(&row_id)
                        .copied()
                        .unwrap_or(ReplaceMatchDecision::Drop)
                } else {
                    ReplaceMatchDecision::Drop
                };
                push_capped_limit(
                    &mut report.review_rows,
                    &mut report.review_rows_omitted,
                    MAX_REPLACE_REVIEW_ROWS,
                    ReplaceMatchReviewRow {
                        row_id,
                        kind: ReplaceMatchReviewKind::ChapterOverride,
                        old_label,
                        candidate_new_label: new_label,
                        old_context: truncate_snippet(&old_snip, REVIEW_SNIPPET_CHARS),
                        candidate_new_context: truncate_snippet(&new_snip, REVIEW_SNIPPET_CHARS),
                        evidence,
                        decision,
                    },
                );
                if decision == ReplaceMatchDecision::Keep
                    && leaf_bij.pair(oi, ni)
                    && evidence == ReplaceMatchEvidence::PositionalOnly
                {
                    positional_review_kept.insert(old_leaf.id);
                    report.matched_by_position_fallback += 1;
                }
            };

        let (mut reviewed_old, mut reviewed_new) = (HashSet::new(), HashSet::new());
        for &(oi, ni) in &title_only_rewritten {
            if !leaf_bij.is_old_matched(oi)
                && !leaf_bij.is_new_matched(ni)
                && reviewed_old.insert(oi)
                && reviewed_new.insert(ni)
            {
                emit_leaf_review(
                    oi,
                    ni,
                    ReplaceMatchEvidence::TitleOnly,
                    &mut leaf_bij,
                    &mut positional_review_kept,
                    report,
                );
            }
        }
        let mut amb: Vec<(usize, usize)> = title_contradicted
            .iter()
            .copied()
            .filter(|&(oi, ni)| {
                is_st(oi) && !leaf_bij.is_old_matched(oi) && !leaf_bij.is_new_matched(ni)
            })
            .collect();
        amb.extend(leaf_bij.ambiguous_candidates(&old_k, &new_k, |k| k.0.as_deref(), is_st));
        amb.extend(leaf_bij.ambiguous_candidates(
            &old_k,
            &new_k,
            |k| k.0.is_none().then_some(k.1).flatten(),
            is_st,
        ));
        for (oi, ni) in amb {
            if reviewed_old.insert(oi) && reviewed_new.insert(ni) {
                emit_leaf_review(
                    oi,
                    ni,
                    ReplaceMatchEvidence::AmbiguousCandidate,
                    &mut leaf_bij,
                    &mut positional_review_kept,
                    report,
                );
            }
        }

        let pos_cands =
            monotonic_positional_candidates(&leaf_bij, old_leaves.len(), new_leaves.len());
        let mut anchor_pairs: Vec<(usize, usize)> = pos_cands.clone();
        let mut anchor_old: HashSet<usize> = pos_cands.iter().map(|&(oi, _)| oi).collect();
        let mut anchor_new: HashSet<usize> = pos_cands.iter().map(|&(_, ni)| ni).collect();
        let mut raw_pos_cands: Vec<(NodeId, NodeId)> = pos_cands
            .iter()
            .map(|&(oi, ni)| (new_leaves[ni].id, old_leaves[oi].id))
            .collect();
        for (oi, ni) in pos_cands {
            if is_st(oi) && !reviewed_old.contains(&oi) && !reviewed_new.contains(&ni) {
                emit_leaf_review(
                    oi,
                    ni,
                    ReplaceMatchEvidence::PositionalOnly,
                    &mut leaf_bij,
                    &mut positional_review_kept,
                    report,
                );
            }
        }
        // Old leaves the incoming file may still carry in another form: a reviewed, refused-title
        // or positional candidate.
        let mut had_candidate: HashSet<usize> = reviewed_old;
        had_candidate.extend(anchor_old.iter().copied());
        // Still-unmatched refused title pairs act as boundary-only volume anchors only when
        // disjoint from and monotonic with both matched pairs and positional gap anchors.
        for (oi, ni) in title_contradicted.into_iter().chain(title_only_rewritten) {
            had_candidate.insert(oi);
            if !leaf_bij.is_old_matched(oi)
                && !leaf_bij.is_new_matched(ni)
                && !anchor_old.contains(&oi)
                && !anchor_new.contains(&ni)
                && leaf_bij.pairs().all(|(ao, an)| (oi < ao) == (ni < an))
                && anchor_pairs.iter().all(|&(po, pn)| (oi < po) == (ni < pn))
            {
                anchor_old.insert(oi);
                anchor_new.insert(ni);
                anchor_pairs.push((oi, ni));
                raw_pos_cands.push((new_leaves[ni].id, old_leaves[oi].id));
            }
        }

        let (mut raw_o2n_leaf, mut raw_to_final, mut matched_leaves) =
            (HashMap::new(), HashMap::new(), HashSet::new());
        for (oi, ni) in leaf_bij.pairs() {
            let (oid, nid) = (old_leaves[oi].id, new_leaves[ni].id);
            raw_o2n_leaf.insert(oid, nid);
            raw_to_final.insert(nid, oid);
            matched_leaves.insert(oid);
        }
        report.matched_chapters = matched_leaves.len();
        // The default manuscript export leaves out chapters no printed volume holds, so a file
        // without one says nothing about removing it: it stays in the book, still left out. A
        // leaf with a candidate in the file is handled as any other unmatched leaf, so an edited
        // copy never sits beside the old one.
        let old_inc = project.included_leaf_set(old_work);
        let unclaimed_left_out: Vec<&LiteraryNode> = old_leaves
            .iter()
            .enumerate()
            .filter(|&(oi, n)| {
                !leaf_bij.is_old_matched(oi)
                    && !had_candidate.contains(&oi)
                    && !old_inc.contains(&n.id)
            })
            .map(|(_, n)| *n)
            .collect();
        let kept_leaves: HashSet<NodeId> = unclaimed_left_out
            .iter()
            .filter(|n| n.children.is_empty())
            .map(|n| n.id)
            .collect();
        // A part's own prose that the file lacks in the same way stays with the whole part, or,
        // when the part comes back without prose, in it (`kept_prose`); decided below once the
        // containers are matched.
        let left_out_prose: HashSet<NodeId> = unclaimed_left_out
            .iter()
            .filter(|n| !n.children.is_empty())
            .map(|n| n.id)
            .collect();
        matched_leaves.extend(kept_leaves.iter().copied());

        // Container matching: unique (title, matched leaves) -> unique (kind, matched leaves)
        // for renumbered containers -> uncontradicted unique title -> innermost-first descending
        // depth descendant-leaf matching for untitled and duplicate-titled containers.
        let new_cidx = index_containers(&incoming.tree);
        let mut old_cont_leaves: Vec<Vec<NodeId>> = vec![Vec::new(); old_cidx.containers.len()];
        let mut new_cont_leaves: Vec<Vec<NodeId>> = vec![Vec::new(); new_cidx.containers.len()];
        for (&old_lid, &new_lid) in &raw_o2n_leaf {
            if let Some(anc) = old_cidx.leaf_ancestors.get(&old_lid) {
                for &(ci, _, _, _) in anc {
                    old_cont_leaves[ci].push(new_lid);
                }
            }
            if let Some(anc) = new_cidx.leaf_ancestors.get(&new_lid) {
                for &(ci, _, _, _) in anc {
                    new_cont_leaves[ci].push(new_lid);
                }
            }
        }
        for leaves in old_cont_leaves.iter_mut().chain(new_cont_leaves.iter_mut()) {
            leaves.sort_unstable();
        }
        let old_ck = cont_keys(&old_cidx, &old_cont_leaves);
        let new_ck = cont_keys(&new_cidx, &new_cont_leaves);
        let mut cont_bij = Bijection::new(old_cidx.containers.len(), new_cidx.containers.len());
        // Pre-pair any content-bearing container whose own prose already matched a new container on
        // the leaf pass, so its divider binding survives even if all child chapters were rewritten.
        let new_cont_pos: HashMap<NodeId, usize> = new_cidx
            .containers
            .iter()
            .enumerate()
            .map(|(ni, (n, _))| (n.id, ni))
            .collect();
        for (oi, (old_cont, _)) in old_cidx.containers.iter().enumerate() {
            if let Some(&new_id) = raw_o2n_leaf.get(&old_cont.id)
                && let Some(&ni) = new_cont_pos.get(&new_id)
            {
                cont_bij.pair(oi, ni);
            }
        }
        cont_bij.pair_unique(&old_ck, &new_ck, |c| {
            (!c.2.is_empty())
                .then(|| c.0.as_deref().map(|t| (t, c.2)))
                .flatten()
        });
        cont_bij.pair_unique(&old_ck, &new_ck, |c| {
            (!c.2.is_empty()).then_some((c.1, c.2))
        });
        let old_cont_titles: Vec<Option<&str>> = old_ck.iter().map(|c| c.0.as_deref()).collect();
        let new_cont_titles: Vec<Option<&str>> = new_ck.iter().map(|c| c.0.as_deref()).collect();
        let renumbered_containers =
            has_renumbered_titles(&cont_bij, &old_cont_titles, &new_cont_titles);
        cont_bij.pair_by_key(
            &old_ck,
            &new_ck,
            None,
            true,
            &|c| c.0.as_deref(),
            &mut |oi, ni| {
                let (ol, nl) = (old_ck[oi].2, new_ck[ni].2);
                (!renumbered_containers && ol.is_empty())
                    || ol.iter().any(|id| nl.binary_search(id).is_ok())
            },
        );

        let mut unmatched_old: Vec<usize> = (0..old_cidx.containers.len())
            .filter(|&i| !cont_bij.is_old_matched(i))
            .collect();
        if !unmatched_old.is_empty() && !new_cidx.containers.is_empty() {
            unmatched_old.sort_by_key(|&i| (Reverse(old_cidx.containers[i].1), i));
            // Pick regrouped containers by majority vote of matched descendant chapters
            // (breaking ties by innermost container depth, then reading order) rather than
            // following whichever single chapter happened to appear first.
            for (exact_title, exact_kind, strict_majority) in [
                (true, true, false),
                (true, false, false),
                (false, true, true),
            ] {
                for &oi in &unmatched_old {
                    if cont_bij.is_old_matched(oi) {
                        continue;
                    }
                    let old_cont = old_cidx.containers[oi].0;
                    let old_norm = normalize_heading_compare(&old_cont.title);
                    let leaves = &old_cont_leaves[oi];
                    if leaves.is_empty() {
                        continue;
                    }
                    let mut votes: HashMap<usize, (usize, usize)> = HashMap::new();
                    for lid in leaves {
                        if let Some(anc) = new_cidx.leaf_ancestors.get(lid) {
                            for (depth_idx, &(ni, _, kind, ref title)) in anc.iter().enumerate() {
                                if !cont_bij.is_new_matched(ni)
                                    && (!exact_title || *title == old_norm)
                                    && (!exact_kind || kind == old_cont.kind)
                                {
                                    let entry = votes.entry(ni).or_insert((0, depth_idx));
                                    entry.0 += 1;
                                    entry.1 = entry.1.max(depth_idx);
                                }
                            }
                        }
                    }
                    if let Some((&best_ni, &(count, _))) = votes
                        .iter()
                        .max_by_key(|&(&ni, &(count, depth_idx))| (count, depth_idx, Reverse(ni)))
                        && (!strict_majority || count * 2 > leaves.len())
                    {
                        cont_bij.pair(oi, best_ni);
                    }
                }
            }
        }

        // Guard against colliding final NodeIds when a content-bearing container (carrying both
        // blocks and children) appeared in both reading_order_nodes() and index_containers().
        let mut used_final: HashSet<NodeId> = matched_leaves.clone();
        let mut matched_containers = HashSet::new();
        for (oi, ni) in cont_bij.pairs() {
            let (oid, cid) = (old_cidx.containers[oi].0.id, new_cidx.containers[ni].0.id);
            if raw_to_final.get(&cid) == Some(&oid) {
                matched_containers.insert(oid);
            } else if !raw_to_final.contains_key(&cid) && used_final.insert(oid) {
                raw_to_final.insert(cid, oid);
                matched_containers.insert(oid);
            }
        }
        // A container that holds only kept leaves, and whose prose (if any) was left out too, left
        // the file with them, so it stays too. A container whose ID the incoming tree already
        // uses (its prose came back as a chapter, or it paired by title) is never restored a
        // second time.
        let kept_containers: HashSet<NodeId> = old_cidx
            .containers
            .iter()
            .map(|(cont, _)| *cont)
            .filter(|cont| {
                keepable_whole(cont, &kept_leaves, &left_out_prose, &|id| {
                    used_final.contains(&id) || matched_containers.contains(&id)
                })
            })
            .map(|cont| cont.id)
            .collect();
        matched_containers.extend(kept_containers.iter().copied());
        let kept_prose: Vec<NodeId> = cont_bij
            .pairs()
            .filter_map(|(oi, ni)| {
                let (old, new) = (old_cidx.containers[oi].0, new_cidx.containers[ni].0);
                (left_out_prose.contains(&old.id)
                    && !kept_containers.contains(&old.id)
                    && matched_containers.contains(&old.id)
                    && new.blocks.is_empty())
                .then_some(old.id)
            })
            .collect();
        let prose_kept = left_out_prose.intersection(&kept_containers).count() + kept_prose.len();
        matched_leaves.extend(left_out_prose.intersection(&kept_containers).copied());
        matched_leaves.extend(kept_prose.iter().copied());
        report.after_chapters += kept_leaves.len() + prose_kept;
        report.excluded_chapters_kept = kept_leaves.len() + prose_kept;
        for n in &old_leaves {
            if !matched_leaves.contains(&n.id) {
                push_capped(
                    &mut report.removed_chapters,
                    &mut report.removed_chapters_omitted,
                    label(old_resolved, n),
                );
            }
        }
        let mut kept_left_out = Vec::new();
        kept_units(
            &old_work.tree,
            &kept_containers,
            &kept_leaves,
            &mut kept_left_out,
        );
        for (cont, _) in &old_cidx.containers {
            if !matched_containers.contains(&cont.id) {
                push_capped(
                    &mut report.lost_containers,
                    &mut report.lost_containers_omitted,
                    label(old_resolved, cont),
                );
            }
        }

        (
            raw_to_final,
            matched_leaves,
            matched_containers,
            positional_review_kept,
            raw_pos_cands,
            kept_left_out,
            kept_prose,
        )
    };

    let mut alloc_next = old_work
        .next_node_id
        .unwrap_or(0)
        .max(max_tree_node_id(&old_work.tree).saturating_add(1))
        .max(1);
    let mut used: HashSet<NodeId> = raw_to_final.values().copied().collect();
    rewrite_tree_node_ids(
        &mut incoming.tree,
        &mut raw_to_final,
        &mut used,
        &mut alloc_next,
    )?;
    incoming.next_node_id = Some(alloc_next);

    let positional_boundary_anchors = raw_pos_cands
        .into_iter()
        .filter_map(|(raw_new, old_cand)| {
            if matched_leaves.contains(&old_cand) {
                return None;
            }
            let final_new = *raw_to_final.get(&raw_new)?;
            (!matched_leaves.contains(&final_new)).then_some((old_cand, final_new))
        })
        .collect();

    Ok(NodeMap {
        matched_leaves,
        matched_containers,
        positional_review_kept,
        positional_boundary_anchors,
        kept_left_out,
        kept_prose,
    })
}

/// Whether a container can go back whole: every leaf under it is a kept leaf, the prose of every
/// container in it was left out of the file as well, and no container in it has an ID already in
/// use.
fn keepable_whole(
    node: &LiteraryNode,
    kept_leaves: &HashSet<NodeId>,
    left_out_prose: &HashSet<NodeId>,
    in_use: &dyn Fn(NodeId) -> bool,
) -> bool {
    if node.children.is_empty() {
        return kept_leaves.contains(&node.id);
    }
    (node.blocks.is_empty() || left_out_prose.contains(&node.id))
        && !in_use(node.id)
        && node
            .children
            .iter()
            .all(|child| keepable_whole(child, kept_leaves, left_out_prose, in_use))
}

/// The kept nodes to put back, in old reading order: each kept container whole, and each kept
/// leaf outside one.
fn kept_units(
    nodes: &[LiteraryNode],
    containers: &HashSet<NodeId>,
    leaves: &HashSet<NodeId>,
    out: &mut Vec<NodeId>,
) {
    for n in nodes {
        if containers.contains(&n.id) || (n.children.is_empty() && leaves.contains(&n.id)) {
            out.push(n.id);
        } else {
            kept_units(&n.children, containers, leaves, out);
        }
    }
}

/// Pictures that the kept left-out nodes show, so the asset plan keeps their bytes and IDs.
#[derive(Default)]
pub(crate) struct KeptAssets {
    /// Every picture a kept node shows.
    pub(crate) shown: BTreeSet<AssetId>,
    /// The pictures that only kept nodes show. The new manuscript left those nodes out, so it
    /// cannot carry these pictures, and no picture in it is ever taken for one of them.
    pub(crate) only: BTreeSet<AssetId>,
}

pub(crate) fn kept_leaf_assets(old_work: &Work, kept: &[NodeId], prose: &[NodeId]) -> KeptAssets {
    fn walk(blocks: &[Block], out: &mut BTreeSet<AssetId>) {
        for b in blocks {
            match b {
                Block::Image { asset_id, .. } => {
                    out.insert(asset_id.clone());
                }
                Block::BlockQuote(inner) => walk(inner, out),
                _ => {}
            }
        }
    }
    fn walk_node(
        node: &LiteraryNode,
        (kept, prose): (&HashSet<NodeId>, &HashSet<NodeId>),
        in_kept: bool,
        shown: &mut BTreeSet<AssetId>,
        elsewhere: &mut BTreeSet<AssetId>,
    ) {
        let in_kept = in_kept || kept.contains(&node.id);
        walk(
            &node.blocks,
            if in_kept || prose.contains(&node.id) {
                &mut *shown
            } else {
                &mut *elsewhere
            },
        );
        for child in &node.children {
            walk_node(child, (kept, prose), in_kept, shown, elsewhere);
        }
    }
    if kept.is_empty() && prose.is_empty() {
        return KeptAssets::default();
    }
    let kept: HashSet<NodeId> = kept.iter().copied().collect();
    let prose: HashSet<NodeId> = prose.iter().copied().collect();
    let (mut shown, mut elsewhere) = (BTreeSet::new(), BTreeSet::new());
    for node in &old_work.tree {
        walk_node(node, (&kept, &prose), false, &mut shown, &mut elsewhere);
    }
    let only = shown.difference(&elsewhere).cloned().collect();
    KeptAssets { shown, only }
}

/// Puts the left-out prose of each matched container back into it.
pub(crate) fn restore_kept_prose(old_work: &Work, incoming: &mut Work, ids: &[NodeId]) {
    fn walk(
        nodes: &mut [LiteraryNode],
        old: &HashMap<NodeId, &LiteraryNode>,
        ids: &HashSet<NodeId>,
    ) {
        for node in nodes {
            if ids.contains(&node.id)
                && node.blocks.is_empty()
                && let Some(old_node) = old.get(&node.id)
            {
                node.blocks = old_node.blocks.clone();
            }
            walk(&mut node.children, old, ids);
        }
    }
    if ids.is_empty() {
        return;
    }
    let ids: HashSet<NodeId> = ids.iter().copied().collect();
    walk(&mut incoming.tree, &old_work.node_map(), &ids);
}

/// Puts each kept left-out node back where it stood: inside its nearest old container that the
/// incoming tree still has (else at the top level), right after the sibling there that came last
/// before it in the old tree, or first when none did. Matched nodes already carry their old IDs,
/// so old tree order ranks them, and earlier kept leaves rank the later ones.
pub(crate) fn restore_kept_leaves(old_work: &Work, incoming: &mut Work, kept: &[NodeId]) {
    fn rank_walk(nodes: &[LiteraryNode], rank: &mut HashMap<NodeId, usize>) {
        for n in nodes {
            let r = rank.len();
            rank.insert(n.id, r);
            rank_walk(&n.children, rank);
        }
    }
    fn container_ids(nodes: &[LiteraryNode], out: &mut HashSet<NodeId>) {
        for n in nodes {
            if !n.children.is_empty() {
                out.insert(n.id);
                container_ids(&n.children, out);
            }
        }
    }
    fn place(
        nodes: &mut [LiteraryNode],
        groups: &mut HashMap<NodeId, Vec<(usize, LiteraryNode)>>,
        rank: &HashMap<NodeId, usize>,
    ) {
        for n in nodes {
            if n.children.is_empty() {
                continue;
            }
            place(&mut n.children, groups, rank);
            if let Some(leaves) = groups.remove(&n.id) {
                insert_ranked(&mut n.children, leaves, |s| rank.get(&s.id).copied());
            }
        }
    }

    if kept.is_empty() {
        return;
    }
    let mut rank = HashMap::new();
    rank_walk(&old_work.tree, &mut rank);
    let mut containers = HashSet::new();
    container_ids(&incoming.tree, &mut containers);
    let old_nodes = old_work.node_map();
    let ancestors = old_work.ancestor_containers_map();
    let mut top = Vec::new();
    let mut groups: HashMap<NodeId, Vec<(usize, LiteraryNode)>> = HashMap::new();
    for id in kept {
        let (Some(node), Some(&r)) = (old_nodes.get(id), rank.get(id)) else {
            continue;
        };
        let parent = ancestors
            .get(id)
            .into_iter()
            .flatten()
            .rev()
            .map(|&(pid, _)| pid)
            .find(|pid| containers.contains(pid));
        let entry = (r, (*node).clone());
        match parent {
            Some(pid) => groups.entry(pid).or_default().push(entry),
            None => top.push(entry),
        }
    }
    place(&mut incoming.tree, &mut groups, &rank);
    insert_ranked(&mut incoming.tree, top, |s| rank.get(&s.id).copied());
}

/// Puts each leaf right after the sibling, first or already put back, whose old rank is the
/// highest below the leaf's own. A leaf with no such sibling goes first. Siblings without an
/// old rank keep their places. One sort and one rebuild: O((N + K) log N) for N siblings and
/// K leaves, where inserting one leaf at a time cost O(K·N).
pub(super) fn insert_ranked<T>(
    siblings: &mut Vec<T>,
    mut leaves: Vec<(usize, T)>,
    rank_of: impl Fn(&T) -> Option<usize>,
) {
    if leaves.is_empty() {
        return;
    }
    leaves.sort_by_key(|&(r, _)| r);
    let total = siblings.len() + leaves.len();
    let mut ranked: Vec<(usize, usize)> = siblings
        .iter()
        .enumerate()
        .filter_map(|(i, s)| rank_of(s).map(|r| (r, i)))
        .collect();
    ranked.sort_unstable();
    // Slot 0 is the front; slot i + 1 follows sibling i.
    let mut slots: Vec<Vec<T>> = (0..=siblings.len()).map(|_| Vec::new()).collect();
    let mut previous: Option<(usize, usize)> = None;
    for (r, leaf) in leaves {
        let below = ranked
            .partition_point(|&(sr, _)| sr < r)
            .checked_sub(1)
            .map(|j| ranked[j]);
        // Leaves come in rank order, so the highest rank below this one is either the last
        // leaf put back or the best first sibling, whichever ranks higher.
        let slot = match (below, previous) {
            (Some((sr, _)), Some((pr, ps))) if pr > sr => ps,
            (None, Some((_, ps))) => ps,
            (Some((_, i)), _) => i + 1,
            (None, None) => 0,
        };
        slots[slot].push(leaf);
        previous = Some((r, slot));
    }
    let mut slots = slots.into_iter();
    let mut out = Vec::with_capacity(total);
    out.extend(slots.next().into_iter().flatten());
    for (sibling, after) in std::mem::take(siblings).into_iter().zip(slots) {
        out.push(sibling);
        out.extend(after);
    }
    *siblings = out;
}

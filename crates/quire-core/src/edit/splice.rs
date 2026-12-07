use crate::model::Inline;

use super::markup::normalize_inlines;

pub(super) fn plain_text_of_inlines(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for i in inlines {
        i.plain_text(&mut s);
    }
    s
}

fn inline_plain_char_len(inline: &Inline) -> usize {
    let mut s = String::new();
    inline.plain_text(&mut s);
    s.chars().count()
}

struct TextHunk {
    old_start: usize,
    old_end: usize,
    replacement: String,
}

#[derive(Default)]
struct SpliceLoss {
    lost_ruby: usize,
    lost_footnotes: usize,
    lost_formatting: usize,
}

/// Tokenizes `chars` into contiguous word/whitespace/punctuation/CJK spans (as char index ranges)
/// so multi-point edits produce tight, independent hunks around untouched formatting runs.
fn tokenize_chars(chars: &[char]) -> Vec<(usize, usize)> {
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        let start = i;
        if ch.is_whitespace() {
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
        } else if is_word_token_char(ch) {
            while i < chars.len() && is_word_token_char(chars[i]) {
                i += 1;
            }
        } else {
            i += 1;
        }
        tokens.push((start, i));
    }
    tokens
}

fn is_word_token_char(ch: char) -> bool {
    if !ch.is_alphanumeric() {
        return false;
    }
    let cp = ch as u32;
    // Split CJK ideographs/kana individually so Japanese/Chinese edits split cleanly around ruby.
    !matches!(
        cp,
        0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2FA1F
    )
}

#[derive(Clone, Copy)]
enum DiffOp {
    Equal(usize, usize),
    Delete(usize),
    Insert(usize),
}

/// Computes non-overlapping, strictly ordered character-level replacement hunks between
/// `old_chars` and `new_chars` using outer prefix/suffix trimming + bounded Myers token diff
/// (`D <= 128`) + inner per-hunk char prefix/suffix trimming.
fn compute_diff_hunks(old_chars: &[char], new_chars: &[char]) -> Vec<TextHunk> {
    let mut prefix = 0usize;
    while prefix < old_chars.len()
        && prefix < new_chars.len()
        && old_chars[prefix] == new_chars[prefix]
    {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while suffix + prefix < old_chars.len()
        && suffix + prefix < new_chars.len()
        && old_chars[old_chars.len() - 1 - suffix] == new_chars[new_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let old_mid = &old_chars[prefix..old_chars.len() - suffix];
    let new_mid = &new_chars[prefix..new_chars.len() - suffix];
    if old_mid.is_empty() && new_mid.is_empty() {
        return Vec::new();
    }

    let fallback = || {
        vec![TextHunk {
            old_start: prefix,
            old_end: old_chars.len() - suffix,
            replacement: new_mid.iter().collect(),
        }]
    };

    if old_mid.is_empty() || new_mid.is_empty() {
        return fallback();
    }

    let a_toks = tokenize_chars(old_mid);
    let b_toks = tokenize_chars(new_mid);
    let n = a_toks.len();
    let m = b_toks.len();
    if n <= 1 || m <= 1 {
        return fallback();
    }

    let max_d = 128usize.min(n + m);
    let offset = max_d as isize;
    let mut v = vec![0isize; 2 * max_d + 1];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found_d: Option<usize> = None;

    let tok_eq = |ai: usize, bi: usize| -> bool {
        let (as0, ae0) = a_toks[ai];
        let (bs0, be0) = b_toks[bi];
        old_mid[as0..ae0] == new_mid[bs0..be0]
    };

    for d in 0..=max_d {
        let d_i = d as isize;
        let mut k = -d_i;
        while k <= d_i {
            let idx = (k + offset) as usize;
            let mut x = if d == 0 {
                0
            } else if k == -d_i || (k != d_i && v[idx - 1] < v[idx + 1]) {
                v[idx + 1]
            } else {
                v[idx - 1] + 1
            };
            let mut y = x - k;
            while x >= 0
                && y >= 0
                && (x as usize) < n
                && (y as usize) < m
                && tok_eq(x as usize, y as usize)
            {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if x == n as isize && y == m as isize {
                trace.push(v[max_d - d..=max_d + d].to_vec());
                found_d = Some(d);
                break;
            }
            k += 2;
        }
        if found_d.is_some() {
            break;
        }
        trace.push(v[max_d - d..=max_d + d].to_vec());
    }

    let Some(final_d) = found_d else {
        return fallback();
    };

    let mut x = n as isize;
    let mut y = m as isize;
    let mut ops = Vec::with_capacity(n + m);
    for d in (1..=final_d).rev() {
        let prev_v = &trace[d - 1];
        let prev_off = (d - 1) as isize;
        let d_i = d as isize;
        let k = x - y;
        let prev_k = if k == -d_i
            || (k != d_i
                && prev_v[(k - 1 + prev_off) as usize] < prev_v[(k + 1 + prev_off) as usize])
        {
            k + 1
        } else {
            k - 1
        };
        let prev_x = prev_v[(prev_k + prev_off) as usize];
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            ops.push(DiffOp::Equal((x - 1) as usize, (y - 1) as usize));
            x -= 1;
            y -= 1;
        }
        if x == prev_x {
            ops.push(DiffOp::Insert(prev_y as usize));
        } else {
            ops.push(DiffOp::Delete(prev_x as usize));
        }
        x = prev_x;
        y = prev_y;
    }
    while x > 0 && y > 0 {
        ops.push(DiffOp::Equal((x - 1) as usize, (y - 1) as usize));
        x -= 1;
        y -= 1;
    }
    ops.reverse();

    // Group Delete/Insert runs into character hunks, never splitting two edits that are only
    // separated by whitespace tokens (which would falsely anchor unrelated rewritten words).
    let is_ws_token = |oa: usize| -> bool {
        let (s, e) = a_toks[oa];
        old_mid[s..e].iter().all(|c| c.is_whitespace())
    };
    let mut hunks = Vec::new();
    let mut ai = 0usize;
    let mut bi = 0usize;
    let mut idx = 0usize;
    while idx < ops.len() {
        match ops[idx] {
            DiffOp::Equal(oa, ob) => {
                ai = oa + 1;
                bi = ob + 1;
                idx += 1;
            }
            DiffOp::Delete(_) | DiffOp::Insert(_) => {
                let old_tok_start = ai;
                let new_tok_start = bi;
                while idx < ops.len() {
                    match ops[idx] {
                        DiffOp::Delete(oa) => {
                            ai = oa + 1;
                            idx += 1;
                        }
                        DiffOp::Insert(ob) => {
                            bi = ob + 1;
                            idx += 1;
                        }
                        DiffOp::Equal(oa, ob) if is_ws_token(oa) => {
                            // Bridge across whitespace-only equal tokens only if another edit
                            // immediately follows (not if the whitespace leads into a real word anchor).
                            let mut look = idx + 1;
                            while look < ops.len()
                                && matches!(ops[look], DiffOp::Equal(la, _) if is_ws_token(la))
                            {
                                look += 1;
                            }
                            if look < ops.len()
                                && matches!(ops[look], DiffOp::Delete(_) | DiffOp::Insert(_))
                            {
                                ai = oa + 1;
                                bi = ob + 1;
                                idx += 1;
                            } else {
                                break;
                            }
                        }
                        DiffOp::Equal(_, _) => break,
                    }
                }
                let old_c_start = if old_tok_start < n {
                    a_toks[old_tok_start].0
                } else {
                    old_mid.len()
                };
                let old_c_end = if ai > old_tok_start {
                    a_toks[ai - 1].1
                } else {
                    old_c_start
                };
                let new_c_start = if new_tok_start < m {
                    b_toks[new_tok_start].0
                } else {
                    new_mid.len()
                };
                let new_c_end = if bi > new_tok_start {
                    b_toks[bi - 1].1
                } else {
                    new_c_start
                };

                // Refine hunk boundaries to character precision inside changed words.
                let os = &old_mid[old_c_start..old_c_end];
                let ns = &new_mid[new_c_start..new_c_end];
                let mut lp = 0usize;
                while lp < os.len() && lp < ns.len() && os[lp] == ns[lp] {
                    lp += 1;
                }
                let mut ls = 0usize;
                while ls + lp < os.len()
                    && ls + lp < ns.len()
                    && os[os.len() - 1 - ls] == ns[ns.len() - 1 - ls]
                {
                    ls += 1;
                }
                let h_old_start = prefix + old_c_start + lp;
                let h_old_end = prefix + old_c_end - ls;
                let replacement: String = ns[lp..ns.len() - ls].iter().collect();
                if h_old_start != h_old_end || !replacement.is_empty() {
                    hunks.push(TextHunk {
                        old_start: h_old_start,
                        old_end: h_old_end,
                        replacement,
                    });
                }
            }
        }
    }

    if hunks.is_empty() { fallback() } else { hunks }
}

/// Applies non-overlapping character diff hunks right-to-left directly inside `inlines`, keeping
/// untouched `Inline::Ruby`, `Emphasis`, `Strong`, `Footnote`, `Superscript`, `Subscript`, and
/// `LineBreak` nodes intact, and warning explicitly when an edit overlaps and flattens any of them.
pub(super) fn splice_inlines_preserving_structure(
    inlines: &mut Vec<Inline>,
    old_plain: &str,
    new_text: &str,
) -> Vec<String> {
    let old_chars: Vec<char> = old_plain.chars().collect();
    let new_chars: Vec<char> = new_text.chars().collect();
    let hunks = compute_diff_hunks(&old_chars, &new_chars);

    struct SpliceCtx<'a> {
        old_start: usize,
        old_end: usize,
        replacement: &'a str,
        inserted: bool,
        loss: &'a mut SpliceLoss,
    }

    fn splice_str(s: &str, node_start: usize, ctx: &mut SpliceCtx<'_>) -> String {
        let chars: Vec<char> = s.chars().collect();
        let node_end = node_start + chars.len();
        let cut_start = ctx.old_start.clamp(node_start, node_end) - node_start;
        let cut_end = ctx.old_end.clamp(node_start, node_end) - node_start;
        let mut out = String::with_capacity(s.len() + ctx.replacement.len());
        out.extend(&chars[..cut_start]);
        if !ctx.inserted {
            out.push_str(ctx.replacement);
            ctx.inserted = true;
        }
        out.extend(&chars[cut_end..]);
        out
    }

    fn walk(nodes: Vec<Inline>, pos: &mut usize, ctx: &mut SpliceCtx<'_>) -> Vec<Inline> {
        let mut out = Vec::with_capacity(nodes.len() + 1);
        for node in nodes {
            // Handle pure insertion landing cleanly at a node boundary before a non-Text node
            // (so inserting adjacent to an Inline::Ruby or Inline::Footnote leaves it untouched).
            if ctx.old_start == ctx.old_end
                && !ctx.inserted
                && *pos == ctx.old_start
                && !matches!(node, Inline::Text(_))
            {
                if !ctx.replacement.is_empty() {
                    out.push(Inline::Text(ctx.replacement.to_string()));
                }
                ctx.inserted = true;
            }

            let len = inline_plain_char_len(&node);
            let node_start = *pos;
            let node_end = node_start + len;

            // Entirely before or entirely after the edited range (and not a pure insertion inside it).
            let untouched = if ctx.old_start == ctx.old_end {
                ctx.inserted || ctx.old_start < node_start || ctx.old_start > node_end
            } else {
                node_end <= ctx.old_start || node_start >= ctx.old_end
            };

            if untouched {
                out.push(node);
                *pos = node_end;
                continue;
            }

            // Pure insertion at the exact end of a non-Text node: absorb only the leading
            // word-extending alphanumeric prefix into trailing `<b>`/`<i>` spans
            // (`<b>quick</b>` + `ly ` -> `<b>quickly</b> `), keeping spaces/punctuation outside.
            if ctx.old_start == ctx.old_end
                && ctx.old_start == node_end
                && !matches!(node, Inline::Text(_))
            {
                let alnum_prefix_len = ctx
                    .replacement
                    .char_indices()
                    .take_while(|(_, ch)| ch.is_alphanumeric())
                    .last()
                    .map(|(i, ch)| i + ch.len_utf8())
                    .unwrap_or(0);
                let extends_styled_word = alnum_prefix_len > 0
                    && matches!(node, Inline::Emphasis(_) | Inline::Strong(_))
                    && {
                        let mut p = String::new();
                        node.plain_text(&mut p);
                        p.chars().next_back().is_some_and(char::is_alphanumeric)
                    };
                if !extends_styled_word {
                    out.push(node);
                    *pos = node_end;
                    continue;
                }
                if alnum_prefix_len < ctx.replacement.len() {
                    let (word_ext, trailing) = ctx.replacement.split_at(alnum_prefix_len);
                    let mut inner_ctx = SpliceCtx {
                        old_start: ctx.old_start,
                        old_end: ctx.old_end,
                        replacement: word_ext,
                        inserted: false,
                        loss: ctx.loss,
                    };
                    match node {
                        Inline::Emphasis(children) => {
                            let next = walk(children, pos, &mut inner_ctx);
                            if !next.is_empty() {
                                out.push(Inline::Emphasis(next));
                            }
                        }
                        Inline::Strong(children) => {
                            let next = walk(children, pos, &mut inner_ctx);
                            if !next.is_empty() {
                                out.push(Inline::Strong(next));
                            }
                        }
                        _ => unreachable!(),
                    }
                    if inner_ctx.inserted {
                        out.push(Inline::Text(trailing.to_string()));
                        ctx.inserted = true;
                    }
                    continue;
                }
            }

            let wholly_deleted = ctx.old_start <= node_start
                && ctx.old_end >= node_end
                && ctx.replacement.is_empty();
            let straddles_boundary =
                !wholly_deleted && (ctx.old_start < node_start || ctx.old_end > node_end);

            match node {
                Inline::Text(s) => {
                    let next = splice_str(&s, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Text(next));
                    }
                    *pos = node_end;
                }
                Inline::Superscript(s) => {
                    if straddles_boundary {
                        ctx.loss.lost_formatting += 1;
                    }
                    let next = splice_str(&s, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Superscript(next));
                    }
                    *pos = node_end;
                }
                Inline::Subscript(s) => {
                    if straddles_boundary {
                        ctx.loss.lost_formatting += 1;
                    }
                    let next = splice_str(&s, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Subscript(next));
                    }
                    *pos = node_end;
                }
                Inline::Emphasis(children) => {
                    if straddles_boundary {
                        ctx.loss.lost_formatting += 1;
                    }
                    let next = walk(children, pos, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Emphasis(next));
                    }
                }
                Inline::Strong(children) => {
                    if straddles_boundary {
                        ctx.loss.lost_formatting += 1;
                    }
                    let next = walk(children, pos, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Strong(next));
                    }
                }
                Inline::Ruby { base, .. } => {
                    ctx.loss.lost_ruby += 1;
                    let next = splice_str(&base, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Text(next));
                    }
                    *pos = node_end;
                }
                Inline::Footnote(children) => {
                    // `Inline::Footnote` renders as `" [" + children + "]"` (2-char prefix, 1-char suffix).
                    // A pure word insertion right after the synthetic leading space (`word extra [note]`)
                    // lands at `node_start + 1` with a trailing ASCII space; move the space to the front
                    // so plain_text round-trips identically and the footnote stays intact. Insertions
                    // without a trailing space (e.g. `word x[note]`) fall through so only the footnote
                    // flattens and sibling spans survive.
                    if ctx.old_start == ctx.old_end
                        && !ctx.inserted
                        && ctx.old_start == node_start + 1
                        && let Some(stripped) = ctx.replacement.strip_suffix(' ')
                    {
                        out.push(Inline::Text(format!(" {stripped}")));
                        ctx.inserted = true;
                        out.push(Inline::Footnote(children));
                        *pos = node_end;
                        continue;
                    }
                    // If the plain edit stays strictly inside `[...]`, splice the footnote's children
                    // in place so typo fixes never demote the footnote into body text.
                    let inner_start = node_start + 2;
                    let inner_end = node_end.saturating_sub(1);
                    if node_end >= node_start + 3
                        && ctx.old_start >= inner_start
                        && ctx.old_end <= inner_end
                    {
                        let mut inner_pos = inner_start;
                        let mut next_children = walk(children, &mut inner_pos, ctx);
                        if !ctx.inserted && !ctx.replacement.is_empty() {
                            next_children.push(Inline::Text(ctx.replacement.to_string()));
                            ctx.inserted = true;
                        }
                        if !plain_text_of_inlines(&next_children).trim().is_empty() {
                            out.push(Inline::Footnote(next_children));
                        } else {
                            ctx.loss.lost_footnotes += 1;
                        }
                        *pos = node_end;
                    } else {
                        ctx.loss.lost_footnotes += 1;
                        let mut fn_plain = String::new();
                        Inline::Footnote(children).plain_text(&mut fn_plain);
                        let next = splice_str(&fn_plain, node_start, ctx);
                        if !next.is_empty() {
                            out.push(Inline::Text(next));
                        }
                        *pos = node_end;
                    }
                }
                Inline::LineBreak => {
                    ctx.loss.lost_formatting += 1;
                    if !ctx.inserted {
                        if !ctx.replacement.is_empty() {
                            out.push(Inline::Text(ctx.replacement.to_string()));
                        }
                        ctx.inserted = true;
                    }
                    *pos = node_end;
                }
            }
        }
        out
    }

    let mut loss = SpliceLoss::default();
    let mut current = std::mem::take(inlines);
    // Apply strictly separated hunks right-to-left so earlier offsets stay invariant.
    for hunk in hunks.iter().rev() {
        let mut ctx = SpliceCtx {
            old_start: hunk.old_start,
            old_end: hunk.old_end,
            replacement: &hunk.replacement,
            inserted: false,
            loss: &mut loss,
        };
        let mut pos = 0usize;
        let mut next = walk(current, &mut pos, &mut ctx);
        if !ctx.inserted && !hunk.replacement.is_empty() {
            next.push(Inline::Text(hunk.replacement.clone()));
        }
        current = normalize_inlines(next);
    }

    let mut warnings = Vec::new();
    if plain_text_of_inlines(&current) != new_text {
        *inlines = vec![Inline::Text(new_text.to_string())];
        warnings.push(
            "block structure could not be partially spliced; replaced block with plain text (use format='markup' for lossless inline edits)"
                .into(),
        );
    } else {
        *inlines = current;
        if loss.lost_ruby > 0 {
            warnings.push(format!(
                "edited span overlapped {} ruby/furigana annotation(s) which were replaced by plain text; untouched ruby annotations in this block were preserved",
                loss.lost_ruby
            ));
        }
        if loss.lost_footnotes > 0 {
            warnings.push(format!(
                "edited span overlapped {} inline footnote(s) which were flattened to plain text",
                loss.lost_footnotes
            ));
        }
        if loss.lost_formatting > 0 {
            warnings.push(format!(
                "edited span crossed {} inline formatting span(s) (emphasis, strong, super/subscript, or line break); use format='markup' for lossless inline edits",
                loss.lost_formatting
            ));
        }
    }
    warnings
}

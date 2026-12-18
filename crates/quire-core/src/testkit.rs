//! Deterministic randomness for property and fuzz tests across the workspace.
//!
//! Compiled only for tests and for crates that enable the `testkit` feature as a
//! dev-dependency, so it never reaches the CLI or WASM builds.
//!
//! - `QUIRE_FUZZ_ITERS=<n>` changes how many iterations `run_seeded` runs.
//! - `QUIRE_FUZZ_SEED=<u64 or 0x hex>` runs only that seed, to reproduce a reported failure.

pub mod book_diff;

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};

const ITERS_ENV: &str = "QUIRE_FUZZ_ITERS";
const SEED_ENV: &str = "QUIRE_FUZZ_SEED";

/// SplitMix64 generator: small, fast, and identical on every platform.
#[derive(Debug, Clone)]
pub struct SeededRng {
    state: u64,
}

impl SeededRng {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform value in `0..upper`. Panics when `upper == 0`.
    pub fn range(&mut self, upper: usize) -> usize {
        assert!(upper > 0, "SeededRng::range needs a non-empty range");
        // Multiply-shift maps the full 64-bit output onto `0..upper` without division.
        ((u128::from(self.next_u64()) * upper as u128) >> 64) as usize
    }

    /// `true` with probability `pct` percent (`0` never, `100` or more always).
    pub fn bool_pct(&mut self, pct: u8) -> bool {
        match pct {
            0 => false,
            100.. => true,
            _ => self.next_u64() % 100 < u64::from(pct),
        }
    }

    /// Uniformly chosen element. Panics on an empty slice.
    pub fn choose<'a, T>(&mut self, slice: &'a [T]) -> &'a T {
        assert!(
            !slice.is_empty(),
            "SeededRng::choose needs a non-empty slice"
        );
        &slice[self.range(slice.len())]
    }

    /// Fisher-Yates shuffle in place.
    pub fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            slice.swap(i, self.range(i + 1));
        }
    }
}

/// Iteration count from `QUIRE_FUZZ_ITERS` when it holds a positive integer, else `default`.
pub fn fuzz_iters(default: usize) -> usize {
    std::env::var(ITERS_ENV)
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(default)
}

/// Runs `f` once per seed, giving each call a fresh `SeededRng` built from that seed.
///
/// Seeds derive from `suite` and the iteration index, so every run is reproducible. When
/// `QUIRE_FUZZ_SEED` is set, only that seed runs. A panic inside `f` prints the suite and seed
/// to stderr and then continues unwinding with the original message.
pub fn run_seeded(suite: &str, default_iters: usize, f: impl FnMut(u64, &mut SeededRng)) {
    let pinned = std::env::var(SEED_ENV)
        .ok()
        .filter(|raw| !raw.trim().is_empty())
        .map(|raw| {
            parse_seed(&raw).unwrap_or_else(|| {
                panic!("{SEED_ENV} must be a decimal or 0x-prefixed hex u64 (got {raw:?})")
            })
        });
    run_seeds(suite, fuzz_iters(default_iters), pinned, f);
}

fn run_seeds(
    suite: &str,
    iters: usize,
    pinned: Option<u64>,
    mut f: impl FnMut(u64, &mut SeededRng),
) {
    let seeds: Box<dyn Iterator<Item = u64>> = match pinned {
        Some(seed) => Box::new(std::iter::once(seed)),
        None => Box::new((0..iters).map(|i| iteration_seed(suite, i))),
    };
    for seed in seeds {
        let mut rng = SeededRng::new(seed);
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| f(seed, &mut rng))) {
            eprintln!(
                "fuzz failure: suite=\"{suite}\" seed=0x{seed:016x} ({SEED_ENV}=0x{seed:016x})"
            );
            resume_unwind(payload);
        }
    }
}

/// FNV-1a of the suite name, offset by the iteration index and mixed through SplitMix64.
fn iteration_seed(suite: &str, index: usize) -> u64 {
    let suite_hash = suite.bytes().fold(0xCBF2_9CE4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
    });
    SeededRng::new(suite_hash.wrapping_add(index as u64)).next_u64()
}

fn parse_seed(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    match raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => raw.parse().ok(),
    }
}

/// Collects all production `.rs` files beneath `dir` in sorted order, skipping `tests/`
/// directories and `tests.rs` files.
pub fn collect_prod_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .expect("read src dir")
        .map(|e| e.expect("dir entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            if path.file_name().and_then(|n| n.to_str()) == Some("tests") {
                continue;
            }
            collect_prod_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs")
            && path.file_name().and_then(|n| n.to_str()) != Some("tests.rs")
        {
            out.push(path);
        }
    }
}

/// Walks Rust source across comments, char literals (`'"'`, `'\''`, `'\u{...}'`), normal strings,
/// byte/C/raw strings (`b"..."`, `r#"..."#`, `br#"..."#`, `cr#"..."#`), and balanced `#[cfg(test)]`
/// / `#[cfg(all(test, ...))]` / `#![cfg(test)]` items, returning production-only code (newlines
/// preserved, literals stripped) plus production string literals with 1-based line numbers.
pub fn lex_rust_production(src: &str) -> (String, Vec<(usize, String)>) {
    fn char_literal_end(src: &str, i: usize) -> Option<usize> {
        let bytes = src.as_bytes();
        if bytes.get(i + 1) == Some(&b'\\') {
            let mut j = i + 2;
            if j >= bytes.len() {
                return None;
            }
            j += 1;
            while j < bytes.len() && bytes[j] != b'\'' && bytes[j] != b'\n' {
                j += 1;
            }
            return (bytes.get(j) == Some(&b'\'')).then_some(j + 1);
        }
        let ch = src.get(i + 1..)?.chars().next()?;
        if ch == '\n' || ch == '\'' {
            return None;
        }
        let end = i + 1 + ch.len_utf8();
        (bytes.get(end) == Some(&b'\'')).then_some(end + 1)
    }

    fn is_ident_byte(b: u8) -> bool {
        b.is_ascii_alphanumeric() || b == b'_'
    }

    fn match_cfg_test_attr(src: &str, i: usize) -> Option<(usize, bool)> {
        let bytes = src.as_bytes();
        if bytes.get(i) != Some(&b'#') {
            return None;
        }
        let mut j = i + 1;
        while bytes.get(j).is_some_and(u8::is_ascii_whitespace) {
            j += 1;
        }
        let inner = if bytes.get(j) == Some(&b'!') {
            j += 1;
            while bytes.get(j).is_some_and(u8::is_ascii_whitespace) {
                j += 1;
            }
            true
        } else {
            false
        };
        if bytes.get(j) != Some(&b'[') {
            return None;
        }
        let bracket_start = j;
        let mut depth = 0usize;
        while j < bytes.len() {
            if bytes[j] == b'[' {
                depth += 1;
            } else if bytes[j] == b']' {
                depth -= 1;
                if depth == 0 {
                    let compact: String = src[bracket_start..=j]
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .collect();
                    let is_test = compact == "[cfg(test)]" || compact.starts_with("[cfg(all(test,");
                    return is_test.then_some((j + 1, inner));
                }
            }
            j += 1;
        }
        None
    }

    fn match_raw_string_prefix(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
        // Avoid matching the trailing `r` of an identifier like `bar"..."` or `for#`.
        if i > 0 && is_ident_byte(bytes[i - 1]) {
            return None;
        }
        let after_prefix = if bytes[i] == b'r' {
            i + 1
        } else if matches!(bytes[i], b'b' | b'c') && bytes.get(i + 1) == Some(&b'r') {
            i + 2
        } else {
            return None;
        };
        let mut j = after_prefix;
        let mut hashes = 0usize;
        while bytes.get(j) == Some(&b'#') {
            hashes += 1;
            j += 1;
        }
        (bytes.get(j) == Some(&b'"')).then_some((j + 1, hashes))
    }

    let bytes = src.as_bytes();
    let mut code = String::with_capacity(src.len());
    let mut literals: Vec<(usize, String)> = Vec::new();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut cfg_test_pending = false;
    let mut cfg_test_pending_delims = 0usize;
    let mut cfg_test_brace_depth: Option<usize> = None;

    while i < bytes.len() {
        let in_test = cfg_test_brace_depth.is_some();
        if bytes[i] == b'\n' {
            line += 1;
            code.push('\n');
            i += 1;
        } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'\n' {
                    line += 1;
                    code.push('\n');
                    i += 1;
                } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if !in_test && !cfg_test_pending {
                code.push(' ');
            }
        } else if bytes[i] == b'\''
            && let Some(end) = char_literal_end(src, i)
        {
            i = end;
        } else if let Some((content_start, hashes)) = match_raw_string_prefix(bytes, i) {
            let start_line = line;
            i = content_start;
            while i < bytes.len() {
                if bytes[i] == b'\n' {
                    line += 1;
                    code.push('\n');
                }
                if bytes[i] == b'"'
                    && bytes
                        .get(i + 1..i + 1 + hashes)
                        .is_some_and(|s| s.iter().all(|&b| b == b'#'))
                {
                    if !in_test && !cfg_test_pending {
                        literals.push((start_line, src[content_start..i].to_string()));
                    }
                    i += 1 + hashes;
                    break;
                }
                i += 1;
            }
        } else if (matches!(bytes[i], b'b' | b'c')
            && bytes.get(i + 1) == Some(&b'"')
            && (i == 0 || !is_ident_byte(bytes[i - 1])))
            || bytes[i] == b'"'
        {
            let start_line = line;
            i += if bytes[i] == b'"' { 1 } else { 2 };
            let start = i;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    if bytes.get(i + 1) == Some(&b'\n') {
                        line += 1;
                        code.push('\n');
                    }
                    i += 2;
                    continue;
                }
                if bytes[i] == b'\n' {
                    line += 1;
                    code.push('\n');
                }
                if bytes[i] == b'"' {
                    if !in_test && !cfg_test_pending {
                        literals.push((start_line, src[start..i].to_string()));
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
        } else {
            if !in_test
                && !cfg_test_pending
                && let Some((end, inner)) = match_cfg_test_attr(src, i)
            {
                let newlines = src[i..end].bytes().filter(|&b| b == b'\n').count();
                line += newlines;
                for _ in 0..newlines {
                    code.push('\n');
                }
                if inner {
                    break;
                }
                cfg_test_pending = true;
                cfg_test_pending_delims = 0;
                i = end;
                continue;
            }
            let ch = src[i..].chars().next().unwrap();
            if cfg_test_pending {
                match ch {
                    '(' | '[' => cfg_test_pending_delims += 1,
                    ')' | ']' => {
                        cfg_test_pending_delims = cfg_test_pending_delims.saturating_sub(1)
                    }
                    '{' if cfg_test_pending_delims == 0 => {
                        cfg_test_pending = false;
                        cfg_test_brace_depth = Some(1);
                    }
                    ';' if cfg_test_pending_delims == 0 => {
                        cfg_test_pending = false;
                    }
                    _ => {}
                }
                i += ch.len_utf8();
                continue;
            }
            if let Some(depth) = cfg_test_brace_depth {
                if ch == '{' {
                    cfg_test_brace_depth = Some(depth + 1);
                } else if ch == '}' {
                    cfg_test_brace_depth = if depth == 1 { None } else { Some(depth - 1) };
                }
                i += ch.len_utf8();
                continue;
            }
            code.push(ch);
            i += ch.len_utf8();
        }
    }
    (code, literals)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[test]
    fn same_seed_gives_same_stream_and_different_seeds_diverge() {
        let stream = |seed| {
            let mut rng = SeededRng::new(seed);
            (0..32).map(|_| rng.next_u64()).collect::<Vec<_>>()
        };
        assert_eq!(stream(7), stream(7));
        assert_ne!(stream(7), stream(8));
    }

    #[test]
    fn range_choose_and_bool_pct_stay_within_their_contracts() {
        let mut rng = SeededRng::new(1);
        for upper in [1, 2, 3, 7, 100, usize::MAX] {
            for _ in 0..200 {
                assert!(rng.range(upper) < upper);
            }
        }
        let mut hits = [0usize; 5];
        for _ in 0..5_000 {
            hits[rng.range(hits.len())] += 1;
        }
        assert!(hits.iter().all(|&h| h > 800), "skewed range: {hits:?}");

        let items = ["a", "b", "c"];
        for _ in 0..100 {
            assert!(items.contains(rng.choose(&items)));
        }

        assert!((0..500).all(|_| !rng.bool_pct(0)));
        assert!((0..500).all(|_| rng.bool_pct(100)));
        assert!((0..500).all(|_| rng.bool_pct(u8::MAX)));
        let half = (0..10_000).filter(|_| rng.bool_pct(50)).count();
        assert!(
            (4_500..5_500).contains(&half),
            "bool_pct(50) hit {half} of 10000"
        );
    }

    #[test]
    #[should_panic(expected = "non-empty range")]
    fn range_rejects_zero() {
        SeededRng::new(0).range(0);
    }

    #[test]
    #[should_panic(expected = "non-empty slice")]
    fn choose_rejects_empty_slice() {
        SeededRng::new(0).choose::<u8>(&[]);
    }

    #[test]
    fn shuffle_is_a_deterministic_permutation() {
        let shuffled = |seed| {
            let mut v: Vec<u32> = (0..50).collect();
            SeededRng::new(seed).shuffle(&mut v);
            v
        };
        let a = shuffled(3);
        assert_eq!(a, shuffled(3));
        assert_ne!(a, (0..50).collect::<Vec<_>>());
        let mut sorted = a.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..50).collect::<Vec<_>>());

        let mut empty: [u8; 0] = [];
        SeededRng::new(3).shuffle(&mut empty);
    }

    #[test]
    fn run_seeds_derives_stable_distinct_seeds_per_suite_and_honors_a_pinned_seed() {
        let collect = |suite: &str, iters, pinned| {
            let seen = RefCell::new(Vec::new());
            run_seeds(suite, iters, pinned, |seed, rng| {
                assert_eq!(rng.next_u64(), SeededRng::new(seed).next_u64());
                seen.borrow_mut().push(seed);
            });
            seen.into_inner()
        };
        let a = collect("suite-a", 16, None);
        assert_eq!(a.len(), 16);
        assert_eq!(a, collect("suite-a", 16, None));
        let mut unique = a.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 16);
        assert_ne!(a, collect("suite-b", 16, None));
        assert_eq!(collect("suite-a", 16, Some(0xBEEF)), vec![0xBEEF]);
    }

    #[test]
    fn run_seeds_rethrows_the_original_panic_message() {
        let caught = catch_unwind(|| {
            run_seeds("panics", 4, None, |_, rng| {
                assert!(rng.next_u64() == 0, "original assertion text");
            });
        })
        .expect_err("the failing iteration must propagate");
        let message = caught
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| caught.downcast_ref::<&str>().copied());
        assert_eq!(message, Some("original assertion text"));
    }

    #[test]
    fn parse_seed_accepts_decimal_and_hex() {
        assert_eq!(parse_seed("42"), Some(42));
        assert_eq!(parse_seed(" 0x00ff "), Some(255));
        assert_eq!(parse_seed("0XFF"), Some(255));
        assert_eq!(parse_seed("0x"), None);
        assert_eq!(parse_seed("-1"), None);
        assert_eq!(parse_seed("seed"), None);
    }

    #[test]
    fn lex_rust_production_skips_tests_comments_and_literals_and_tracks_lines() {
        let probe = r####"
// const IN_LINE_COMMENT: u8 = 0;
/* outer /* const NESTED_COMMENT: u8 = 0; */ still comment */
const A: &str = "const IN_STRING: u8 = 0; \" }";
const B: &str = r#"const IN_RAW: u8 = "0"; }"#;
const C: char = '{';
const D: char = '\'';
const E: char = '"';
const F: &[u8] = b"const IN_BYTES";
const G: &[u8] = br#"const IN_RAW_BYTES"#;
fn lifetimes<'a>(x: &'a str) -> &'a str { x }
#[cfg(test)]
mod tests {
    const IN_TEST_MOD: u8 = '}' as u8;
    fn f() { let _ = "in_test_lit }"; }
}
#[cfg(test)]
const IN_TEST_CONST: [u8; 2] = [0; 2];
#[cfg(all(test, feature = "x"))]
fn in_test_fn() -> u8 { const IN_TEST_FN: u8 = 0; IN_TEST_FN }
#[cfg(not(test))]
const NOT_TEST: u8 = 0;
pub(crate) const AFTER: &str = "after_lit";
"####;
        let (code, lits) = lex_rust_production(probe);
        let words: Vec<&str> = code
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .collect();
        let consts: Vec<&str> = words
            .windows(2)
            .filter(|pair| pair[0] == "const")
            .map(|pair| pair[1])
            .collect();
        assert_eq!(
            consts,
            ["A", "B", "C", "D", "E", "F", "G", "NOT_TEST", "AFTER"]
        );
        assert!(lits.iter().any(|(_, s)| s == "after_lit"));
        assert!(!lits.iter().any(|(_, s)| s.contains("in_test_lit")));
        let after_line = lits.iter().find(|(_, s)| s == "after_lit").map(|(l, _)| *l);
        assert_eq!(after_line, Some(23));

        let (inner_code, inner_lits) =
            lex_rust_production("#![cfg(test)]\nconst X: &str = \"hidden\";");
        assert!(inner_code.trim().is_empty());
        assert!(inner_lits.is_empty());
    }
}

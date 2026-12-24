//! Regular expressions a person types, for chapter-break rules and for Find & Replace. Both
//! compile under one set of limits and are refused in the same words.

use regex::{Regex, RegexBuilder};

use crate::error::{ErrorReason, PatternFault, SessionError};
use crate::policy::{MAX_REGEX_COMPILED_BYTES, MAX_REGEX_DFA_BYTES};

/// The byte `.` stops at, in place of a newline. Manuscript text never holds it, so a search can
/// put it where a line ends for the reader.
pub(crate) const LINE_END: u8 = b'\0';

/// Why a pattern does not compile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PatternError {
    /// Not a regular expression, with the engine's one-line account of the fault.
    Invalid(String),
    /// The compiled program passes [`MAX_REGEX_COMPILED_BYTES`].
    TooComplex,
}

pub(crate) fn compile(pattern: &str, case_sensitive: bool) -> Result<Regex, PatternError> {
    RegexBuilder::new(pattern)
        .case_insensitive(!case_sensitive)
        .line_terminator(LINE_END)
        .size_limit(MAX_REGEX_COMPILED_BYTES)
        .dfa_size_limit(MAX_REGEX_DFA_BYTES)
        .build()
        .map_err(PatternError::from)
}

impl From<regex::Error> for PatternError {
    /// The regex crate's own message draws the pattern with a caret under the fault across several
    /// lines. Only its closing `error:` line is kept.
    fn from(error: regex::Error) -> Self {
        if matches!(error, regex::Error::CompiledTooBig(_)) {
            return Self::TooComplex;
        }
        let full = error.to_string();
        let cause = full
            .lines()
            .rev()
            .find_map(|line| line.trim().strip_prefix("error:"))
            .map_or_else(|| full.lines().next().unwrap_or_default(), str::trim);
        Self::Invalid(cause.to_owned())
    }
}

impl From<PatternError> for SessionError {
    fn from(error: PatternError) -> Self {
        match error {
            PatternError::Invalid(cause) => Self::InvalidPattern(PatternFault(cause)),
            PatternError::TooComplex => Self::Rejected {
                reason: ErrorReason::PatternTooComplex,
                message: format!("pattern compiles past the {MAX_REGEX_COMPILED_BYTES}-byte limit"),
            },
        }
    }
}

impl PatternError {
    pub(crate) fn into_message(self) -> String {
        crate::error::format_error_chain(&SessionError::from(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyday_text_patterns_fit_the_limits_and_repetition_bombs_do_not() {
        for pattern in [
            r"\b(\w+)\s+(\w+)\s+(\w+)\s+(\w+)\s+(\w+)\s+(\w+)\b",
            r"\b\w{3,20}\b",
            r"(\p{Lu}\w+), (\p{Lu}\w+)",
            r"^.{1,500}$",
        ] {
            for case_sensitive in [true, false] {
                assert!(compile(pattern, case_sensitive).is_ok(), "{pattern}");
            }
        }
        for pattern in [r"(\w{1,100}){1,100}", r"(?:\w{100}){100}"] {
            let error = compile(pattern, true).unwrap_err();
            assert_eq!(error, PatternError::TooComplex, "{pattern}");
            let wire = SessionError::from(error).to_structured();
            assert_eq!(wire.reason, Some(ErrorReason::PatternTooComplex));
            assert_eq!(wire.limit, Some(MAX_REGEX_COMPILED_BYTES as u64));
            assert!(!wire.message.contains(pattern), "{}", wire.message);
        }
    }

    #[test]
    fn a_fault_is_named_in_one_line_without_the_pattern() {
        for (pattern, want) in [
            ("Chapter (", "unclosed group"),
            ("[a-", "unclosed character class"),
            ("a{2,1}", "invalid repetition count range"),
            ("*", "repetition operator missing expression"),
            (r"(\w+) \1", "backreferences are not supported"),
            ("(?=x)", "look-around"),
        ] {
            let PatternError::Invalid(cause) = compile(pattern, false).unwrap_err() else {
                panic!("{pattern} is not a regular expression");
            };
            assert!(cause.contains(want), "{pattern}: {cause}");
            assert!(
                !cause.contains(['\n', '^']) && !cause.contains(pattern),
                "{cause}"
            );
        }
    }
}

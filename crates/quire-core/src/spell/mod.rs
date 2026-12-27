//! Hunspell-compatible dictionary loading and print-prep word/artifact review.
//!
//! Designed for print readiness (`DA-09`): catches scan/OCR artifacts (`l0ve`, `1t`,
//! `para- graph`), ebook/source remnants (`etext`, `pgdp`, bare URLs), and words missing
//! from an installed Hunspell dictionary, grouped by unique spelling so recurring names
//! and archaic forms dismiss in one step.

pub mod dict;
pub mod review;
#[cfg(test)]
mod tests;

pub use dict::{
    DictionaryInfo, ExtractedDictionaryArchive, LoadedDictionary, NormalizedDictionaryFiles,
    admit_and_parse_dictionary, admit_and_parse_dictionary_archive, canonical_bounded_key,
    canonical_word_key, decode_hunspell_pair, extract_dictionary_from_zip,
    infer_language_tag_from_stem, normalize_accepted_word, reload_normalized_dictionary,
    validate_dictionary_id, validate_word_filter, verify_dictionary_digest,
};
pub use review::{
    WordOccurrenceItem, WordOccurrencesReport, WordReviewCategory, WordReviewGroup,
    WordReviewOptions, WordReviewReason, WordReviewReport, WordReviewSample, list_word_occurrences,
    review_words,
};

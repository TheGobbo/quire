//! The four parts of the round-trip guarantee, checked on one audited book. Each check returns
//! the violations it found, so a corpus run can list every book before failing.

use std::collections::BTreeSet;

use quire_core::testkit::book_diff::{Change, Feature};

use crate::audit::{Audit, warning_name};
use crate::limits::{Allowance, limits};
use crate::trip::{Chapters, Format};

/// One trip keeps everything the format holds, and names what it cannot hold.
pub fn one_trip_loses_only_what_the_format_cannot_hold(audit: &Audit) -> Vec<String> {
    let mut out = Vec::new();
    for trip in &audit.trips {
        for d in trip.exact.iter().take(5) {
            out.push(format!("{} first trip: {d}", trip.format.name()));
        }
        let shown: BTreeSet<String> = trip.warnings.iter().map(warning_name).collect();
        let allowed = limits(trip.format);
        for change in &trip.changes {
            match allowed.iter().find(|l| l.feature == change.feature) {
                None => out.push(format!(
                    "{}: {change} is not something the format drops",
                    trip.format.name()
                )),
                Some(l) => {
                    if let Allowance::Warned(kind) = l.allowance
                        && !shown.contains(kind)
                    {
                        out.push(format!(
                            "{}: {change} without the {kind} warning",
                            trip.format.name()
                        ));
                    }
                }
            }
        }
    }
    out
}

/// A second trip through the same format changes nothing.
pub fn second_trip_changes_nothing(audit: &Audit) -> Vec<String> {
    audit
        .trips
        .iter()
        .flat_map(|t| {
            t.drift
                .iter()
                .take(5)
                .map(move |d| format!("{} second trip: {d}", t.format.name()))
        })
        .collect()
}

/// A chain of formats loses no more than its weakest hop: each feature ends between the lowest
/// and highest count any one hop of the chain gives on its own.
pub fn chains_lose_no_more_than_their_weakest_hop(audit: &Audit) -> Vec<String> {
    let mut out = Vec::new();
    for chain in &audit.chains {
        let hops: Vec<_> = audit
            .trips
            .iter()
            .filter(|t| chain.formats.contains(&t.format))
            .collect();
        if hops.len() != distinct(chain.formats) {
            continue;
        }
        for change in &chain.changes {
            // Each hop's own change, so a feature counted by value is measured as kept values.
            let singles = hops.iter().map(|t| {
                t.changes
                    .iter()
                    .find(|c| c.feature == change.feature)
                    .map_or(change.before, |c| c.after)
            });
            let (low, high) = singles.fold((usize::MAX, 0), |(lo, hi), n| (lo.min(n), hi.max(n)));
            if change.after < low || change.after > high {
                out.push(format!(
                    "chain {}: {change}, single trips give {low}..={high}",
                    chain_name(chain.formats)
                ));
            }
        }
    }
    out
}

/// Replacing the manuscript with Quire's own export keeps settings, pictures and captions,
/// changes only what one trip through that format changes, and asks nothing. The one exception
/// is a question about a container (lost, or renamed), after a trip that warned it flattened
/// nesting. This holds for the default
/// export too, which leaves out chapters left out of print: Replace keeps those chapters, still
/// left out.
pub fn replacing_with_own_export_keeps_the_book(audit: &Audit) -> Vec<String> {
    let mut out = Vec::new();
    for r in &audit.replaced {
        let name = match r.chapters {
            Chapters::All => r.format.name().to_string(),
            Chapters::Printed => format!("{} printed only", r.format.name()),
        };
        let flattened = audit.trips.iter().any(|t| {
            t.format == r.format
                && t.changes.iter().any(|c| {
                    c.feature == Feature::NestedNode
                        && limits(r.format).iter().any(|l| {
                            l.feature == c.feature && matches!(l.allowance, Allowance::Warned(_))
                        })
                })
        });
        for q in &r.questions {
            out.push(format!("replace {name}: asks {q}"));
        }
        if !flattened {
            for q in &r.container_questions {
                out.push(format!("replace {name}: asks {q}"));
            }
        }
        for s in &r.settings_lost {
            out.push(format!("replace {name}: loses {s}"));
        }
        let trip: Vec<&Change> = audit
            .trips
            .iter()
            .filter(|t| t.format == r.format)
            .flat_map(|t| &t.changes)
            .collect();
        let settings: BTreeSet<Feature> = limits(r.format)
            .iter()
            .filter(|l| l.allowance == Allowance::QuireSetting)
            .map(|l| l.feature)
            .collect();
        // Replace keeps chapters the default export left out, so when it kept any, a feature the
        // trip dropped may keep part of its count: it lands between the book's count and the
        // trip's. Otherwise the replacement loses exactly what the trip loses.
        for change in &r.changes {
            let explained = trip.iter().any(|t| {
                t.feature == change.feature
                    && t.before == change.before
                    && if r.excluded_chapters_kept > 0 {
                        (t.after.min(t.before)..=t.after.max(t.before)).contains(&change.after)
                    } else {
                        t.after == change.after
                    }
            });
            if settings.contains(&change.feature) || !explained {
                out.push(format!("replace {name}: {change}"));
            }
        }
    }
    out
}

/// Every declared limit still happens on a book that holds every feature.
pub fn every_limit_still_happens(audit: &Audit) -> Vec<String> {
    let mut out = Vec::new();
    for trip in &audit.trips {
        for l in limits(trip.format) {
            if !trip.changes.iter().any(|c| c.feature == l.feature) {
                out.push(format!(
                    "{}: {} is listed as dropped but came through",
                    trip.format.name(),
                    l.feature
                ));
            }
        }
    }
    out
}

pub fn failures(audit: &Audit) -> Vec<String> {
    audit.failures.clone()
}

fn distinct(formats: &[Format]) -> usize {
    let mut seen: Vec<Format> = Vec::new();
    for f in formats {
        if !seen.contains(f) {
            seen.push(*f);
        }
    }
    seen.len()
}

pub fn chain_name(formats: &[Format]) -> String {
    formats
        .iter()
        .map(|f| f.name())
        .collect::<Vec<_>>()
        .join(">")
}

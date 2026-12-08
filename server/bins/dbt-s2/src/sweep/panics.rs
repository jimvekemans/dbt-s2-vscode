//! The panics a sweep catches: where in the source of dbt S2 they happen and what was
//! asked, never what they said. A panic message can quote the text of the project.

use std::collections::BTreeMap;
use std::sync::Mutex;

use super::place::Place;
use super::tally::Kind;

/// A location in the source code of dbt S2 or of a library it uses.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PanicSite {
    pub file: String,
    pub line: u32,
    pub column: u32,
}

static SITES: Mutex<Vec<PanicSite>> = Mutex::new(Vec::new());

fn lock() -> std::sync::MutexGuard<'static, Vec<PanicSite>> {
    SITES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// From here on a panic prints nothing and leaves its location.
pub fn count_panics_quietly() {
    std::panic::set_hook(Box::new(|info| {
        let site = match info.location() {
            Some(found) => PanicSite {
                file: found.file().to_string(),
                line: found.line(),
                column: found.column(),
            },
            None => PanicSite {
                file: "unknown".to_string(),
                line: 0,
                column: 0,
            },
        };
        record(site);
    }));
}

fn record(site: PanicSite) {
    lock().push(site);
}

pub fn count_caught() -> usize {
    lock().len()
}

/// The panics caught after the first `before`, and how many have been caught.
pub fn take_since(before: usize) -> (usize, Vec<PanicSite>) {
    let sites = lock();
    (sites.len(), sites[before.min(sites.len())..].to_vec())
}

/// A site and what was asked when it was reached, counted. `request` and `place` are
/// `None` for a panic no request was waiting for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PanicGroup {
    pub request: Option<Kind>,
    pub site: PanicSite,
    pub place: Option<Place>,
    pub count: u64,
}

/// What the sweep has caught so far, by request, site and place.
#[derive(Debug, Default)]
pub struct PanicLog {
    groups: BTreeMap<(Option<Kind>, PanicSite, Option<Place>), u64>,
    /// Ranges of the caught panics a request was waiting for.
    claimed: Vec<std::ops::Range<usize>>,
}

impl PanicLog {
    /// Takes the panics caught since `before` as those of one request; how many.
    pub fn claim(&mut self, before: usize, request: Kind, place: Option<Place>) -> u64 {
        let (end, sites) = take_since(before);
        self.claimed.push(before.min(end)..end);
        for site in sites {
            *self.groups.entry((Some(request), site, place)).or_default() += 1;
        }
        (end - before.min(end)) as u64
    }

    /// Every group, those of panics no request was waiting for last.
    pub fn find_groups(&self) -> Vec<PanicGroup> {
        let (_, sites) = take_since(0);
        let mut groups: BTreeMap<(Option<Kind>, PanicSite, Option<Place>), u64> =
            self.groups.clone();
        for (at, site) in sites.into_iter().enumerate() {
            if !self.claimed.iter().any(|range| range.contains(&at)) {
                *groups.entry((None, site, None)).or_default() += 1;
            }
        }
        let mut found: Vec<PanicGroup> = groups
            .into_iter()
            .map(|((request, site, place), count)| PanicGroup {
                request,
                site,
                place,
                count,
            })
            .collect();
        found.sort_by_key(|group| (group.request.is_none(), group.request));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::super::place::Context;
    use super::super::sample::FileKind;
    use super::*;

    fn site(line: u32) -> PanicSite {
        PanicSite {
            file: "crates/s2-complete/src/jinja.rs".to_string(),
            line,
            column: 7,
        }
    }

    /// The only test that writes the process-wide list.
    #[test]
    fn panics_are_grouped_by_request_site_and_place_and_the_unclaimed_are_outside() {
        let place = Place::At {
            file: FileKind::Model,
            context: Context::String,
            non_ascii_line: true,
        };
        let mut log = PanicLog::default();
        let start = count_caught();
        record(site(10));
        record(site(10));
        record(site(20));
        assert_eq!(log.claim(start, Kind::Completion, Some(place)), 3);
        assert_eq!(log.claim(count_caught(), Kind::Hover, Some(place)), 0);
        let before_other = count_caught();
        record(site(10));
        assert_eq!(log.claim(before_other, Kind::SignatureHelp, None), 1);
        record(site(30));

        let found = log.find_groups();
        let group = |request, line, place, count| PanicGroup {
            request,
            site: site(line),
            place,
            count,
        };
        assert_eq!(
            found,
            vec![
                group(Some(Kind::Completion), 10, Some(place), 2),
                group(Some(Kind::Completion), 20, Some(place), 1),
                group(Some(Kind::SignatureHelp), 10, None, 1),
                group(None, 30, None, 1),
            ]
        );
    }

    #[test]
    fn a_count_from_before_the_start_takes_nothing_and_does_not_fail() {
        let (_, sites) = take_since(usize::MAX);
        assert!(sites.is_empty());
    }
}

//! The numbers of a sweep: the table and the totals as text, or the same as JSON.

use std::time::Duration;

use serde_json::{Map, Value, json};

use super::panics::PanicGroup;
use super::place::Place;
use super::sample::FileKind;
use super::tally::{Kind, Tallies, Tally, find_percentile};

/// How long each one-character edit of the largest model took to give diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub struct EditTimes {
    pub bytes: u64,
    /// Edits sent; `times` holds those that were answered.
    pub runs: usize,
    pub times: Vec<Duration>,
}

impl EditTimes {
    pub fn find_median(&self) -> Duration {
        find_percentile(&self.times, 50)
    }

    pub fn find_fastest(&self) -> Duration {
        self.times.iter().copied().min().unwrap_or_default()
    }

    pub fn find_slowest(&self) -> Duration {
        self.times.iter().copied().max().unwrap_or_default()
    }
}

pub struct Report {
    pub seed: u64,
    pub positions: usize,
    pub models: u32,
    pub columns: u32,
    pub indexing: Duration,
    /// In KiB; `None` where the system does not say.
    pub peak_after_indexing: Option<u64>,
    pub peak_at_end: Option<u64>,
    pub files_in_project: Vec<(FileKind, usize)>,
    pub files_swept: usize,
    pub positions_by_kind: Vec<(FileKind, usize)>,
    pub tallies: Tallies,
    /// `None` when the project has no SQL file to edit.
    pub edit: Option<EditTimes>,
    /// Panics caught while no request was waiting.
    pub panics_outside_requests: u64,
    /// Every panic caught: where it happened, and what was asked.
    pub panic_groups: Vec<PanicGroup>,
    /// Why the sweep ended before it was done, in words.
    pub stopped: Option<&'static str>,
}

impl Report {
    /// Error responses, panics, requests nobody answered, and a sweep that stopped early.
    pub fn count_failures(&self) -> u64 {
        let total = self.tallies.find_total();
        let stopped = u64::from(self.stopped.is_some());
        total.errors
            + total.panics
            + total.timeouts
            + self.panics_outside_requests
            + stopped
    }
}

/// The peak resident memory of this process in KiB, from the text of
/// `/proc/self/status`.
pub fn read_peak_memory(status: &str) -> Option<u64> {
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?;
    line.split_whitespace().next()?.parse().ok()
}

pub fn find_peak_memory() -> Option<u64> {
    read_peak_memory(&std::fs::read_to_string("/proc/self/status").ok()?)
}

fn milliseconds(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

fn describe_memory(kib: Option<u64>) -> String {
    match kib {
        Some(kib) => format!("{:.1} MiB", kib as f64 / 1024.0),
        None => "not measured".to_string(),
    }
}

fn describe_counts(counts: &[(FileKind, usize)]) -> String {
    let shown: Vec<String> = counts
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(kind, count)| format!("{} {count}", kind.name()))
        .collect();
    match shown.is_empty() {
        true => "none".to_string(),
        false => shown.join(", "),
    }
}

const NAME_WIDTH: usize = 19;

fn describe_row(name: &str, tally: &Tally) -> String {
    format!(
        "{name:<NAME_WIDTH$}  {:>6}  {:>8}  {:>6}  {:>7}  {:>6}  {:>6}  {:>8}  {:>9.2}  {:>9.2}  {:>9.2}",
        tally.sent,
        tally.answered,
        tally.empty,
        tally.refused,
        tally.errors,
        tally.panics,
        tally.timeouts,
        milliseconds(tally.find_median()),
        milliseconds(tally.find_p95()),
        milliseconds(tally.find_slowest()),
    )
}

fn describe_header() -> String {
    format!(
        "{:<NAME_WIDTH$}  {:>6}  {:>8}  {:>6}  {:>7}  {:>6}  {:>6}  {:>8}  {:>9}  {:>9}  {:>9}",
        "request",
        "sent",
        "answered",
        "empty",
        "refused",
        "errors",
        "panics",
        "timeouts",
        "p50 ms",
        "p95 ms",
        "max ms",
    )
}

fn describe_panic(group: &PanicGroup) -> String {
    let request = group.request.map_or("outside a request", Kind::name);
    let place = group.place.map_or(String::new(), |place| {
        format!(", asked at {}", place.describe())
    });
    format!(
        "  {request} at {}:{}:{}{place}: {}",
        group.site.file, group.site.line, group.site.column, group.count
    )
}

pub fn render_report(report: &Report) -> String {
    let mut lines = vec![
        format!(
            "sweep: {} positions over {} files, seed {}",
            report.positions, report.files_swept, report.seed
        ),
        format!(
            "files in the project: {}",
            describe_counts(&report.files_in_project)
        ),
        format!(
            "positions by file: {}",
            describe_counts(&report.positions_by_kind)
        ),
        format!(
            "indexing: {:.2} s, {} models, {} columns",
            report.indexing.as_secs_f64(),
            report.models,
            report.columns
        ),
        format!(
            "peak memory: {} after indexing, {} at the end",
            describe_memory(report.peak_after_indexing),
            describe_memory(report.peak_at_end)
        ),
        String::new(),
        describe_header(),
    ];
    for kind in Kind::ALL {
        lines.push(describe_row(kind.name(), &report.tallies.find(kind)));
    }
    lines.push(describe_row("total", &report.tallies.find_total()));
    if !report.panic_groups.is_empty() {
        lines.push(String::new());
        lines.push("panics, where in the source and what was asked:".to_string());
        lines.extend(report.panic_groups.iter().map(describe_panic));
    }
    lines.push(String::new());
    lines.push(match &report.edit {
        Some(edit) => format!(
            "one-character edit to fresh diagnostics, largest model of {:.1} KiB: median {:.2} ms, fastest {:.2} ms, slowest {:.2} ms ({} of {} answered)",
            edit.bytes as f64 / 1024.0,
            milliseconds(edit.find_median()),
            milliseconds(edit.find_fastest()),
            milliseconds(edit.find_slowest()),
            edit.times.len(),
            edit.runs,
        ),
        None => "one-character edit to fresh diagnostics: no SQL file to edit".to_string(),
    });
    lines.push(format!(
        "panics caught outside a request: {}",
        report.panics_outside_requests
    ));
    if let Some(why) = report.stopped {
        lines.push(format!("stopped early: {why}"));
    }
    lines.join("\n") + "\n"
}

fn round(milliseconds: f64) -> f64 {
    (milliseconds * 1000.0).round() / 1000.0
}

fn tally_to_json(name: &str, tally: &Tally) -> Value {
    json!({
        "request": name,
        "sent": tally.sent,
        "answered": tally.answered,
        "empty": tally.empty,
        "refused": tally.refused,
        "errors": tally.errors,
        "panics": tally.panics,
        "timeouts": tally.timeouts,
        "p50_ms": round(milliseconds(tally.find_median())),
        "p95_ms": round(milliseconds(tally.find_p95())),
        "max_ms": round(milliseconds(tally.find_slowest())),
    })
}

fn panic_to_json(group: &PanicGroup) -> Value {
    let (file_kind, context, non_ascii_line) = match group.place {
        Some(Place::At {
            file,
            context,
            non_ascii_line,
        }) => (
            Some(file.name()),
            Some(context.name()),
            Some(non_ascii_line),
        ),
        Some(Place::File(file)) => (Some(file.name()), None, None),
        None => (None, None, None),
    };
    json!({
        "request": group.request.map(Kind::name),
        "source_file": group.site.file,
        "line": group.site.line,
        "column": group.site.column,
        "file_kind": file_kind,
        "context": context,
        "non_ascii_line": non_ascii_line,
        "count": group.count,
    })
}

fn counts_to_json(counts: &[(FileKind, usize)]) -> Value {
    let fields: Map<String, Value> = counts
        .iter()
        .map(|(kind, count)| (kind.name().to_string(), json!(count)))
        .collect();
    Value::Object(fields)
}

pub fn report_to_json(report: &Report) -> Value {
    let requests: Vec<Value> = Kind::ALL
        .iter()
        .map(|kind| tally_to_json(kind.name(), &report.tallies.find(*kind)))
        .collect();
    let edit = report.edit.as_ref().map(|edit| {
        json!({
            "model_bytes": edit.bytes,
            "runs": edit.runs,
            "answered": edit.times.len(),
            "median_ms": round(milliseconds(edit.find_median())),
            "fastest_ms": round(milliseconds(edit.find_fastest())),
            "slowest_ms": round(milliseconds(edit.find_slowest())),
        })
    });
    json!({
        "seed": report.seed,
        "positions": report.positions,
        "files_swept": report.files_swept,
        "files_in_project": counts_to_json(&report.files_in_project),
        "positions_by_file": counts_to_json(&report.positions_by_kind),
        "models": report.models,
        "columns": report.columns,
        "indexing_ms": round(milliseconds(report.indexing)),
        "peak_memory_kib_after_indexing": report.peak_after_indexing,
        "peak_memory_kib_at_end": report.peak_at_end,
        "requests": requests,
        "total": tally_to_json("total", &report.tallies.find_total()),
        "edit_to_diagnostics": edit,
        "panics_outside_requests": report.panics_outside_requests,
        "panic_places": report.panic_groups.iter().map(panic_to_json).collect::<Vec<_>>(),
        "stopped": report.stopped,
    })
}

#[cfg(test)]
mod tests {
    use super::super::panics::PanicSite;
    use super::super::place::Context;
    use super::super::tally::Outcome;
    use super::*;

    fn sample() -> Report {
        let mut tallies = Tallies::default();
        let milliseconds = Duration::from_millis;
        tallies.record(Kind::Hover, Outcome::Answered, milliseconds(2));
        tallies.record(Kind::Hover, Outcome::Empty, milliseconds(4));
        tallies.record(Kind::Hover, Outcome::Error, milliseconds(6));
        tallies.record(Kind::Completion, Outcome::Panic, milliseconds(8));
        tallies.record(Kind::Completion, Outcome::Timeout, Duration::ZERO);
        tallies.record(Kind::PrepareRename, Outcome::Refused, milliseconds(1));
        Report {
            seed: 3,
            positions: 6,
            models: 12,
            columns: 340,
            indexing: Duration::from_millis(2500),
            peak_after_indexing: Some(2048),
            peak_at_end: None,
            files_in_project: vec![(FileKind::Model, 9), (FileKind::Yaml, 2)],
            files_swept: 4,
            positions_by_kind: vec![(FileKind::Model, 4), (FileKind::Yaml, 1)],
            tallies,
            edit: Some(EditTimes {
                bytes: 4096,
                runs: 5,
                times: [100, 300, 200, 400].map(Duration::from_millis).to_vec(),
            }),
            panics_outside_requests: 1,
            panic_groups: vec![
                PanicGroup {
                    request: Some(Kind::Completion),
                    site: PanicSite {
                        file: "crates/s2-complete/src/jinja.rs".to_string(),
                        line: 61,
                        column: 24,
                    },
                    place: Some(Place::At {
                        file: FileKind::Model,
                        context: Context::Comment,
                        non_ascii_line: true,
                    }),
                    count: 3,
                },
                PanicGroup {
                    request: Some(Kind::Diagnostics),
                    site: PanicSite {
                        file: "crates/s2-lsp/src/worker.rs".to_string(),
                        line: 5,
                        column: 9,
                    },
                    place: Some(Place::File(FileKind::Macro)),
                    count: 1,
                },
                PanicGroup {
                    request: None,
                    site: PanicSite {
                        file: "crates/s2-lsp/src/buffer.rs".to_string(),
                        line: 7,
                        column: 1,
                    },
                    place: None,
                    count: 1,
                },
            ],
            stopped: None,
        }
    }

    #[test]
    fn the_peak_is_read_from_the_status_text_in_kib() {
        let status = "Name:\tdbt-s2\nVmPeak:\t  900000 kB\nVmHWM:\t  123456 kB\nVmRSS:\t 100 kB\n";
        assert_eq!(read_peak_memory(status), Some(123_456));
        assert_eq!(read_peak_memory("Name:\tdbt-s2\n"), None);
        assert_eq!(read_peak_memory("VmHWM:\tmany kB\n"), None);
    }

    #[test]
    fn this_process_has_a_peak() {
        assert!(find_peak_memory().is_some_and(|kib| kib > 0));
    }

    #[test]
    fn the_table_has_a_row_per_kind_and_a_total() {
        let text = render_report(&sample());
        for kind in Kind::ALL {
            let row = text
                .lines()
                .find(|line| line.starts_with(kind.name()))
                .unwrap_or_else(|| panic!("no row for {}\n{text}", kind.name()));
            let columns: Vec<&str> = row[NAME_WIDTH..].split_whitespace().collect();
            assert_eq!(columns.len(), 10, "{row}");
        }
        let hover = text.lines().find(|line| line.starts_with("hover")).unwrap();
        let columns: Vec<&str> = hover[NAME_WIDTH..].split_whitespace().collect();
        assert_eq!(
            columns,
            ["3", "1", "1", "0", "1", "0", "0", "4.00", "6.00", "6.00"]
        );
        let total = text.lines().find(|line| line.starts_with("total")).unwrap();
        let columns: Vec<&str> = total[NAME_WIDTH..].split_whitespace().collect();
        assert_eq!(
            columns,
            ["6", "1", "1", "1", "1", "1", "1", "4.00", "8.00", "8.00"]
        );
    }

    #[test]
    fn the_text_says_what_was_swept_and_how_it_went() {
        let text = render_report(&sample());
        for expected in [
            "sweep: 6 positions over 4 files, seed 3",
            "files in the project: model 9, yaml 2",
            "positions by file: model 4, yaml 1",
            "indexing: 2.50 s, 12 models, 340 columns",
            "peak memory: 2.0 MiB after indexing, not measured at the end",
            "largest model of 4.0 KiB: median 200.00 ms, fastest 100.00 ms, slowest 400.00 ms (4 of 5 answered)",
            "panics caught outside a request: 1",
        ] {
            assert!(text.contains(expected), "{expected}\n{text}");
        }
    }

    #[test]
    fn the_panics_follow_the_table_with_where_and_what_was_asked() {
        let text = render_report(&sample());
        let table_end = text.find("\ntotal").unwrap();
        let panics = text.find("\npanics, where in the source").unwrap();
        assert!(table_end < panics, "{text}");
        for expected in [
            "  completion at crates/s2-complete/src/jinja.rs:61:24, asked at model, comment, non-ASCII line: 3",
            "  diagnostics at crates/s2-lsp/src/worker.rs:5:9, asked at macro, whole file: 1",
            "  outside a request at crates/s2-lsp/src/buffer.rs:7:1: 1",
        ] {
            assert!(
                text.lines().any(|line| line == expected),
                "{expected}\n{text}"
            );
        }
        let mut quiet = sample();
        quiet.panic_groups.clear();
        assert!(!render_report(&quiet).contains("panics, where"));
    }

    #[test]
    fn the_json_names_each_panic_place() {
        let json = report_to_json(&sample());
        let places = json["panic_places"].as_array().unwrap();
        assert_eq!(places.len(), 3);
        assert_eq!(
            places[0],
            json!({
                "request": "completion",
                "source_file": "crates/s2-complete/src/jinja.rs",
                "line": 61,
                "column": 24,
                "file_kind": "model",
                "context": "comment",
                "non_ascii_line": true,
                "count": 3,
            })
        );
        assert_eq!(places[1]["file_kind"], "macro");
        assert_eq!(places[1]["context"], Value::Null);
        assert_eq!(places[2]["request"], Value::Null);
        assert_eq!(places[2]["file_kind"], Value::Null);
    }

    #[test]
    fn the_json_holds_the_same_numbers() {
        let json = report_to_json(&sample());
        assert_eq!(json["seed"], 3);
        assert_eq!(json["indexing_ms"], 2500.0);
        assert_eq!(json["peak_memory_kib_after_indexing"], 2048);
        assert_eq!(json["peak_memory_kib_at_end"], Value::Null);
        assert_eq!(json["files_in_project"]["model"], 9);
        assert_eq!(json["positions_by_file"]["yaml"], 1);
        let requests = json["requests"].as_array().unwrap();
        assert_eq!(requests.len(), Kind::ALL.len());
        let hover = &requests[0];
        assert_eq!(hover["request"], "hover");
        assert_eq!(hover["sent"], 3);
        assert_eq!(hover["errors"], 1);
        assert_eq!(hover["p50_ms"], 4.0);
        assert_eq!(json["total"]["sent"], 6);
        assert_eq!(json["total"]["timeouts"], 1);
        assert_eq!(json["total"]["refused"], 1);
        assert_eq!(hover["refused"], 0);
        assert_eq!(json["edit_to_diagnostics"]["median_ms"], 200.0);
        assert_eq!(json["edit_to_diagnostics"]["answered"], 4);
        assert_eq!(json["panics_outside_requests"], 1);
        assert_eq!(json["stopped"], Value::Null);
    }

    #[test]
    fn failures_are_errors_panics_timeouts_and_a_sweep_that_stopped() {
        let mut report = sample();
        assert_eq!(report.count_failures(), 1 + 1 + 1 + 1);
        report.tallies = Tallies::default();
        report.panics_outside_requests = 0;
        assert_eq!(report.count_failures(), 0);
        report.stopped = Some("the server ended");
        assert_eq!(report.count_failures(), 1);
        assert!(render_report(&report).contains("stopped early: the server ended"));
        assert_eq!(report_to_json(&report)["stopped"], "the server ended");
    }
}

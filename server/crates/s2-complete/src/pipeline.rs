//! Completion in a `CREATE PIPELINE` statement: the clause words that fit the place and,
//! in a list of columns, the columns of the target table. Goldens:
//! `fixtures/edit/goldens/procedures.md`, section `completion`.

use s2_sql::{PipelinePlace, TargetKind, TextSpan, read_routine_file};

use crate::sql::{gather_sql_candidates, locate_sql_cursor};
use crate::{
    Candidate, CandidateKind, CompletionList, InsertFormat, NextList, Subject, World,
};

/// The cursor in a pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineCursor {
    /// The word being typed.
    pub typed: TextSpan,
    pub place: PipelinePlace,
    /// The target table as SQL writes it, when the pipeline names one.
    pub table: Option<String>,
}

/// `text` has its Jinja blanked, so that offsets stay offsets.
pub fn locate_pipeline_cursor(text: &str, offset: usize) -> Option<PipelineCursor> {
    let file = read_routine_file(text);
    let pipeline = file.pipelines().find(|pipeline| {
        pipeline.reach.start <= offset && offset <= pipeline.reach.end
    })?;
    let place = pipeline.find_place(text, offset)?;
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
        .last()
        .map_or(offset, |(at, _)| at);
    let table = pipeline
        .target
        .as_ref()
        .filter(|target| target.kind == TargetKind::Table)
        .map(|target| {
            target
                .name
                .split('.')
                .map(|part| format!("`{}`", part.replace('`', "``")))
                .collect::<Vec<_>>()
                .join(".")
        });
    Some(PipelineCursor {
        typed: TextSpan::new(start, offset),
        place,
        table,
    })
}

struct Word {
    label: &'static str,
    grey: &'static str,
    insert: &'static str,
    /// Written already: the word is not offered again.
    hidden_by: &'static [&'static str],
}

const OPTION: &str = "pipeline option";

/// Between the source and `INTO`, the likeliest first.
const AFTER_SOURCE: &[Word] = &[
    Word {
        label: "into table",
        grey: "keyword",
        insert: "into table $1",
        hidden_by: &[],
    },
    Word {
        label: "into procedure",
        grey: "keyword",
        insert: "into procedure $1",
        hidden_by: &[],
    },
    Word {
        label: "batch_interval",
        grey: OPTION,
        insert: "batch_interval $1",
        hidden_by: &["BATCH_INTERVAL"],
    },
    Word {
        label: "max_partitions_per_batch",
        grey: OPTION,
        insert: "max_partitions_per_batch $1",
        hidden_by: &["MAX_PARTITIONS_PER_BATCH"],
    },
    Word {
        label: "max_retries_per_batch_partition",
        grey: OPTION,
        insert: "max_retries_per_batch_partition $1",
        hidden_by: &["MAX_RETRIES_PER_BATCH_PARTITION"],
    },
    Word {
        label: "max_offsets_per_batch_partition",
        grey: OPTION,
        insert: "max_offsets_per_batch_partition $1",
        hidden_by: &["MAX_OFFSETS_PER_BATCH_PARTITION"],
    },
    Word {
        label: "replace",
        grey: "keyword",
        insert: "replace",
        hidden_by: &["REPLACE", "IGNORE", "SKIP"],
    },
    Word {
        label: "ignore",
        grey: "keyword",
        insert: "ignore",
        hidden_by: &["REPLACE", "IGNORE", "SKIP"],
    },
    Word {
        label: "skip duplicate key errors",
        grey: "keyword",
        insert: "skip duplicate key errors",
        hidden_by: &["REPLACE", "IGNORE", "SKIP"],
    },
    Word {
        label: "skip all errors",
        grey: "keyword",
        insert: "skip all errors",
        hidden_by: &["REPLACE", "IGNORE", "SKIP"],
    },
];

/// After the target table.
const AFTER_TARGET: &[Word] = &[
    Word {
        label: "format json",
        grey: "keyword",
        insert: "format json",
        hidden_by: &["FORMAT"],
    },
    Word {
        label: "format avro",
        grey: "keyword",
        insert: "format avro",
        hidden_by: &["FORMAT"],
    },
    Word {
        label: "format parquet",
        grey: "keyword",
        insert: "format parquet",
        hidden_by: &["FORMAT"],
    },
    Word {
        label: "fields terminated by",
        grey: "keyword",
        insert: "fields terminated by '$1'",
        hidden_by: &["FIELDS"],
    },
    Word {
        label: "lines terminated by",
        grey: "keyword",
        insert: "lines terminated by '$1'",
        hidden_by: &["LINES"],
    },
    Word {
        label: "ignore lines",
        grey: "keyword",
        insert: "ignore $1 lines",
        hidden_by: &["IGNORE"],
    },
    Word {
        label: "set",
        grey: "keyword",
        insert: "set $1 = $2",
        hidden_by: &["SET"],
    },
    Word {
        label: "on duplicate key update",
        grey: "keyword",
        insert: "on duplicate key update $1 = $2",
        hidden_by: &["ON"],
    },
];

pub(crate) fn gather_pipeline_candidates(
    cursor: &PipelineCursor,
    world: &World,
) -> CompletionList {
    let items = match &cursor.place {
        PipelinePlace::Options { written } => {
            gather_words(cursor, AFTER_SOURCE, written)
        }
        PipelinePlace::AfterTarget { written } => {
            gather_words(cursor, AFTER_TARGET, written)
        }
        PipelinePlace::Column { written } => gather_columns(cursor, written, world),
    };
    CompletionList::of(items, String::new)
}

fn gather_words(
    cursor: &PipelineCursor,
    words: &[Word],
    written: &[String],
) -> Vec<Candidate> {
    words
        .iter()
        .filter(|word| {
            !word
                .hidden_by
                .iter()
                .any(|hiding| written.iter().any(|found| found == hiding))
        })
        .map(|word| Candidate {
            label: word.label.to_string(),
            grey: word.grey.to_string(),
            insert: word.insert.to_string(),
            format: InsertFormat::of(CandidateKind::Keyword, word.insert),
            replaces: cursor.typed,
            filter: word.label.to_string(),
            rank: 0,
            kind: CandidateKind::Keyword,
            next: NextList::Stays,
            subject: Subject::Keyword {
                word: word.label.to_string(),
            },
        })
        .collect()
}

/// The columns of the target as a query that reads it would be offered them.
fn gather_columns(
    cursor: &PipelineCursor,
    written: &[String],
    world: &World,
) -> Vec<Candidate> {
    let Some(table) = &cursor.table else {
        return Vec::new();
    };
    let sql = format!("select  from {table}");
    let query = locate_sql_cursor(&sql, "select ".len(), world);
    gather_sql_candidates(&query, world)
        .items
        .into_iter()
        .filter(|item| item.kind == CandidateKind::Column)
        .filter(|item| !written.contains(&item.label.to_lowercase()))
        .map(|mut item| {
            item.replaces = cursor.typed;
            item
        })
        .collect()
}

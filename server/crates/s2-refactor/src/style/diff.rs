//! The difference between a file and the text the style rules made of it, as edits of
//! whole lines: what the preview shows, and what is applied.

use s2_sql::TextSpan;

/// Lines of the old text, from `old` bytes, replaced by `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hunk {
    pub old: TextSpan,
    pub text: String,
}

/// The longest stretch, in lines, that is compared line by line; a longer one is one
/// hunk. A stretch is what lies between two lines that stay as they are.
const MOST_LINES_COMPARED: usize = 4000;

pub(crate) fn diff_lines(old: &str, new: &str) -> Vec<Hunk> {
    let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = new.split_inclusive('\n').collect();
    let offsets = line_offsets(&old_lines);
    let shared_start = old_lines
        .iter()
        .zip(&new_lines)
        .take_while(|(left, right)| left == right)
        .count();
    let room = old_lines.len().min(new_lines.len()) - shared_start;
    let shared_end = old_lines
        .iter()
        .rev()
        .zip(new_lines.iter().rev())
        .take(room)
        .take_while(|(left, right)| left == right)
        .count();
    let old_middle = shared_start..old_lines.len() - shared_end;
    let new_middle = shared_start..new_lines.len() - shared_end;
    if old_middle.is_empty() && new_middle.is_empty() {
        return Vec::new();
    }
    let matches =
        longest_common_lines(&old_lines, &new_lines, &old_middle, &new_middle);
    let mut hunks = Vec::new();
    let (mut old_at, mut new_at) = (old_middle.start, new_middle.start);
    let ends = matches
        .into_iter()
        .chain(std::iter::once((old_middle.end, new_middle.end)));
    for (old_match, new_match) in ends {
        let (old_count, new_count) = (old_match - old_at, new_match - new_at);
        if old_count == new_count && old_count > 1 {
            // Lines that change one for one are one edit each: the preview shows them apart.
            for step in 0..old_count {
                let (from, to) = (old_at + step, new_at + step);
                if old_lines[from] != new_lines[to] {
                    hunks.push(Hunk {
                        old: TextSpan::new(offsets[from], offsets[from + 1]),
                        text: new_lines[to].to_string(),
                    });
                }
            }
        } else if old_count > 0 || new_count > 0 {
            hunks.push(Hunk {
                old: TextSpan::new(offsets[old_at], offsets[old_match]),
                text: new_lines[new_at..new_match].concat(),
            });
        }
        (old_at, new_at) = (old_match + 1, new_match + 1);
    }
    hunks
}

/// Where each line starts, and where the text ends.
fn line_offsets(lines: &[&str]) -> Vec<usize> {
    let mut offsets = vec![0];
    for line in lines {
        offsets.push(offsets.last().copied().unwrap_or_default() + line.len());
    }
    offsets
}

/// The pairs of lines, one of each text, that stay in the longest run of lines the
/// two share in order. The lines that are alone in both texts and keep their order
/// stay, and what lies between two of them is compared on its own: a few changed lines
/// among thousands cost a few small tables, not one of the size of the file.
fn longest_common_lines<'a>(
    old: &[&'a str],
    new: &[&'a str],
    old_middle: &std::ops::Range<usize>,
    new_middle: &std::ops::Range<usize>,
) -> Vec<(usize, usize)> {
    let mut ids: std::collections::HashMap<&str, u32> =
        std::collections::HashMap::new();
    let mut number = |lines: &[&'a str]| -> Vec<u32> {
        lines
            .iter()
            .map(|line| {
                let next = ids.len() as u32;
                *ids.entry(*line).or_insert(next)
            })
            .collect()
    };
    let old_ids = number(&old[old_middle.clone()]);
    let new_ids = number(&new[new_middle.clone()]);
    let (rows, columns) = (old_ids.len(), new_ids.len());
    let mut pairs = Vec::new();
    let (mut row, mut column) = (0, 0);
    let ends = find_anchors(&old_ids, &new_ids)
        .into_iter()
        .map(Some)
        .chain(std::iter::once(None));
    for anchor in ends {
        let (anchor_row, anchor_column) = anchor.unwrap_or((rows, columns));
        let between =
            compare_lines(&old_ids[row..anchor_row], &new_ids[column..anchor_column]);
        pairs.extend(
            between
                .into_iter()
                .map(|(from, to)| (row + from, column + to)),
        );
        if anchor.is_some() {
            pairs.push((anchor_row, anchor_column));
        }
        (row, column) = (anchor_row + 1, anchor_column + 1);
    }
    pairs
        .into_iter()
        .map(|(from, to)| (old_middle.start + from, new_middle.start + to))
        .collect()
}

/// The lines that are alone in both texts, by the longest run of them that keeps its
/// order: `(row, column)` pairs, both increasing.
fn find_anchors(old: &[u32], new: &[u32]) -> Vec<(usize, usize)> {
    let count = |ids: &[u32]| {
        let mut counts: std::collections::HashMap<u32, (usize, usize)> =
            std::collections::HashMap::new();
        for (at, id) in ids.iter().enumerate() {
            let seen = counts.entry(*id).or_insert((0, at));
            seen.0 += 1;
        }
        counts
    };
    let (in_old, in_new) = (count(old), count(new));
    // Each line alone in both, in the order of the new text, with its row in the old.
    let alone: Vec<(usize, usize)> = new
        .iter()
        .enumerate()
        .filter_map(|(column, id)| {
            let (old_count, row) = *in_old.get(id)?;
            let (new_count, _) = *in_new.get(id)?;
            (old_count == 1 && new_count == 1).then_some((row, column))
        })
        .collect();
    // The longest increasing run of rows, by patience: the end of the best run of each
    // length, and what came before each line in its run.
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; alone.len()];
    for (at, (row, _)) in alone.iter().enumerate() {
        let place = ends.partition_point(|end| alone[*end].0 < *row);
        before[at] = place.checked_sub(1).map(|previous| ends[previous]);
        match ends.get_mut(place) {
            Some(end) => *end = at,
            None => ends.push(at),
        }
    }
    let mut run = Vec::new();
    let mut at = ends.last().copied();
    while let Some(current) = at {
        run.push(alone[current]);
        at = before[current];
    }
    run.reverse();
    run
}

/// The pairs of lines that stay in the longest run the two share in order; none when
/// the texts are longer than are compared. A line the other text does not have cannot
/// stay: only the others are compared.
fn compare_lines(old_all: &[u32], new_all: &[u32]) -> Vec<(usize, usize)> {
    let in_new: std::collections::HashSet<u32> = new_all.iter().copied().collect();
    let in_old: std::collections::HashSet<u32> = old_all.iter().copied().collect();
    let kept_old: Vec<usize> = (0..old_all.len())
        .filter(|row| in_new.contains(&old_all[*row]))
        .collect();
    let kept_new: Vec<usize> = (0..new_all.len())
        .filter(|column| in_old.contains(&new_all[*column]))
        .collect();
    let old: Vec<u32> = kept_old.iter().map(|row| old_all[*row]).collect();
    let new: Vec<u32> = kept_new.iter().map(|column| new_all[*column]).collect();
    compare_shared_lines(&old, &new)
        .into_iter()
        .map(|(row, column)| (kept_old[row], kept_new[column]))
        .collect()
}

fn compare_shared_lines(old: &[u32], new: &[u32]) -> Vec<(usize, usize)> {
    let (rows, columns) = (old.len(), new.len());
    if rows == 0 || columns == 0 || rows.max(columns) > MOST_LINES_COMPARED {
        return Vec::new();
    }
    // A length is at most `MOST_LINES_COMPARED`: two bytes a cell, 32 MB at most.
    let mut lengths = vec![0u16; (rows + 1) * (columns + 1)];
    let cell = |row: usize, column: usize| row * (columns + 1) + column;
    for row in (0..rows).rev() {
        for column in (0..columns).rev() {
            lengths[cell(row, column)] = match old[row] == new[column] {
                true => lengths[cell(row + 1, column + 1)] + 1,
                false => {
                    lengths[cell(row + 1, column)].max(lengths[cell(row, column + 1)])
                }
            };
        }
    }
    let (mut row, mut column) = (0, 0);
    let mut pairs = Vec::new();
    while row < rows && column < columns {
        if old[row] == new[column] {
            pairs.push((row, column));
            (row, column) = (row + 1, column + 1);
        } else if lengths[cell(row + 1, column)] >= lengths[cell(row, column + 1)] {
            row += 1;
        } else {
            column += 1;
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(old: &str, hunks: &[Hunk]) -> String {
        let mut text = String::new();
        let mut at = 0;
        for hunk in hunks {
            text.push_str(&old[at..hunk.old.start]);
            text.push_str(&hunk.text);
            at = hunk.old.end;
        }
        text.push_str(&old[at..]);
        text
    }

    #[test]
    fn a_few_changed_lines_among_thousands_are_hunks_of_their_own() {
        let old: String = (0..6000).map(|number| format!("line {number}\n")).collect();
        let new = old
            .replace("line 100\n", "changed 100\n")
            .replace("line 3000\n", "changed 3000\n")
            .replace("line 5900\n", "changed 5900\n");
        let hunks = diff_lines(&old, &new);
        assert_eq!(hunks.len(), 3, "{hunks:?}");
        assert_eq!(apply(&old, &hunks), new);
    }

    #[test]
    fn a_line_that_moves_and_one_that_repeats_do_not_break_the_comparison() {
        let old = "a\nb\nc\nb\nd\n";
        let new = "d\nb\nc\nb\na\nb\n";
        let hunks = diff_lines(old, new);
        assert_eq!(apply(old, &hunks), new);
    }

    #[test]
    fn nothing_differs_when_the_texts_are_the_same() {
        assert!(diff_lines("a\nb\n", "a\nb\n").is_empty());
        assert!(diff_lines("", "").is_empty());
    }

    #[test]
    fn a_changed_line_is_one_hunk_of_that_line_and_applying_it_gives_the_new_text() {
        let (old, new) = ("a\nb\nc\n", "a\nB\nc\n");
        let hunks = diff_lines(old, new);
        assert_eq!(hunks.len(), 1);
        assert_eq!(
            (hunks[0].old, hunks[0].text.as_str()),
            (TextSpan::new(2, 4), "B\n")
        );
        assert_eq!(apply(old, &hunks), new);
    }

    #[test]
    fn a_removed_line_and_an_added_line_are_each_a_hunk() {
        for (old, new) in [
            ("a\nb\nc\nd\n", "a\nc\nd\n"),
            ("a\nc\n", "a\nb\nc\n"),
            ("a\nb\nc\nd\ne\n", "b\nc\nX\ne\nf\n"),
            ("one", "one\ntwo\n"),
            ("x\n", ""),
            ("", "x\n"),
        ] {
            assert_eq!(apply(old, &diff_lines(old, new)), new, "{old:?} to {new:?}");
        }
        let hunks = diff_lines("a\nb\nc\nd\ne\n", "a\nc\nd\nX\n");
        assert_eq!(hunks.len(), 2);
    }

    #[test]
    fn lines_that_change_one_for_one_are_one_edit_each() {
        let old = "a\nb\nc\nd\ne\n";
        let new = "a\nB\nC\nD\ne\n";
        let hunks = diff_lines(old, new);
        assert_eq!(hunks.len(), 3);
        assert_eq!(apply(old, &hunks), new);
        let moved = diff_lines("a\nb\n", "a\nb\nc\n");
        assert_eq!(moved.len(), 1);
    }

    #[test]
    fn lines_far_apart_are_hunks_of_their_own_and_what_is_between_stays() {
        let old = "1\n2\n3\n4\n5\n6\n";
        let new = "1\nTWO\n3\n4\n5\nSIX\n";
        let hunks = diff_lines(old, new);
        assert_eq!(hunks.len(), 2);
        assert_eq!(apply(old, &hunks), new);
    }
}

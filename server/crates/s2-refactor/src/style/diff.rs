//! The difference between a file and the text the style rules made of it, as edits of
//! whole lines: what the preview shows, and what is applied.

use s2_sql::TextSpan;

/// Lines of the old text, from `old` bytes, replaced by `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hunk {
    pub old: TextSpan,
    pub text: String,
}

/// The longest middle, in lines, that is compared line by line; a longer one is one
/// hunk.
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
    let matches = match old_middle.len().max(new_middle.len()) > MOST_LINES_COMPARED {
        true => Vec::new(),
        false => longest_common_lines(&old_lines, &new_lines, &old_middle, &new_middle),
    };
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
/// two share in order.
fn longest_common_lines(
    old: &[&str],
    new: &[&str],
    old_middle: &std::ops::Range<usize>,
    new_middle: &std::ops::Range<usize>,
) -> Vec<(usize, usize)> {
    let (rows, columns) = (old_middle.len(), new_middle.len());
    let mut lengths = vec![0u32; (rows + 1) * (columns + 1)];
    let cell = |row: usize, column: usize| row * (columns + 1) + column;
    for row in (0..rows).rev() {
        for column in (0..columns).rev() {
            lengths[cell(row, column)] =
                match old[old_middle.start + row] == new[new_middle.start + column] {
                    true => lengths[cell(row + 1, column + 1)] + 1,
                    false => lengths[cell(row + 1, column)]
                        .max(lengths[cell(row, column + 1)]),
                };
        }
    }
    let (mut row, mut column) = (0, 0);
    let mut pairs = Vec::new();
    while row < rows && column < columns {
        if old[old_middle.start + row] == new[new_middle.start + column] {
            pairs.push((old_middle.start + row, new_middle.start + column));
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

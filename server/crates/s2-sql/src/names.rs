//! Near names, for "Did you mean …".

/// Edits between two words: insertions, deletions, substitutions, and swaps of two
/// neighbours.
pub fn edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut rows: Vec<Vec<usize>> = vec![(0..=right.len()).collect()];
    for (row, left_char) in left.iter().enumerate() {
        let mut current = vec![row + 1];
        for (column, right_char) in right.iter().enumerate() {
            let above = &rows[row];
            let substitution = above[column] + usize::from(left_char != right_char);
            let deletion = above[column + 1] + 1;
            let insertion = current[column] + 1;
            let mut best = substitution.min(deletion).min(insertion);
            if row > 0
                && column > 0
                && *left_char == right[column - 1]
                && left[row - 1] == *right_char
            {
                best = best.min(rows[row - 1][column - 1] + 1);
            }
            current.push(best);
        }
        rows.push(current);
    }
    rows[left.len()][right.len()]
}

/// The known name nearest to `name`, without case: one edit away for a name of up to
/// four characters, two for a longer one. The first of equally near names.
pub fn find_nearest<'a>(name: &str, known: &'a [String]) -> Option<&'a str> {
    let name = name.to_lowercase();
    let limit = match name.chars().count() {
        ..=4 => 1,
        _ => 2,
    };
    known
        .iter()
        .map(|candidate| (edit_distance(&name, &candidate.to_lowercase()), candidate))
        .filter(|(distance, _)| *distance <= limit)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, candidate)| candidate.as_str())
}

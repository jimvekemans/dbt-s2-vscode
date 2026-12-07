//! Which files and places of a project a sweep asks about: spread over the kinds of
//! file, the same for the same seed.

use std::path::{Path, PathBuf};

/// What a file is for, from where it lies: the folders dbt itself names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FileKind {
    Model,
    Macro,
    Test,
    Snapshot,
    Analysis,
    Yaml,
    /// A `.sql` file under no folder dbt names.
    OtherSql,
}

impl FileKind {
    pub const ALL: [FileKind; 7] = [
        FileKind::Model,
        FileKind::Macro,
        FileKind::Test,
        FileKind::Snapshot,
        FileKind::Analysis,
        FileKind::Yaml,
        FileKind::OtherSql,
    ];

    pub fn name(self) -> &'static str {
        match self {
            FileKind::Model => "model",
            FileKind::Macro => "macro",
            FileKind::Test => "test",
            FileKind::Snapshot => "snapshot",
            FileKind::Analysis => "analysis",
            FileKind::Yaml => "yaml",
            FileKind::OtherSql => "other sql",
        }
    }

    pub fn is_sql(self) -> bool {
        self != FileKind::Yaml
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFile {
    /// From the project folder.
    pub relative: PathBuf,
    pub kind: FileKind,
    pub bytes: u64,
}

/// Folders that hold what the project does not own, or what dbt writes.
const LEFT_OUT: [&str; 5] = [
    "target",
    "dbt_packages",
    "dbt_modules",
    "logs",
    "node_modules",
];

/// The kind of file the editor serves, or `None` for any other.
pub fn find_file_kind(relative: &Path) -> Option<FileKind> {
    let extension = relative.extension()?.to_str()?.to_ascii_lowercase();
    if extension == "yml" || extension == "yaml" {
        return Some(FileKind::Yaml);
    }
    if extension != "sql" {
        return None;
    }
    let first = relative.components().next()?.as_os_str().to_str()?;
    Some(match first {
        "models" => FileKind::Model,
        "macros" => FileKind::Macro,
        "tests" => FileKind::Test,
        "snapshots" => FileKind::Snapshot,
        "analyses" | "analysis" => FileKind::Analysis,
        _ => FileKind::OtherSql,
    })
}

/// Every `.sql`, `.yml` and `.yaml` file under `root` in path order, without hidden
/// folders, the folders of [`LEFT_OUT`] and the `skipped` folders (absolute).
pub fn gather_files(root: &Path, skipped: &[PathBuf]) -> Vec<ProjectFile> {
    let mut files = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if file_type.is_dir() {
                let left_out = name.starts_with('.')
                    || LEFT_OUT.contains(&name.as_ref())
                    || skipped.contains(&path);
                if !left_out {
                    folders.push(path);
                }
                continue;
            }
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            let Some(kind) = find_file_kind(relative) else {
                continue;
            };
            let bytes = entry.metadata().map_or(0, |metadata| metadata.len());
            files.push(ProjectFile {
                relative: relative.to_path_buf(),
                kind,
                bytes,
            });
        }
    }
    files.sort_by(|left, right| left.relative.cmp(&right.relative));
    files
}

/// splitmix64: enough for sampling, no dependency.
pub struct SeededRandom(u64);

impl SeededRandom {
    pub fn new(seed: u64) -> SeededRandom {
        SeededRandom(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    /// In `0..bound`; `bound` must not be 0.
    pub fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for last in (1..items.len()).rev() {
            let other = self.below(last + 1);
            items.swap(last, other);
        }
    }
}

/// How many of `total` go to each kind: one to every kind that has files, as far as
/// `total` reaches, the rest by the number of files (the largest remainder first, the
/// earlier kind on a tie).
pub fn split_shares(counts: &[usize], total: usize) -> Vec<usize> {
    let mut shares = vec![0; counts.len()];
    let present: Vec<usize> =
        (0..counts.len()).filter(|&kind| counts[kind] > 0).collect();
    if total <= present.len() {
        for &kind in present.iter().take(total) {
            shares[kind] = 1;
        }
        return shares;
    }
    for &kind in &present {
        shares[kind] = 1;
    }
    let left = total - present.len();
    let weight: usize = present.iter().map(|&kind| counts[kind]).sum();
    let mut remainders = Vec::new();
    let mut given = 0;
    for &kind in &present {
        let part = left * counts[kind] / weight;
        shares[kind] += part;
        given += part;
        remainders.push((left * counts[kind] % weight, kind));
    }
    remainders.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for &(_, kind) in remainders.iter().take(left - given) {
        shares[kind] += 1;
    }
    shares
}

/// The files `positions` places are asked in, as indexes into `files`, in order and
/// with repeats when a kind has fewer files than places. Every kind of file gets
/// places, and a kind's files are used in a shuffled order before any is used twice.
pub fn choose_files(files: &[ProjectFile], positions: usize, seed: u64) -> Vec<usize> {
    let mut random = SeededRandom::new(seed);
    let by_kind: Vec<Vec<usize>> = FileKind::ALL
        .iter()
        .map(|kind| {
            (0..files.len())
                .filter(|&index| files[index].kind == *kind)
                .collect()
        })
        .collect();
    let counts: Vec<usize> = by_kind.iter().map(Vec::len).collect();
    let mut chosen = Vec::new();
    for (mut indexes, share) in
        by_kind.into_iter().zip(split_shares(&counts, positions))
    {
        random.shuffle(&mut indexes);
        chosen.extend(indexes.iter().cycle().take(share));
    }
    chosen.sort();
    chosen
}

/// A place on a character that is not blank, as a line and a character in UTF-16 units,
/// both from 0; the start of the file when it has no such character.
pub fn pick_position(text: &str, random: &mut SeededRandom) -> (u32, u32) {
    let visible = text.chars().filter(|found| !found.is_whitespace()).count();
    if visible == 0 {
        return (0, 0);
    }
    let mut wanted = random.below(visible);
    let (mut line, mut character) = (0, 0);
    for found in text.chars() {
        if found == '\n' {
            line += 1;
            character = 0;
            continue;
        }
        if !found.is_whitespace() {
            if wanted == 0 {
                return (line, character);
            }
            wanted -= 1;
        }
        character += found.len_utf16() as u32;
    }
    (0, 0)
}

/// The most of a word that is kept: it is only used to ask for symbols.
const LONGEST_WORD: usize = 40;

/// The letters, digits and underscores around a place; nothing when it is between
/// other characters.
pub fn find_word_at(text: &str, line: u32, character: u32) -> String {
    let Some(line_text) = text.split('\n').nth(line as usize) else {
        return String::new();
    };
    let characters: Vec<char> = line_text.chars().collect();
    let (mut at, mut units) = (0, 0);
    while at < characters.len() && units < character {
        units += characters[at].len_utf16() as u32;
        at += 1;
    }
    let in_word = |found: &char| found.is_alphanumeric() || *found == '_';
    let mut start = at;
    while start > 0 && in_word(&characters[start - 1]) {
        start -= 1;
    }
    let mut end = at;
    while end < characters.len() && in_word(&characters[end]) {
        end += 1;
    }
    characters[start..end].iter().take(LONGEST_WORD).collect()
}

/// The place after the last character: where a range over the whole text ends.
pub fn find_end_position(text: &str) -> (u32, u32) {
    let line = text.matches('\n').count();
    let last = text.rsplit('\n').next().unwrap_or_default();
    let units: usize = last.chars().map(char::len_utf16).sum();
    (line as u32, units as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(relative: &str) -> ProjectFile {
        ProjectFile {
            relative: PathBuf::from(relative),
            kind: find_file_kind(Path::new(relative)).unwrap(),
            bytes: 1,
        }
    }

    #[test]
    fn a_file_is_a_kind_from_its_folder_and_extension() {
        let kind = |path: &str| find_file_kind(Path::new(path));
        assert_eq!(kind("models/a/b.sql"), Some(FileKind::Model));
        assert_eq!(kind("macros/m.sql"), Some(FileKind::Macro));
        assert_eq!(kind("tests/t.sql"), Some(FileKind::Test));
        assert_eq!(kind("snapshots/s.SQL"), Some(FileKind::Snapshot));
        assert_eq!(kind("analyses/a.sql"), Some(FileKind::Analysis));
        assert_eq!(kind("elsewhere/x.sql"), Some(FileKind::OtherSql));
        assert_eq!(kind("models/schema.yml"), Some(FileKind::Yaml));
        assert_eq!(kind("macros/props.yaml"), Some(FileKind::Yaml));
        assert_eq!(kind("seeds/countries.csv"), None);
        assert_eq!(kind("README.md"), None);
        assert_eq!(kind("sql"), None);
    }

    #[test]
    fn shares_give_every_kind_with_files_one_and_the_rest_by_size() {
        assert_eq!(split_shares(&[8, 0, 2], 10), vec![7, 0, 3]);
        assert_eq!(split_shares(&[8, 0, 2], 5), vec![3, 0, 2]);
        assert_eq!(split_shares(&[100, 1, 1], 3), vec![1, 1, 1]);
        assert_eq!(split_shares(&[100, 1, 1], 2), vec![1, 1, 0]);
        assert_eq!(split_shares(&[3, 3], 7), vec![4, 3]);
        assert_eq!(split_shares(&[0, 0], 5), vec![0, 0]);
        assert_eq!(split_shares(&[4, 4], 0), vec![0, 0]);
        for total in 0..60 {
            let shares = split_shares(&[37, 5, 0, 11], total);
            assert_eq!(shares.iter().sum::<usize>(), total, "{total}");
            assert_eq!(shares[2], 0);
            if total >= 3 {
                assert!(shares[0] >= 1 && shares[1] >= 1 && shares[3] >= 1);
            }
        }
    }

    #[test]
    fn the_same_seed_chooses_the_same_files_and_another_seed_others() {
        let files: Vec<ProjectFile> = (0..30)
            .map(|number| file(&format!("models/m{number}.sql")))
            .chain((0..10).map(|number| file(&format!("models/p{number}.yml"))))
            .chain([file("macros/one.sql")])
            .collect();
        let first = choose_files(&files, 12, 7);
        assert_eq!(first, choose_files(&files, 12, 7));
        assert_ne!(first, choose_files(&files, 12, 8));
        assert_eq!(first.len(), 12);
        assert!(first.windows(2).all(|pair| pair[0] <= pair[1]));
        let kinds: Vec<FileKind> =
            first.iter().map(|&index| files[index].kind).collect();
        for kind in [FileKind::Model, FileKind::Yaml, FileKind::Macro] {
            assert!(kinds.contains(&kind), "{kind:?}");
        }
    }

    #[test]
    fn a_kind_uses_all_its_files_before_it_uses_one_twice() {
        let files: Vec<ProjectFile> = (0..5)
            .map(|number| file(&format!("models/m{number}.sql")))
            .collect();
        let mut chosen = choose_files(&files, 5, 3);
        chosen.dedup();
        assert_eq!(chosen, vec![0, 1, 2, 3, 4]);
        let more = choose_files(&files, 8, 3);
        assert_eq!(more.len(), 8);
        for index in 0..5 {
            assert!(more.contains(&index));
        }
    }

    #[test]
    fn a_position_lies_on_a_character_that_is_not_blank() {
        let text = "select  a,\n\n   b𝒳c\r\nfrom t\n";
        let lines: Vec<&str> = text.split('\n').collect();
        let mut random = SeededRandom::new(5);
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..200 {
            let (line, character) = pick_position(text, &mut random);
            let units: Vec<u16> = lines[line as usize].encode_utf16().collect();
            let found = String::from_utf16(&units[character as usize..]).unwrap();
            let first = found.chars().next().unwrap();
            assert!(!first.is_whitespace(), "{line}:{character} {found:?}");
            seen.insert((line, character));
        }
        assert!(seen.len() > 10, "{seen:?}");
        // Inside the astral character, which takes two units.
        assert!(!seen.contains(&(2, 5)), "{seen:?}");
    }

    #[test]
    fn a_text_without_characters_gets_its_start() {
        let mut random = SeededRandom::new(1);
        assert_eq!(pick_position("", &mut random), (0, 0));
        assert_eq!(pick_position(" \n\t\n", &mut random), (0, 0));
    }

    #[test]
    fn the_same_seed_picks_the_same_positions() {
        let text = "select a, b\nfrom some_table\nwhere a > 1\n";
        let picks = |seed: u64| {
            let mut random = SeededRandom::new(seed);
            (0..20)
                .map(|_| pick_position(text, &mut random))
                .collect::<Vec<_>>()
        };
        assert_eq!(picks(9), picks(9));
        assert_ne!(picks(9), picks(10));
    }

    #[test]
    fn the_word_at_a_place_is_the_name_around_it() {
        let text = "select order_id, a𝒳b\nfrom orders";
        assert_eq!(find_word_at(text, 0, 9), "order_id");
        assert_eq!(find_word_at(text, 0, 7), "order_id");
        assert_eq!(find_word_at(text, 0, 15), "order_id");
        assert_eq!(find_word_at(text, 0, 14), "order_id");
        assert_eq!(find_word_at(text, 1, 6), "orders");
        assert_eq!(find_word_at(text, 0, 16), "");
        assert_eq!(find_word_at(text, 5, 0), "");
        assert_eq!(find_word_at("", 0, 0), "");
    }

    #[test]
    fn the_end_is_after_the_last_character_in_utf16_units() {
        assert_eq!(find_end_position(""), (0, 0));
        assert_eq!(find_end_position("ab"), (0, 2));
        assert_eq!(find_end_position("ab\n"), (1, 0));
        assert_eq!(find_end_position("a\nb𝒳"), (1, 3));
    }

    #[test]
    fn files_are_gathered_in_path_order_without_what_dbt_writes_or_others_own() {
        let root = std::env::temp_dir()
            .join(format!("dbt-s2-sweep-sample-tests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for path in [
            "models/b.sql",
            "models/a.sql",
            "models/sub/schema.yml",
            "macros/m.sql",
            "seeds/s.csv",
            "target/compiled/x.sql",
            "dbt_packages/pkg/macros/y.sql",
            ".git/z.sql",
            "cache/c.sql",
            "notes.txt",
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "select 1").unwrap();
        }
        let found = gather_files(&root, &[root.join("cache")]);
        let listed: Vec<(&str, FileKind)> = found
            .iter()
            .map(|file| (file.relative.to_str().unwrap(), file.kind))
            .collect();
        assert_eq!(
            listed,
            vec![
                ("macros/m.sql", FileKind::Macro),
                ("models/a.sql", FileKind::Model),
                ("models/b.sql", FileKind::Model),
                ("models/sub/schema.yml", FileKind::Yaml),
            ]
        );
        assert_eq!(found[1].bytes, 8);
        let _ = std::fs::remove_dir_all(&root);
    }
}

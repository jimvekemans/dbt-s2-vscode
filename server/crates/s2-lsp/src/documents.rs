//! The documents the editor has open, with the text on screen, and how positions
//! move between two versions of a text.

use std::collections::BTreeMap;

use s2_sourcemap::TextSpan;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDocument {
    pub version: i32,
    pub text: String,
}

/// By URI.
#[derive(Debug, Default)]
pub struct DocumentStore {
    documents: BTreeMap<String, OpenDocument>,
}

impl DocumentStore {
    pub fn open(&mut self, uri: &str, version: i32, text: String) {
        let document = OpenDocument { version, text };
        self.documents.insert(uri.to_string(), document);
    }

    /// An older version than the one known is ignored; `false` for an unknown URI.
    pub fn change(&mut self, uri: &str, version: i32, text: String) -> bool {
        let Some(document) = self.documents.get_mut(uri) else {
            return false;
        };
        if version >= document.version {
            *document = OpenDocument { version, text };
        }
        true
    }

    pub fn close(&mut self, uri: &str) -> Option<OpenDocument> {
        self.documents.remove(uri)
    }

    pub fn find(&self, uri: &str) -> Option<&OpenDocument> {
        self.documents.get(uri)
    }

    /// By URI.
    pub fn gather_open(&self) -> impl Iterator<Item = (&String, &OpenDocument)> {
        self.documents.iter()
    }
}

/// What differs between two versions of a text: the bytes between their common
/// prefix and their common suffix, on character boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangedRegion {
    pub before: TextSpan,
    pub after: TextSpan,
}

/// `None` when the texts are equal.
pub fn find_changed_region(before: &str, after: &str) -> Option<ChangedRegion> {
    if before == after {
        return None;
    }
    let shortest = before.len().min(after.len());
    let mut prefix = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(left, right)| left == right)
        .count();
    while !before.is_char_boundary(prefix) || !after.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let mut suffix = before
        .bytes()
        .rev()
        .zip(after.bytes().rev())
        .take(shortest - prefix)
        .take_while(|(left, right)| left == right)
        .count();
    while !before.is_char_boundary(before.len() - suffix)
        || !after.is_char_boundary(after.len() - suffix)
    {
        suffix -= 1;
    }
    Some(ChangedRegion {
        before: TextSpan::new(prefix, before.len() - suffix),
        after: TextSpan::new(prefix, after.len() - suffix),
    })
}

/// How offsets of one version of a text map to another: by offset outside the
/// changed region, not at all inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextChange {
    region: Option<ChangedRegion>,
}

impl TextChange {
    pub fn between(before: &str, after: &str) -> TextChange {
        TextChange {
            region: find_changed_region(before, after),
        }
    }

    pub fn region(&self) -> Option<ChangedRegion> {
        self.region
    }

    pub fn is_none(&self) -> bool {
        self.region.is_none()
    }

    /// An offset of the later text in the earlier one.
    pub fn back(&self, offset: usize) -> Option<usize> {
        let Some(region) = self.region else {
            return Some(offset);
        };
        map_offset(offset, region.after, region.before)
    }

    /// A span of the earlier text in the later one; `None` when it overlaps the
    /// change.
    pub fn forward_span(&self, span: TextSpan) -> Option<TextSpan> {
        let Some(region) = self.region else {
            return Some(span);
        };
        map_span(span, region.before, region.after)
    }

    pub fn back_span(&self, span: TextSpan) -> Option<TextSpan> {
        let Some(region) = self.region else {
            return Some(span);
        };
        map_span(span, region.after, region.before)
    }
}

fn map_offset(offset: usize, from: TextSpan, to: TextSpan) -> Option<usize> {
    match offset {
        offset if offset <= from.start => Some(offset),
        offset if offset >= from.end => Some(offset - from.end + to.end),
        _ => None,
    }
}

fn map_span(span: TextSpan, from: TextSpan, to: TextSpan) -> Option<TextSpan> {
    if span.end <= from.start {
        return Some(span);
    }
    if span.start >= from.end {
        let shifted = |offset: usize| offset - from.end + to.end;
        return Some(TextSpan::new(shifted(span.start), shifted(span.end)));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(before: &str, after: &str) -> (String, String) {
        let found = find_changed_region(before, after).unwrap();
        (
            before[found.before.start..found.before.end].to_string(),
            after[found.after.start..found.after.end].to_string(),
        )
    }

    #[test]
    fn the_changed_region_is_what_lies_between_common_prefix_and_suffix() {
        assert_eq!(find_changed_region("select a", "select a"), None);
        assert_eq!(
            region("select a from t", "select a, b from t"),
            (String::new(), ", b".to_string())
        );
        assert_eq!(
            region("select a, b from t", "select a from t"),
            (", b".to_string(), String::new())
        );
        assert_eq!(
            region("select apple from t", "select apricot from t"),
            ("ple".to_string(), "ricot".to_string())
        );
        assert_eq!(region("aaa", "aaaa"), (String::new(), "a".to_string()));
        assert_eq!(region("é", "è"), ("é".to_string(), "è".to_string()));
        assert_eq!(region("", "x"), (String::new(), "x".to_string()));
    }

    #[test]
    fn a_position_outside_the_change_maps_by_offset() {
        let before = "select a from t where x";
        let after = "select a, bb from t where x";
        let change = TextChange::between(before, after);
        let point = |offset: usize| TextSpan::new(offset, offset);
        assert_eq!(change.forward_span(point(0)), Some(point(0)));
        assert_eq!(change.forward_span(point(8)), Some(point(8)));
        let where_before = before.find("where").unwrap();
        let where_after = after.find("where").unwrap();
        assert_eq!(
            change.forward_span(point(where_before)),
            Some(point(where_after))
        );
        assert_eq!(change.back(where_after), Some(where_before));
        assert_eq!(change.back(after.find("bb").unwrap() + 1), None);
        let from =
            TextSpan::new(before.find("from").unwrap(), before.find(" t").unwrap());
        let moved = change.forward_span(from).unwrap();
        assert_eq!(&after[moved.start..moved.end], "from");
        let a = TextSpan::new(7, 8);
        assert_eq!(change.forward_span(a), Some(a));

        let typed_inside = TextChange::between("select apple", "select apricot");
        assert_eq!(typed_inside.forward_span(TextSpan::new(7, 12)), None);
        assert_eq!(typed_inside.back(10), None);
        assert_eq!(typed_inside.back(9), Some(9));
        assert_eq!(TextChange::between("x", "x").back(1), Some(1));
    }

    #[test]
    fn the_store_keeps_the_newest_version() {
        let mut store = DocumentStore::default();
        store.open("file:///a.sql", 1, "a".to_string());
        assert!(store.change("file:///a.sql", 3, "c".to_string()));
        assert!(store.change("file:///a.sql", 2, "b".to_string()));
        assert_eq!(store.find("file:///a.sql").unwrap().text, "c");
        assert!(!store.change("file:///b.sql", 1, "b".to_string()));
        assert!(store.close("file:///a.sql").is_some());
        assert!(store.find("file:///a.sql").is_none());
    }
}

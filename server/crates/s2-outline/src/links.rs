//! Ctrl+click targets and the hint after a star.

use crate::{LinkCandidate, StarHint};

pub fn gather_link_candidates(template: &str) -> Vec<LinkCandidate> {
    let _ = template;
    Vec::new()
}

pub fn describe_link(path: &str, line: Option<u32>) -> String {
    let _ = (path, line);
    String::new()
}

pub fn describe_star(columns: &[&str]) -> Option<StarHint> {
    let _ = columns;
    None
}

//! Folds from the words, brackets and Jinja tags of a template, never from a parse.

use crate::Fold;

pub fn gather_folds(template: &str) -> Vec<Fold> {
    let _ = template;
    Vec::new()
}

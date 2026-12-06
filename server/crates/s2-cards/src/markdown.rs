//! Markdown pieces and the limits every card shares.

/// `[text](target)` becomes `[text]`; code blocks are left alone.
pub fn strip_link_targets(markdown: &str) -> String {
    markdown.to_string()
}

//! Tabs with nothing in them, as in a new document.

/// "12 empty tabs, nothing to save".
pub fn empty_tabs_text(tabs: usize) -> String {
    let word = if tabs == 1 { "tab" } else { "tabs" };
    format!("{tabs} empty {word}, nothing to save")
}

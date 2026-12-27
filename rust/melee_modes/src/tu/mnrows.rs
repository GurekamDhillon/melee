//! port: a menu page of rows, each with a label and a value.

/// A row as the page shows it.
#[derive(Clone, PartialEq, Default)]
pub struct Line {
    pub key: String,
    pub label: String,
    pub value: String,
    /// Left and right change it: arrows at the value.
    pub step: bool,
    /// Dim and stepped over.
    pub off: bool,
    /// The description bar.
    pub help: String,
}

//! [`Column`]: the field a column of a grouped query reads.

use super::field::sealed::Compared;
use super::SelectedField;

/// A field of the record or of a parent, as a constant holds it.
///
/// A [`GroupField`](super::GroupField) and an [`Aggregate`](super::Aggregate) hold a reference to
/// one, because the field enum of a parent is another type than that of the record.
pub(super) trait Column: Send + Sync {
    /// Returns the field and the parent that has it.
    fn selected(&self) -> SelectedField;
}

impl<Q: Compared + Send + Sync> Column for Q {
    fn selected(&self) -> SelectedField {
        self.compared()
    }
}

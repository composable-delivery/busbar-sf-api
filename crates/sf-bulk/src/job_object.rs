//! [`JobObject`]: the proof that a query job reads the object of a record type.

use std::marker::PhantomData;

use busbar_sf_rest::SelectedRecord;
use busbar_sf_types::sobjects::{Record, RecordField, SObjectApi};

/// The proof that a query job is known to read the object of `R`: its descriptor names the data
/// API.
///
/// The descriptor of a Tooling object does not say whether the data API has the object too. The
/// constants of this type are the only values of it, and there is none for such an object.
pub(crate) struct JobObject<R>(PhantomData<fn() -> R>);

impl<R: SelectedRecord> JobObject<R> {
    /// The proof; `None` when no query job is known to read the object.
    pub(crate) const KNOWN: Option<Self> = if matches!(
        <<R::Field as RecordField>::Record as Record>::DESCRIPTOR.api,
        SObjectApi::Rest
    ) {
        Some(Self(PhantomData))
    } else {
        None
    };

    /// The proof, for a caller that cannot go without: code that names it does not compile when
    /// there is none.
    pub(crate) const REQUIRED: Self = match Self::KNOWN {
        Some(object) => object,
        None => panic!(
            "the descriptor of the object names the Tooling API, and does not say that a query \
             job can read it"
        ),
    };
}

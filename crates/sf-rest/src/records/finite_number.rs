//! [`FiniteNumber`].

use std::hash::{Hash, Hasher};

use super::BuildQueryError;

/// A number with a fraction, for a condition on a `double`, `currency` or `percent` field.
///
/// A generated record holds such a field as an `f64`. SOQL writes neither NaN nor an infinity,
/// so neither can be made into one.
///
/// # Examples
///
/// ```
/// use busbar_sf_rest::{BuildQueryError, FiniteNumber, Query, QueryField};
/// use busbar_sf_types::sobjects::user::{User, UserField};
///
/// # fn main() -> Result<(), BuildQueryError> {
/// let north = UserField::Latitude.greater_than(FiniteNumber::try_from(1.5)?);
/// let query = Query::<User>::new().matching(north)?;
///
/// assert_eq!(
///     FiniteNumber::try_from(f64::NAN),
///     Err(BuildQueryError::NotFinite)
/// );
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FiniteNumber(
    /// The number: not NaN, not an infinity, and zero without a sign.
    f64,
);

// Every number but NaN equals itself.
impl Eq for FiniteNumber {}

impl Hash for FiniteNumber {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.to_bits().hash(state);
    }
}

impl TryFrom<f64> for FiniteNumber {
    type Error = BuildQueryError;

    /// Returns `number`, or [`BuildQueryError::NotFinite`] for NaN and the infinities.
    fn try_from(number: f64) -> Result<Self, Self::Error> {
        if number.is_finite() {
            // Adding zero drops the sign of a negative zero, so equal numbers have equal bits.
            Ok(Self(number + 0.0))
        } else {
            Err(BuildQueryError::NotFinite)
        }
    }
}

impl From<FiniteNumber> for f64 {
    fn from(number: FiniteNumber) -> Self {
        number.0
    }
}

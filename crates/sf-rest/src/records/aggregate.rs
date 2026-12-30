//! [`Aggregate`] and [`AggregateFunction`].

use std::fmt;
use std::marker::PhantomData;

use busbar_sf_types::sobjects::{FieldType, RecordField, SObjectDescriptor};

use super::column::Column;
use super::{BuildQueryError, QueryField};

/// A value the org computes over the records of each group, from fields of the object whose
/// fields are `F` or of a parent of it.
///
/// [`GroupedRecord::AGGREGATES`](super::GroupedRecord::AGGREGATES) lists them. Each has an alias,
/// the name the org answers its value under, which follows the rules of
/// [an alias](super::GroupedRecord#aliases).
///
/// | Constructor | SOQL | The value |
/// |---|---|---|
/// | [`count`](Self::count) | `COUNT(Id)` | a whole number |
/// | [`count_distinct`](Self::count_distinct) | `COUNT_DISTINCT(field)` | a whole number |
/// | [`min`](Self::min), [`max`](Self::max) | `MIN(field)`, `MAX(field)` | one of the field's type; none when no record of the group has a value |
/// | [`sum`](Self::sum) | `SUM(field)` | a number; none when no record of the group has a value |
///
/// # Examples
///
/// ```
/// use busbar_sf_rest::{Aggregate, ParentField};
/// use busbar_sf_types::sobjects::permission_set_assignment::{
///     references, PermissionSetAssignmentField,
/// };
/// use busbar_sf_types::sobjects::user::UserField;
///
/// const AGGREGATES: &[Aggregate<PermissionSetAssignmentField>] = &[
///     Aggregate::count("assignments"),
///     Aggregate::count_distinct(&PermissionSetAssignmentField::AssigneeId, "users"),
///     Aggregate::max(
///         &ParentField::new(references::Assignee, UserField::LastLoginDate),
///         "last_login",
///     ),
/// ];
/// ```
///
/// A field of an object that is neither the grouped one nor its parent does not compile:
///
/// ```compile_fail,E0271
/// use busbar_sf_rest::Aggregate;
/// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignmentField;
/// use busbar_sf_types::sobjects::user::UserField;
///
/// const AGGREGATES: &[Aggregate<PermissionSetAssignmentField>] =
///     &[Aggregate::max(&UserField::LastLoginDate, "last_login")];
/// ```
#[must_use]
pub struct Aggregate<F: RecordField> {
    /// What is computed.
    computed: Computed,
    /// The name of the member that holds the value.
    pub(super) alias: &'static str,
    /// The object's field enum.
    object: PhantomData<fn() -> F>,
}

/// What an [`Aggregate`] computes.
#[derive(Clone, Copy)]
enum Computed {
    /// The number of records.
    Count,
    /// A function of the values of a field.
    Of(AggregateFunction, &'static dyn Column),
}

/// A function of the values one field has in the records of a group.
///
/// [`BuildQueryError::NotAggregatable`](super::BuildQueryError::NotAggregatable) names it. `Sum`
/// takes a field of type `int`, `long`, `double`, `currency` or `percent`.
///
/// No other rule is checked before a request. The describe of an object states whether each field
/// is aggregatable, but its descriptor does not, so an org can still refuse an aggregate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AggregateFunction {
    /// `COUNT_DISTINCT`: the number of different values.
    CountDistinct,
    /// `MIN`: the least value.
    Min,
    /// `MAX`: the greatest value.
    Max,
    /// `SUM`: the sum of the values.
    Sum,
}

impl fmt::Display for AggregateFunction {
    /// Writes the name SOQL gives the function.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::CountDistinct => "COUNT_DISTINCT",
            Self::Min => "MIN",
            Self::Max => "MAX",
            Self::Sum => "SUM",
        })
    }
}

impl AggregateFunction {
    /// Whether the function can take the values of a field of type `field_type`.
    fn takes(self, field_type: FieldType) -> bool {
        match self {
            Self::Sum => matches!(
                field_type,
                FieldType::Int
                    | FieldType::Long
                    | FieldType::Double
                    | FieldType::Currency
                    | FieldType::Percent
            ),
            Self::CountDistinct | Self::Min | Self::Max => true,
        }
    }
}

impl<F: RecordField> Aggregate<F> {
    /// Returns the number of records of the group, `COUNT(Id)`.
    ///
    /// An org was observed to leave the records whose ID has the key prefix `000` out of a
    /// grouped `COUNT(Id)` of `FieldPermissions`. [`Query::count`](super::Query::count) counts
    /// them, so the sum of the groups can be less than that number.
    pub const fn count(alias: &'static str) -> Self {
        Self::new(Computed::Count, alias)
    }

    /// Returns the number of different values of `field`. A record with no value adds none.
    pub const fn count_distinct<Q>(field: &'static Q, alias: &'static str) -> Self
    where
        Q: QueryField<Field = F> + Send + Sync,
    {
        Self::new(Computed::Of(AggregateFunction::CountDistinct, field), alias)
    }

    /// Returns the least value of `field`.
    pub const fn min<Q>(field: &'static Q, alias: &'static str) -> Self
    where
        Q: QueryField<Field = F> + Send + Sync,
    {
        Self::new(Computed::Of(AggregateFunction::Min, field), alias)
    }

    /// Returns the greatest value of `field`.
    pub const fn max<Q>(field: &'static Q, alias: &'static str) -> Self
    where
        Q: QueryField<Field = F> + Send + Sync,
    {
        Self::new(Computed::Of(AggregateFunction::Max, field), alias)
    }

    /// Returns the sum of the values of `field`.
    pub const fn sum<Q>(field: &'static Q, alias: &'static str) -> Self
    where
        Q: QueryField<Field = F> + Send + Sync,
    {
        Self::new(Computed::Of(AggregateFunction::Sum, field), alias)
    }

    /// Returns the aggregate of `computed` under `alias`.
    const fn new(computed: Computed, alias: &'static str) -> Self {
        Self {
            computed,
            alias,
            object: PhantomData,
        }
    }

    /// Checks that the function takes the field, one of `object` or of its parent.
    pub(super) fn check(&self, object: &'static SObjectDescriptor) -> Result<(), BuildQueryError> {
        let Computed::Of(function, field) = self.computed else {
            return Ok(());
        };
        let field = field.selected();
        if function.takes(field.descriptor.field_type) {
            Ok(())
        } else {
            Err(BuildQueryError::NotAggregatable {
                object,
                field,
                function,
            })
        }
    }
}

impl fmt::Display for Computed {
    /// Writes the call SOQL computes the value with.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Count => f.write_str("COUNT(Id)"),
            Self::Of(function, field) => write!(f, "{function}({})", field.selected()),
        }
    }
}

impl<F: RecordField> fmt::Display for Aggregate<F> {
    /// Writes the aggregate as a select list does, with its alias.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.computed, self.alias)
    }
}

impl<F: RecordField> Clone for Aggregate<F> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<F: RecordField> Copy for Aggregate<F> {}

impl<F: RecordField> fmt::Debug for Aggregate<F> {
    /// Writes the aggregate and its alias.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Aggregate")
            .field("computed", &format_args!("{}", self.computed))
            .field("alias", &self.alias)
            .finish()
    }
}

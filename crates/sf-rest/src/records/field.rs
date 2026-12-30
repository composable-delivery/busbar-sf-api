//! [`QueryField`].

use busbar_sf_types::sobjects::RecordField;

use super::condition::{Clause, Comparison, Condition};
use super::order::Direction;
use super::semi_join::Membership;
use super::{Literal, Order, OrderedValue, SemiJoin, Subquery};

/// The conditions and orders a field takes in a query of its object.
///
/// Every [`RecordField`] has them.
///
/// # Examples
///
/// ```
/// use busbar_sf_rest::QueryField;
/// use busbar_sf_types::sobjects::user::UserField;
///
/// let active = UserField::IsActive.equals(true);
/// let named = UserField::LastName.in_list(["Example", "Sample"]);
/// let newest_first = UserField::CreatedDate.descending();
/// ```
pub trait QueryField: RecordField {
    /// Returns the condition that the field equals `value`.
    fn equals(self, value: impl Into<Literal>) -> Condition<Self> {
        Condition::new(Clause::Compare {
            field: self.descriptor(),
            comparison: Comparison::Equal,
            value: value.into(),
        })
    }

    /// Returns the condition that the field does not equal `value`.
    fn not_equals(self, value: impl Into<Literal>) -> Condition<Self> {
        Condition::new(Clause::Compare {
            field: self.descriptor(),
            comparison: Comparison::NotEqual,
            value: value.into(),
        })
    }

    /// Returns the condition that the field is less than `value`.
    fn less_than(self, value: impl OrderedValue) -> Condition<Self> {
        Condition::new(Clause::Compare {
            field: self.descriptor(),
            comparison: Comparison::Less,
            value: value.into(),
        })
    }

    /// Returns the condition that the field is less than `value` or equals it.
    fn less_than_or_equal(self, value: impl OrderedValue) -> Condition<Self> {
        Condition::new(Clause::Compare {
            field: self.descriptor(),
            comparison: Comparison::LessOrEqual,
            value: value.into(),
        })
    }

    /// Returns the condition that the field is greater than `value`.
    fn greater_than(self, value: impl OrderedValue) -> Condition<Self> {
        Condition::new(Clause::Compare {
            field: self.descriptor(),
            comparison: Comparison::Greater,
            value: value.into(),
        })
    }

    /// Returns the condition that the field is greater than `value` or equals it.
    fn greater_than_or_equal(self, value: impl OrderedValue) -> Condition<Self> {
        Condition::new(Clause::Compare {
            field: self.descriptor(),
            comparison: Comparison::GreaterOrEqual,
            value: value.into(),
        })
    }

    /// Returns the condition that the field equals one of `values`.
    ///
    /// A query refuses an empty list with
    /// [`BuildQueryError::EmptyList`](super::BuildQueryError::EmptyList).
    fn in_list(self, values: impl IntoIterator<Item = impl Into<Literal>>) -> Condition<Self> {
        Condition::new(Clause::InList {
            field: self.descriptor(),
            values: values.into_iter().map(Into::into).collect(),
        })
    }

    /// Returns the condition that the field equals one of the values `subquery` selects.
    ///
    /// It does not compile when `subquery` reads the object of this field, as SOQL allows no
    /// semi-join of an object with itself. The compiler reports it when it builds the code, not
    /// in `cargo check`.
    ///
    /// # Examples
    ///
    /// ```compile_fail,E0080
    /// use busbar_sf_rest::{QueryField, Subquery};
    /// use busbar_sf_types::sobjects::user::UserField;
    ///
    /// let managers = UserField::Id.in_subquery(Subquery::new(UserField::ManagerId));
    /// ```
    fn in_subquery<G: RecordField>(self, subquery: Subquery<G>) -> SemiJoin<Self> {
        SemiJoin::new(self, Membership::In, subquery)
    }

    /// Returns the condition that the field equals none of the values `subquery` selects.
    ///
    /// It does not compile when `subquery` reads the object of this field, as for
    /// [`in_subquery`](Self::in_subquery).
    fn not_in_subquery<G: RecordField>(self, subquery: Subquery<G>) -> SemiJoin<Self> {
        SemiJoin::new(self, Membership::NotIn, subquery)
    }

    /// Returns the condition that the field has no value.
    fn is_null(self) -> Condition<Self> {
        Condition::new(Clause::Null(self.descriptor()))
    }

    /// Returns the condition that the field has a value.
    fn is_not_null(self) -> Condition<Self> {
        Condition::new(Clause::NotNull(self.descriptor()))
    }

    /// Returns the order by the field, least value first.
    fn ascending(self) -> Order<Self> {
        Order::new(self, Direction::Ascending)
    }

    /// Returns the order by the field, greatest value first.
    fn descending(self) -> Order<Self> {
        Order::new(self, Direction::Descending)
    }
}

impl<F: RecordField> QueryField for F {}

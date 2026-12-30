//! [`QueryField`].

use busbar_sf_types::sobjects::RecordField;

use super::condition::{Clause, Comparison, Condition};
use super::order::Direction;
use super::semi_join::Membership;
use super::{Literal, Order, OrderedValue, SelectedField, SemiJoin, Subquery};

/// The conditions and orders a field takes in a query.
///
/// Every [`RecordField`] has them, in a query of its object. A [`ParentField`](super::ParentField)
/// has the comparisons, in a query of the object that refers to its parent. It has no semi-join
/// and no order. No other type can implement `QueryField`.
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
pub trait QueryField: sealed::Compared {
    /// The enum of every field of the object whose records the condition narrows.
    type Field: RecordField;

    /// Returns the condition that the field equals `value`.
    fn equals(self, value: impl Into<Literal>) -> Condition<Self::Field> {
        Condition::new(Clause::Compare {
            field: self.compared(),
            comparison: Comparison::Equal,
            value: value.into(),
        })
    }

    /// Returns the condition that the field does not equal `value`.
    fn not_equals(self, value: impl Into<Literal>) -> Condition<Self::Field> {
        Condition::new(Clause::Compare {
            field: self.compared(),
            comparison: Comparison::NotEqual,
            value: value.into(),
        })
    }

    /// Returns the condition that the field is less than `value`.
    fn less_than(self, value: impl OrderedValue) -> Condition<Self::Field> {
        Condition::new(Clause::Compare {
            field: self.compared(),
            comparison: Comparison::Less,
            value: value.into(),
        })
    }

    /// Returns the condition that the field is less than `value` or equals it.
    fn less_than_or_equal(self, value: impl OrderedValue) -> Condition<Self::Field> {
        Condition::new(Clause::Compare {
            field: self.compared(),
            comparison: Comparison::LessOrEqual,
            value: value.into(),
        })
    }

    /// Returns the condition that the field is greater than `value`.
    fn greater_than(self, value: impl OrderedValue) -> Condition<Self::Field> {
        Condition::new(Clause::Compare {
            field: self.compared(),
            comparison: Comparison::Greater,
            value: value.into(),
        })
    }

    /// Returns the condition that the field is greater than `value` or equals it.
    fn greater_than_or_equal(self, value: impl OrderedValue) -> Condition<Self::Field> {
        Condition::new(Clause::Compare {
            field: self.compared(),
            comparison: Comparison::GreaterOrEqual,
            value: value.into(),
        })
    }

    /// Returns the condition that the field equals one of `values`.
    ///
    /// A query refuses an empty list with
    /// [`BuildQueryError::EmptyList`](super::BuildQueryError::EmptyList).
    fn in_list(
        self,
        values: impl IntoIterator<Item = impl Into<Literal>>,
    ) -> Condition<Self::Field> {
        Condition::new(Clause::InList {
            field: self.compared(),
            values: values.into_iter().map(Into::into).collect(),
        })
    }

    /// Returns the condition that the field equals one of the values `subquery` selects.
    ///
    /// It does not compile when `subquery` reads the object of this field, as SOQL allows no
    /// semi-join of an object with itself. The compiler reports it when it builds the code, not
    /// in `cargo check`.
    ///
    /// It does not compile for a [`ParentField`](super::ParentField) either: the field compared
    /// "can't use relationships", by the
    /// [considerations for semi-joins](https://developer.salesforce.com/docs/platform/salesforce-soql-sosl/guide/sforce-api-calls-soql-select-comparisonoperators.html)
    /// of the SOQL reference. The parent's ID is the value of the reference field, which is a
    /// field of the record.
    ///
    /// # Examples
    ///
    /// ```compile_fail,E0080
    /// use busbar_sf_rest::{QueryField, Subquery};
    /// use busbar_sf_types::sobjects::user::UserField;
    ///
    /// let managers = UserField::Id.in_subquery(Subquery::new(UserField::ManagerId));
    /// ```
    ///
    /// ```compile_fail,E0277
    /// use busbar_sf_rest::{ParentField, QueryField, Subquery};
    /// use busbar_sf_types::sobjects::apex_class::ApexClassField;
    /// use busbar_sf_types::sobjects::permission_set_assignment::references;
    /// use busbar_sf_types::sobjects::user::UserField;
    ///
    /// let authors = Subquery::new(ApexClassField::CreatedById);
    /// let condition = ParentField::new(references::Assignee, UserField::Id).in_subquery(authors);
    /// ```
    fn in_subquery<G: RecordField>(self, subquery: Subquery<G>) -> SemiJoin<Self>
    where
        Self: RecordField,
    {
        SemiJoin::new(self, Membership::In, subquery)
    }

    /// Returns the condition that the field equals none of the values `subquery` selects.
    ///
    /// It does not compile when `subquery` reads the object of this field, or for a
    /// [`ParentField`](super::ParentField), as for [`in_subquery`](Self::in_subquery).
    fn not_in_subquery<G: RecordField>(self, subquery: Subquery<G>) -> SemiJoin<Self>
    where
        Self: RecordField,
    {
        SemiJoin::new(self, Membership::NotIn, subquery)
    }

    /// Returns the condition that the field has no value.
    fn is_null(self) -> Condition<Self::Field> {
        Condition::new(Clause::Null(self.compared()))
    }

    /// Returns the condition that the field has a value.
    fn is_not_null(self) -> Condition<Self::Field> {
        Condition::new(Clause::NotNull(self.compared()))
    }

    /// Returns the order by the field, least value first.
    fn ascending(self) -> Order<Self>
    where
        Self: RecordField,
    {
        Order::new(self, Direction::Ascending)
    }

    /// Returns the order by the field, greatest value first.
    fn descending(self) -> Order<Self>
    where
        Self: RecordField,
    {
        Order::new(self, Direction::Descending)
    }
}

impl<F: RecordField> QueryField for F {
    type Field = F;
}

pub(super) mod sealed {
    use super::super::SelectedField;

    /// The field a condition compares; it seals [`QueryField`](super::QueryField).
    pub trait Compared: Copy {
        /// Returns the field and the parent that has it.
        fn compared(self) -> SelectedField;
    }
}

impl<F: RecordField> sealed::Compared for F {
    fn compared(self) -> SelectedField {
        SelectedField {
            relationship_name: None,
            descriptor: self.descriptor(),
        }
    }
}

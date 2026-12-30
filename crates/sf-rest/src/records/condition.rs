//! [`Condition`].

use std::fmt;
use std::marker::PhantomData;
use std::ops::Not;

use busbar_sf_types::sobjects::{RecordField, SObjectDescriptor};

use super::{BuildQueryError, Literal, SelectedField};

/// A condition on the records of the object whose fields are `F`.
///
/// The methods of [`QueryField`](super::QueryField) make one from a field.
/// [`and`](Self::and), [`or`](Self::or) and `!` combine them, and each combination is one
/// operand of the next: `a.and(b).or(c)` holds when both `a` and `b` hold, or `c` does.
///
/// A condition on the records of another query is a [`SemiJoin`](super::SemiJoin), which SOQL
/// allows in fewer places.
///
/// # Examples
///
/// ```
/// use busbar_sf_rest::{Query, QueryField};
/// use busbar_sf_types::sobjects::user::{User, UserField};
///
/// # fn main() -> Result<(), busbar_sf_rest::BuildQueryError> {
/// let named = UserField::LastName
///     .equals("Example")
///     .or(UserField::LastName.is_null());
/// let query = Query::<User>::new().matching(UserField::IsActive.equals(true).and(!named))?;
/// # Ok(())
/// # }
/// ```
///
/// A condition on a field of an object that is neither the queried one nor its parent does not
/// compile. A [`ParentField`](super::ParentField) is a field of a parent:
///
/// ```compile_fail,E0277
/// use busbar_sf_rest::{Query, QueryField};
/// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignmentField;
/// use busbar_sf_types::sobjects::user::User;
///
/// # fn main() -> Result<(), busbar_sf_rest::BuildQueryError> {
/// let query = Query::<User>::new()
///     .matching(PermissionSetAssignmentField::IsActive.equals(true))?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
#[must_use]
pub struct Condition<F: RecordField> {
    /// The condition, without the type of its object.
    pub(super) clause: Clause,
    /// The object's field enum.
    object: PhantomData<fn() -> F>,
}

/// A condition as SOQL writes it, on fields of one object, with no semi-join in it.
#[derive(Debug, Clone)]
pub(super) enum Clause {
    /// A field compared with one value.
    Compare {
        /// The field.
        field: SelectedField,
        /// The operator.
        comparison: Comparison,
        /// The value.
        value: Literal,
    },
    /// A field that equals one of several values.
    InList {
        /// The field.
        field: SelectedField,
        /// The values.
        values: Vec<Literal>,
    },
    /// A field with no value.
    Null(SelectedField),
    /// A field with a value.
    NotNull(SelectedField),
    /// Both conditions hold.
    And(Box<Clause>, Box<Clause>),
    /// Either condition holds.
    Or(Box<Clause>, Box<Clause>),
    /// The condition does not hold.
    Not(Box<Clause>),
}

/// The operator between a field and one value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Comparison {
    /// `=`
    Equal,
    /// `!=`
    NotEqual,
    /// `<`
    Less,
    /// `<=`
    LessOrEqual,
    /// `>`
    Greater,
    /// `>=`
    GreaterOrEqual,
}

impl<F: RecordField> Condition<F> {
    /// Returns the condition `clause` on the object of `F`.
    pub(super) fn new(clause: Clause) -> Self {
        Self {
            clause,
            object: PhantomData,
        }
    }

    /// Returns the condition that this one and `other` both hold.
    pub fn and(self, other: Self) -> Self {
        Self::new(Clause::And(Box::new(self.clause), Box::new(other.clause)))
    }

    /// Returns the condition that this one or `other` holds, or both do.
    pub fn or(self, other: Self) -> Self {
        Self::new(Clause::Or(Box::new(self.clause), Box::new(other.clause)))
    }
}

impl<F: RecordField> Not for Condition<F> {
    type Output = Self;

    /// Returns the condition that this one does not hold.
    fn not(self) -> Self {
        Self::new(Clause::Not(Box::new(self.clause)))
    }
}

impl<F: RecordField> fmt::Debug for Condition<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Condition").field(&self.clause).finish()
    }
}

impl Clause {
    /// Checks the condition against the facts of its fields, which are those of `object`.
    pub(super) fn check(&self, object: &'static SObjectDescriptor) -> Result<(), BuildQueryError> {
        match self {
            Self::Compare { field, value, .. } => {
                Self::check_filterable(object, *field)?;
                value.check(object, *field)
            }
            Self::InList { field, values } => {
                Self::check_filterable(object, *field)?;
                if values.is_empty() {
                    return Err(BuildQueryError::EmptyList {
                        object,
                        field: *field,
                    });
                }
                values
                    .iter()
                    .try_for_each(|value| value.check(object, *field))
            }
            Self::Null(field) | Self::NotNull(field) => Self::check_filterable(object, *field),
            Self::And(left, right) | Self::Or(left, right) => {
                left.check(object)?;
                right.check(object)
            }
            Self::Not(clause) => clause.check(object),
        }
    }

    /// Checks that a condition on the records of `object` can name `field`.
    pub(super) fn check_filterable(
        object: &'static SObjectDescriptor,
        field: SelectedField,
    ) -> Result<(), BuildQueryError> {
        if field.descriptor.filterable {
            Ok(())
        } else {
            Err(BuildQueryError::NotFilterable { object, field })
        }
    }
}

impl fmt::Display for Clause {
    /// Writes the condition as SOQL. A combination has parentheses of its own, because SOQL
    /// refuses `AND` beside `OR`, and `NOT` after either, without them.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Compare {
                field,
                comparison,
                value,
            } => write!(f, "{field} {comparison} {}", value.soql()),
            Self::InList { field, values } => {
                let values: Vec<String> = values.iter().map(Literal::soql).collect();
                write!(f, "{field} IN ({})", values.join(", "))
            }
            Self::Null(field) => write!(f, "{field} = null"),
            Self::NotNull(field) => write!(f, "{field} != null"),
            Self::And(left, right) => write!(f, "({left} AND {right})"),
            Self::Or(left, right) => write!(f, "({left} OR {right})"),
            Self::Not(clause) => write!(f, "(NOT {clause})"),
        }
    }
}

impl fmt::Display for Comparison {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Equal => "=",
            Self::NotEqual => "!=",
            Self::Less => "<",
            Self::LessOrEqual => "<=",
            Self::Greater => ">",
            Self::GreaterOrEqual => ">=",
        })
    }
}

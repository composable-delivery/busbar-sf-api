//! [`RecordWithParent`].

use std::fmt;
use std::marker::PhantomData;

use busbar_sf_types::sobjects::{Record, Reference, SObjectDescriptor};
use serde::de::value::MapAccessDeserializer;
use serde::de::{
    DeserializeOwned, DeserializeSeed, Deserializer, Error as _, IntoDeserializer, MapAccess,
    Visitor,
};
use serde::Deserialize;

use super::selected_record::sealed::{Parents, Selected};
use super::{SelectedField, SelectedRecord};
use sealed::{Outermost, ParentOf, Within};

/// A record `R` and the parent its reference `Ref` points to, read as `P`.
///
/// A [`Query`](super::Query) of this type selects the [`FIELDS`](Record::FIELDS) of `R` and,
/// through the reference, those of `P`. The org returns the parent under the
/// [`RELATIONSHIP_NAME`](Reference::RELATIONSHIP_NAME), which is where it is read from: an
/// answer without that name is an error, never a record with no parent.
///
/// `R` may be a `RecordWithParent` itself, of another reference, for a record with two parents.
/// [`parent_of`](Self::parent_of) reads each by its reference. A query that follows one reference
/// twice does not compile.
///
/// # Examples
///
/// ```
/// use busbar_sf_rest::{Query, QueryField, RecordWithParent};
/// use busbar_sf_types::sobjects::permission_set_assignment::{
///     references, PermissionSetAssignment, PermissionSetAssignmentField,
/// };
/// use busbar_sf_types::sobjects::user::{User, UserField};
/// use busbar_sf_types::sobjects::{Record, SObjectDescriptor};
/// use serde::Deserialize;
///
/// /// The name of a user.
/// #[derive(Debug, Deserialize)]
/// struct UserName {
///     /// `Username`.
///     #[serde(rename = "Username")]
///     username: Option<String>,
/// }
///
/// impl Record for UserName {
///     const DESCRIPTOR: &'static SObjectDescriptor = User::DESCRIPTOR;
///     type Field = UserField;
///     const FIELDS: &'static [UserField] = &[UserField::Username];
/// }
///
/// /// An assignment and the user it is made to.
/// type NamedAssignment =
///     RecordWithParent<PermissionSetAssignment, references::Assignee, UserName>;
///
/// fn describe(assignment: &NamedAssignment) -> Option<&str> {
///     let assignee = assignment.parent_of(references::Assignee)?;
///     assignee.username.as_deref()
/// }
///
/// # fn main() -> Result<(), busbar_sf_rest::BuildQueryError> {
/// let query = Query::<NamedAssignment>::new()
///     .matching(PermissionSetAssignmentField::IsActive.equals(true))?;
/// # Ok(())
/// # }
/// ```
///
/// A reference of another object does not compile. `Assignee` is a reference of
/// `PermissionSetAssignment`, not of `User`:
///
/// ```compile_fail,E0277
/// use busbar_sf_rest::{Query, RecordWithParent};
/// use busbar_sf_types::sobjects::permission_set_assignment::references;
/// use busbar_sf_types::sobjects::user::User;
///
/// let query = Query::<RecordWithParent<User, references::Assignee, User>>::new();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct RecordWithParent<R, Ref, P> {
    /// The record.
    pub record: R,
    /// The parent; `None` when the org answers none. The parents of a record with several are
    /// read by name with [`parent_of`](Self::parent_of).
    ///
    /// An org answers no parent when the reference field has no value, and also when the user
    /// who asks cannot read the parent, whose ID the reference field then still holds.
    pub parent: Option<P>,
    /// The reference from the record to the parent.
    reference: PhantomData<fn() -> Ref>,
}

impl<R, Ref, P> RecordWithParent<R, Ref, P> {
    /// Returns the parent that `reference` points to, or `None` when the org answers none: the
    /// reference field has no value, or the user who asks cannot read the parent.
    ///
    /// The call names the relationship, so it reads the same wherever the parent is in a record
    /// with several. A reference the record is not read with does not compile. The compiler
    /// infers `Position`.
    ///
    /// # Examples
    ///
    /// A user with the manager and the creator, each as a user:
    ///
    /// ```
    /// use busbar_sf_rest::RecordWithParent;
    /// use busbar_sf_types::sobjects::user::{references, User};
    ///
    /// type ManagedUser = RecordWithParent<User, references::Manager, User>;
    /// type CreatedUser = RecordWithParent<ManagedUser, references::CreatedBy, User>;
    ///
    /// fn is_created_by_manager(user: &CreatedUser) -> bool {
    ///     let manager = user.parent_of(references::Manager);
    ///     let creator = user.parent_of(references::CreatedBy);
    ///     manager.is_some_and(|manager| creator.is_some_and(|creator| manager.id == creator.id))
    /// }
    /// ```
    ///
    /// ```compile_fail,E0308
    /// use busbar_sf_rest::RecordWithParent;
    /// use busbar_sf_types::sobjects::user::{references, User};
    ///
    /// fn creator(user: &RecordWithParent<User, references::Manager, User>) -> Option<&User> {
    ///     user.parent_of(references::CreatedBy)
    /// }
    /// ```
    #[must_use]
    pub fn parent_of<Q: Reference, Position>(
        &self,
        reference: Q,
    ) -> Option<&<Self as ParentOf<Q, Position>>::Parent>
    where
        Self: ParentOf<Q, Position>,
    {
        self.parent_by(&reference)
    }
}

mod sealed {
    use std::marker::PhantomData;

    /// The parent of a record by the reference `Q`, at `Position` in the types it is read as.
    #[diagnostic::on_unimplemented(
        message = "`{Self}` is not read with the parent of the reference `{Q}`"
    )]
    pub trait ParentOf<Q, Position> {
        /// The type the parent is read as.
        type Parent;

        /// Returns the parent, or `None` when the org answers none.
        fn parent_by(&self, reference: &Q) -> Option<&Self::Parent>;
    }

    /// The position of the parent of the outermost [`RecordWithParent`](super::RecordWithParent).
    #[derive(Debug)]
    pub enum Outermost {}

    /// The position `Position` in the record inside the outermost one.
    #[derive(Debug)]
    pub struct Within<Position>(PhantomData<Position>);
}

impl<R, Q, P> ParentOf<Q, Outermost> for RecordWithParent<R, Q, P> {
    type Parent = P;

    fn parent_by(&self, _reference: &Q) -> Option<&P> {
        self.parent.as_ref()
    }
}

impl<R, Ref, P, Q, Position> ParentOf<Q, Within<Position>> for RecordWithParent<R, Ref, P>
where
    R: ParentOf<Q, Position>,
{
    type Parent = R::Parent;

    fn parent_by(&self, reference: &Q) -> Option<&R::Parent> {
        self.record.parent_by(reference)
    }
}

impl<R, Ref, P> SelectedRecord for RecordWithParent<R, Ref, P>
where
    R: SelectedRecord<Field = <Ref::From as Record>::Field>,
    Ref: Reference,
    P: Record<Field = <Ref::To as Record>::Field>,
{
    type Field = <R as SelectedRecord>::Field;
}

impl<R, Ref, P> Selected for RecordWithParent<R, Ref, P>
where
    R: SelectedRecord<Field = <Ref::From as Record>::Field>,
    Ref: Reference,
    P: Record<Field = <Ref::To as Record>::Field>,
{
    const OBJECT: &'static SObjectDescriptor = R::OBJECT;
    const HAS_FIELDS: bool = R::HAS_FIELDS && <P as Selected>::HAS_FIELDS;
    const FIELDS_ARE_OF_OBJECT: bool =
        R::FIELDS_ARE_OF_OBJECT && <P as Selected>::FIELDS_ARE_OF_OBJECT;
    const PARENTS: Option<&'static Parents> = Some(&Parents {
        name: Ref::RELATIONSHIP_NAME,
        rest: R::PARENTS,
    });

    fn fields() -> Vec<SelectedField> {
        let mut fields = R::fields();
        fields.extend(
            <P as Selected>::fields()
                .into_iter()
                .map(|field| SelectedField {
                    relationship_name: Some(Ref::RELATIONSHIP_NAME),
                    ..field
                }),
        );
        fields
    }
}

impl<'de, R, Ref, P> Deserialize<'de> for RecordWithParent<R, Ref, P>
where
    R: DeserializeOwned,
    Ref: Reference,
    P: DeserializeOwned,
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(RecordVisitor {
            types: PhantomData::<fn() -> Self>,
        })
    }
}

/// The reader of a [`RecordWithParent`] `T` from the members of one record.
struct RecordVisitor<T> {
    /// The type read.
    types: PhantomData<fn() -> T>,
}

impl<'de, R, Ref, P> Visitor<'de> for RecordVisitor<RecordWithParent<R, Ref, P>>
where
    R: DeserializeOwned,
    Ref: Reference,
    P: DeserializeOwned,
{
    type Value = RecordWithParent<R, Ref, P>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a record with its parent {}", Ref::RELATIONSHIP_NAME)
    }

    fn visit_map<A: MapAccess<'de>>(self, members: A) -> Result<Self::Value, A::Error> {
        let mut parent = None;
        let record = R::deserialize(MapAccessDeserializer::new(MembersOfRecord {
            members,
            relationship_name: Ref::RELATIONSHIP_NAME,
            parent: &mut parent,
        }))?;
        Ok(RecordWithParent {
            record,
            parent: parent.ok_or_else(|| A::Error::missing_field(Ref::RELATIONSHIP_NAME))?,
            reference: PhantomData,
        })
    }
}

/// The members of a record without its parent, which is put aside when it is met.
struct MembersOfRecord<'p, A, P> {
    /// Every member.
    members: A,
    /// The name of the parent's member.
    relationship_name: &'static str,
    /// The parent: `None` until it is met, and `Some(None)` for a record with no parent.
    parent: &'p mut Option<Option<P>>,
}

impl<'de, A: MapAccess<'de>, P: DeserializeOwned> MapAccess<'de> for MembersOfRecord<'_, A, P> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        while let Some(name) = self.members.next_key::<String>()? {
            if name != self.relationship_name {
                return seed.deserialize(name.into_deserializer()).map(Some);
            }
            *self.parent = Some(self.members.next_value()?);
        }
        Ok(None)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        self.members.next_value_seed(seed)
    }
}

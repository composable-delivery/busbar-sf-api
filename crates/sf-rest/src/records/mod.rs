//! Typed queries of the records of one object.
//!
//! | Item | |
//! |---|---|
//! | [`Query`] | the request: the records of one record type, narrowed, ordered and limited |
//! | [`Page`] | the reply: one page of those records |
//! | [`Pages`] | the replies of one query, as a stream |
//! | [`QueryField`] | the conditions and orders a field takes |
//! | [`RecordWithParent`] | a record type with the parent of a reference |

mod condition;
mod constant_text;
mod error;
mod field;
mod finite_number;
mod literal;
mod operation;
mod order;
mod page;
mod query;
mod record_with_parent;
mod selected_field;
mod selected_record;
mod semi_join;
mod semi_join_count;
mod subquery;

pub use condition::Condition;
pub use error::BuildQueryError;
pub use field::QueryField;
pub use finite_number::FiniteNumber;
pub use literal::{Literal, OrderedValue};
pub(crate) use operation::Operation;
pub use order::Order;
pub use page::{Page, Pages};
pub use query::Query;
pub use record_with_parent::RecordWithParent;
pub use selected_field::SelectedField;
pub use selected_record::SelectedRecord;
pub use semi_join::{QueryCondition, SemiJoin};
pub use semi_join_count::{NoSemiJoin, OneSemiJoin, SemiJoinCount, TwoSemiJoins};
pub use subquery::Subquery;

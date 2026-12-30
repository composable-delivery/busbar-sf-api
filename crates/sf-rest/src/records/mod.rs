//! Typed queries of the records of one object.
//!
//! | Item | |
//! |---|---|
//! | [`Query`] | the request: the records of one record type, narrowed, ordered and limited |
//! | [`Page`] | the reply: one page of those records |
//! | [`Pages`] | the replies of one query, as a stream |
//! | [`NextPage`] | the page after a [`Page`] |
//! | [`PagesPerRequest`] | the most pages of one composite request |
//! | [`CountQuery`] | the request of the number of records of a query |
//! | [`Counted`] | the reply to a [`CountQuery`] sent alone |
//! | [`QueryField`] | the conditions and orders a field takes |
//! | [`ParentField`] | a field of a parent, in a condition |
//! | [`RecordWithParent`] | a record type with the parent of a reference |
//! | [`GroupedQuery`] | the request of the groups of the records of one object |
//! | [`GroupedRecord`] | a type that states the group fields and the aggregates of a group |
//! | [`GroupedRecords`] | the groups of one query, as a stream |
//! | [`GroupedPage`] | the groups of one answer, the reply to a part of a batch |
//! | [`NextGroups`] | the groups after those of a page |
//! | [`RetrievedRecords`] | the records of given IDs, as a stream |
//! | [`RetrievedRecord`] | the record of one of those IDs, or that the org gave none |

mod aggregate;
mod column;
mod column_alias;
mod composite_pages;
mod condition;
mod constant_text;
mod count_query;
mod counted;
mod error;
mod field;
mod finite_number;
mod group_field;
mod group_key;
mod grouped_page;
mod grouped_query;
mod grouped_record;
mod grouped_records;
mod grouped_request;
mod literal;
mod member_names;
mod next_groups;
mod operation;
mod order;
mod page;
mod pages_per_request;
mod pages_read;
mod parent_field;
mod query;
mod record_with_parent;
mod retrieved_record;
mod retrieved_records;
mod selected_field;
mod selected_record;
mod semi_join;
mod semi_join_count;
mod subquery;

pub use aggregate::{Aggregate, AggregateFunction};
pub use condition::Condition;
pub(crate) use constant_text::is_same_text;
pub use count_query::CountQuery;
pub use counted::Counted;
pub use error::BuildQueryError;
pub use field::QueryField;
pub use finite_number::FiniteNumber;
pub use group_field::GroupField;
pub use grouped_page::GroupedPage;
pub use grouped_query::GroupedQuery;
pub use grouped_record::GroupedRecord;
pub use grouped_records::GroupedRecords;
pub use literal::{Literal, OrderedValue};
pub use next_groups::NextGroups;
pub use operation::NextPage;
pub(crate) use operation::Operation;
pub use order::Order;
pub use page::{Page, Pages};
pub use pages_per_request::PagesPerRequest;
pub(crate) use pages_read::PagesRead;
pub use parent_field::ParentField;
pub use query::Query;
pub use record_with_parent::RecordWithParent;
pub use retrieved_record::RetrievedRecord;
pub use retrieved_records::RetrievedRecords;
pub use selected_field::SelectedField;
pub use selected_record::SelectedRecord;
pub use semi_join::{QueryCondition, SemiJoin};
pub use semi_join_count::{NoSemiJoin, OneSemiJoin, SemiJoinCount, TwoSemiJoins};
pub use subquery::Subquery;

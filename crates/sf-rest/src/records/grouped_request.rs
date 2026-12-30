//! [`GroupedRequest`]: the request of one answer to a grouped query.

use std::fmt;
use std::marker::PhantomData;

use busbar_sf_client::{RequestBuilder, SalesforceClient};
use busbar_sf_types::sobjects::{Record, RecordField, SObjectDescriptor};

use super::condition::{Clause, Comparison};
use super::group_key::GroupKey;
use super::grouped_page::{GroupedBody, KeyedRecord};
use super::operation::Operation;
use super::query::QueryResource;
use super::semi_join::Conjunct;
use super::subquery::Where;
use super::{GroupField, GroupedPage, GroupedRecord, Literal, NextGroups, SelectedField};
use crate::error::{Error, ErrorKind};

/// The most groups an org gives in one answer to a query with `GROUP BY`.
const MOST_GROUPS: usize = 2_000;

/// The request of one answer to a [`GroupedQuery`](super::GroupedQuery): the first, or one after
/// it.
pub(crate) struct GroupedRequest<G> {
    /// The conditions on the records, which all hold; empty for every record.
    pub(super) conjuncts: Vec<Conjunct>,
    /// The condition that the group field the read goes on from has the value the answer begins
    /// with, or one after it; `None` for the first answer.
    start: Option<Conjunct>,
    /// The type of a record.
    record: PhantomData<fn() -> G>,
}

/// The groups one answer brings, with what follows them.
pub(super) struct AnsweredGroups<G> {
    /// The groups, each whole.
    pub(super) records: Vec<G>,
    /// What follows them.
    pub(super) rest: Rest<G>,
}

/// What follows the groups of one answer.
pub(super) enum Rest<G> {
    /// Nothing: they are the last.
    Nothing,
    /// The groups of another request.
    Next(GroupedRequest<G>),
    /// Groups no request asks for, with the error that says so.
    Unread(Error),
}

impl<G> GroupedRequest<G> {
    /// Returns the request of the first answer for the records every one of `conjuncts` holds for.
    pub(super) fn first(conjuncts: Vec<Conjunct>) -> Self {
        Self {
            conjuncts,
            start: None,
            record: PhantomData,
        }
    }
}

impl<G: GroupedRecord> GroupedRequest<G> {
    /// The facts of the object whose records are grouped.
    pub(super) const OBJECT: &'static SObjectDescriptor =
        <<G::Field as RecordField>::Record as Record>::DESCRIPTOR;

    /// Returns the request as SOQL.
    pub(super) fn soql(&self) -> String {
        let groups = G::GROUPS.iter().map(ToString::to_string);
        let aggregates = G::AGGREGATES.iter().map(ToString::to_string);
        let selected: Vec<String> = groups.chain(aggregates).collect();
        let conjuncts: Vec<&Conjunct> = self.conjuncts.iter().chain(&self.start).collect();
        let mut soql = format!(
            "SELECT {} FROM {}{}",
            selected.join(", "),
            Self::OBJECT.api_name,
            Where(&conjuncts)
        );
        // Without a group field there is one group, and SOQL refuses a limit beside it.
        if !G::GROUPS.is_empty() {
            let fields: Vec<String> = G::GROUPS
                .iter()
                .map(|group| group.selected().to_string())
                .collect();
            soql.push_str(" GROUP BY ");
            soql.push_str(&fields.join(", "));
            if let Some(key) = GroupKey::of::<G>() {
                soql.push_str(&format!(" ORDER BY {}", key.field));
            }
            soql.push_str(&format!(" LIMIT {MOST_GROUPS}"));
        }
        soql
    }

    /// Returns the address that answers with the groups.
    pub(super) fn resource(&self) -> QueryResource {
        QueryResource::of_data_api(self.soql())
    }

    /// Returns the groups of `answer`, the org's answer to this request.
    ///
    /// The groups of the last key of a full answer may go on after it, so they are left to the
    /// next request.
    pub(super) fn read(&self, answer: GroupedBody<G>) -> AnsweredGroups<G> {
        let GroupedBody { done, mut records } = answer;
        let is_full = records.len() >= MOST_GROUPS || !done;
        let rest = if is_full && !G::GROUPS.is_empty() {
            self.after(&mut records)
        } else {
            Rest::Nothing
        };
        AnsweredGroups {
            records: records.into_iter().map(|keyed| keyed.record).collect(),
            rest,
        }
    }

    /// Returns what follows the groups `records` of a full answer, and takes the groups the next
    /// request reads again out of them.
    fn after(&self, records: &mut Vec<KeyedRecord<G>>) -> Rest<G> {
        let object = Self::OBJECT;
        let Some(GroupKey { field, .. }) = GroupKey::of::<G>() else {
            let fields = G::GROUPS.iter().map(GroupField::selected).collect();
            return Rest::Unread(Error::new(ErrorKind::KeyNotContinued { object, fields }));
        };
        let last = records.last().and_then(|record| record.key.clone());
        let of_last = records.iter().position(|record| record.key == last);
        match (last, of_last) {
            (Some(last), Some(first)) if first > 0 => {
                records.truncate(first);
                Rest::Next(self.starting(field, last))
            }
            (key, _) => Rest::Unread(Error::new(ErrorKind::KeyFillsAnswer { object, field, key })),
        }
    }

    /// Returns the request of the same groups from the value `key` of `field` on.
    fn starting(&self, field: SelectedField, key: Literal) -> Self {
        Self {
            start: Some(Conjunct::Clause(Clause::Compare {
                field,
                comparison: Comparison::GreaterOrEqual,
                value: key,
            })),
            ..self.clone()
        }
    }
}

impl<G> AnsweredGroups<G> {
    /// Returns the groups as the reply to a part of a batch.
    pub(super) fn into_page(self) -> GroupedPage<G> {
        let next = match self.rest {
            Rest::Nothing => Ok(None),
            Rest::Next(request) => Ok(Some(NextGroups::new(request))),
            Rest::Unread(error) => Err(error),
        };
        GroupedPage {
            records: self.records,
            next,
        }
    }
}

impl<G: GroupedRecord> Operation for GroupedRequest<G> {
    type Reply = GroupedBody<G>;

    fn request(&self, client: &SalesforceClient) -> busbar_sf_client::Result<RequestBuilder> {
        Ok(self.resource().request(client, None))
    }
}

impl<G> Clone for GroupedRequest<G> {
    fn clone(&self) -> Self {
        Self {
            conjuncts: self.conjuncts.clone(),
            start: self.start.clone(),
            record: PhantomData,
        }
    }
}

impl<G> fmt::Debug for GroupedRequest<G> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GroupedRequest")
            .field("conjuncts", &self.conjuncts)
            .field("start", &self.start)
            .finish()
    }
}

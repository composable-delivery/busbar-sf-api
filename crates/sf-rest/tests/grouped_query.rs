//! Grouped queries, against an org whose answers have the structure recorded from a real org.
//!
//! An answer cut by its `LIMIT` was recorded with a limit of two. One of 2,000 groups repeats that
//! structure.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use busbar_sf_client::{
    BoxError, ClientConfig, HttpRequest, HttpResponse, SalesforceClient, SfHttpClient, API_VERSION,
};
use busbar_sf_rest::{
    Aggregate, ErrorKind, GroupField, GroupedQuery, GroupedRecord, Literal, ParentField, PartError,
    Query, QueryField, RequestWay, SalesforceRestClient, StatusCode, Subquery,
};
use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::apex_class::ApexClassField;
use busbar_sf_types::sobjects::permission_set::PermissionSetField;
use busbar_sf_types::sobjects::permission_set_assignment::{
    references, PermissionSetAssignment, PermissionSetAssignmentField as AssignmentField,
};
use busbar_sf_types::sobjects::user::{UserField, UserUserTypeValue};
use busbar_sf_types::sobjects::{DateTime, Picklist, RecordField};
use bytes::Bytes;
use futures::TryStreamExt;
use serde::Deserialize;
use serde_json::{json, Value};

type TestResult = Result<(), BoxError>;

/// The assignments of one permission set.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct SetAssignments {
    /// `PermissionSetId`.
    #[serde(rename = "PermissionSetId")]
    permission_set: Option<RecordId>,
    /// `COUNT(Id)`.
    assignments: u64,
    /// `COUNT_DISTINCT(AssigneeId)`.
    users: u64,
    /// `MIN(SystemModstamp)`.
    earliest: Option<DateTime>,
    /// `MAX(SystemModstamp)`.
    latest: Option<DateTime>,
}

impl GroupedRecord for SetAssignments {
    type Field = AssignmentField;
    const GROUPS: &'static [GroupField<AssignmentField>] =
        &[GroupField::new(&AssignmentField::PermissionSetId)];
    const AGGREGATES: &'static [Aggregate<AssignmentField>] = &[
        Aggregate::count("assignments"),
        Aggregate::count_distinct(&AssignmentField::AssigneeId, "users"),
        Aggregate::min(&AssignmentField::SystemModstamp, "earliest"),
        Aggregate::max(&AssignmentField::SystemModstamp, "latest"),
    ];
}

/// The number of users of some assignments.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct AssignedUsers {
    /// `COUNT_DISTINCT(AssigneeId)`.
    users: u64,
}

impl GroupedRecord for AssignedUsers {
    type Field = AssignmentField;
    const GROUPS: &'static [GroupField<AssignmentField>] = &[];
    const AGGREGATES: &'static [Aggregate<AssignmentField>] = &[Aggregate::count_distinct(
        &AssignmentField::AssigneeId,
        "users",
    )];
}

/// The assignments of one user through one permission set group.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct GroupUser {
    /// `PermissionSetGroupId`.
    #[serde(rename = "PermissionSetGroupId")]
    group: Option<RecordId>,
    /// `AssigneeId`.
    #[serde(rename = "AssigneeId")]
    user: RecordId,
    /// `COUNT(Id)`.
    n: u64,
}

impl GroupedRecord for GroupUser {
    type Field = AssignmentField;
    const GROUPS: &'static [GroupField<AssignmentField>] = &[
        GroupField::new(&AssignmentField::PermissionSetGroupId),
        GroupField::new(&AssignmentField::AssigneeId),
    ];
    const AGGREGATES: &'static [Aggregate<AssignmentField>] = &[Aggregate::count("n")];
}

/// The users of one permission set group.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct GroupUsers {
    /// `PermissionSetGroupId`.
    #[serde(rename = "PermissionSetGroupId")]
    group: Option<RecordId>,
    /// `COUNT(Id)`.
    n: u64,
}

impl GroupedRecord for GroupUsers {
    type Field = AssignmentField;
    const GROUPS: &'static [GroupField<AssignmentField>] =
        &[GroupField::new(&AssignmentField::PermissionSetGroupId)];
    const AGGREGATES: &'static [Aggregate<AssignmentField>] = &[Aggregate::count("n")];
}

/// The users of one type and one manager.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct ManagedUsers {
    /// `UserType`.
    #[serde(rename = "UserType")]
    user_type: Option<Picklist<UserUserTypeValue>>,
    /// `ManagerId`.
    #[serde(rename = "ManagerId")]
    manager: Option<RecordId>,
    /// `COUNT(Id)`.
    n: u64,
}

impl GroupedRecord for ManagedUsers {
    type Field = UserField;
    const GROUPS: &'static [GroupField<UserField>] = &[
        GroupField::new(&UserField::UserType),
        GroupField::new(&UserField::ManagerId),
    ];
    const AGGREGATES: &'static [Aggregate<UserField>] = &[Aggregate::count("n")];
}

/// An org that gives its answers in order and keeps each request it received.
#[derive(Clone, Default)]
struct Org {
    /// The answers not given yet.
    answers: Arc<Mutex<VecDeque<HttpResponse>>>,
    /// The requests received.
    requests: Arc<Mutex<Vec<HttpRequest>>>,
}

impl Org {
    /// The org, with `answer` as its next answer.
    fn answering(self, status: u16, answer: &Value) -> Self {
        let response = http::Response::builder()
            .status(status)
            .header("Content-Type", "application/json;charset=UTF-8")
            .header("Sforce-Limit-Info", "api-usage=25/15000")
            .body(Bytes::from(answer.to_string()))
            .expect("a status, two headers and a body make a response");
        self.answers
            .lock()
            .expect("no test panicked")
            .push_back(response);
        self
    }

    /// The org, with an answer that holds `groups` next.
    fn grouping(self, groups: &[Value]) -> Self {
        self.answering(200, &grouped(groups))
    }

    /// A client of the org.
    fn client(&self) -> SalesforceRestClient {
        let org = self.clone();
        let service = tower::service_fn(move |request: HttpRequest| {
            org.requests.lock().expect("no test panicked").push(request);
            let answer = org.answers.lock().expect("no test panicked").pop_front();
            async move { answer.ok_or_else(|| BoxError::from("the org has no answer left")) }
        });
        let config = ClientConfig::builder().without_retry().build();
        SalesforceRestClient::from_client(SalesforceClient::with_http_client(
            "https://example.my.salesforce.com",
            SfHttpClient::with_service(service, config),
        ))
    }

    /// The query text of each request received, in order, each sent to the query resource of the
    /// data API.
    fn queries(&self) -> Vec<String> {
        let requests = self.requests.lock().expect("no test panicked");
        requests
            .iter()
            .map(|request| {
                let url = url::Url::parse(&request.uri().to_string())
                    .expect("a request has an absolute URL");
                assert_eq!(url.path(), format!("/services/data/v{API_VERSION}/query"));
                let (_, soql) = url
                    .query_pairs()
                    .find(|(name, _)| name == "q")
                    .expect("a query request has the parameter q");
                soql.into_owned()
            })
            .collect()
    }

    /// The query text the org receives for `query`, which it answers with no group.
    async fn soql_of<G, N>(query: GroupedQuery<G, N>) -> Result<String, BoxError>
    where
        G: GroupedRecord + Send + 'static,
        N: busbar_sf_rest::SemiJoinCount,
    {
        let org = Self::default().grouping(&[]);
        let groups: Vec<G> = org.client().grouped_records(query).try_collect().await?;
        assert_eq!(groups.len(), 0);
        Ok(org.queries().remove(0))
    }
}

/// The answer that holds `groups`. An org says it is done also of an answer its `LIMIT` cut.
fn grouped(groups: &[Value]) -> Value {
    json!({"totalSize": groups.len(), "done": true, "records": groups})
}

/// One group with its `columns`, as an org writes it.
fn group(columns: Value) -> Value {
    let mut group = json!({"attributes": {"type": "AggregateResult"}});
    for (name, value) in columns.as_object().expect("the columns are an object") {
        group[name] = value.clone();
    }
    group
}

/// The groups of `users` users of the permission set group `of`, the first of number `first`.
fn users_of(of: Option<&str>, first: usize, users: usize) -> Vec<Value> {
    (first..first + users)
        .map(|user| {
            group(json!({
                "PermissionSetGroupId": of,
                "AssigneeId": format!("005{user:012}AAA"),
                "n": 1,
            }))
        })
        .collect()
}

const FIRST_GROUP: &str = "0PG000000000001GAA";
const SECOND_GROUP: &str = "0PG000000000002GAA";

/// The most groups an org gives in one answer.
const FULL: usize = 2_000;

const USERS_OF_GROUPS: &str = "SELECT PermissionSetGroupId, AssigneeId, COUNT(Id) n \
     FROM PermissionSetAssignment GROUP BY PermissionSetGroupId, AssigneeId \
     ORDER BY PermissionSetGroupId LIMIT 2000";

#[tokio::test]
async fn each_group_arrives_as_the_type_that_states_its_fields_and_aggregates() -> TestResult {
    let org = Org::default().grouping(&[
        group(json!({
            "PermissionSetId": null,
            "assignments": 13,
            "users": 12,
            "earliest": "2024-04-01T12:34:56.000+0000",
            "latest": "2024-04-02T12:34:56.000+0000",
        })),
        group(json!({
            "PermissionSetId": "0PS000000000001GAA",
            "assignments": 3,
            "users": 2,
            "earliest": "2024-05-01T12:34:56.000+0000",
            "latest": "2024-05-02T12:34:56.000+0000",
        })),
    ]);

    let mut sets = org
        .client()
        .grouped_records(GroupedQuery::<SetAssignments>::new()?);
    let mut read = Vec::new();
    while let Some(set) = sets.try_next().await? {
        read.push(set);
    }

    assert_eq!(
        read,
        [
            SetAssignments {
                permission_set: None,
                assignments: 13,
                users: 12,
                earliest: Some("2024-04-01T12:34:56Z".parse()?),
                latest: Some("2024-04-02T12:34:56Z".parse()?),
            },
            SetAssignments {
                permission_set: Some("0PS000000000001".parse()?),
                assignments: 3,
                users: 2,
                earliest: Some("2024-05-01T12:34:56Z".parse()?),
                latest: Some("2024-05-02T12:34:56Z".parse()?),
            },
        ]
    );
    assert_eq!(
        org.queries(),
        [
            "SELECT PermissionSetId, COUNT(Id) assignments, COUNT_DISTINCT(AssigneeId) users, \
             MIN(SystemModstamp) earliest, MAX(SystemModstamp) latest \
             FROM PermissionSetAssignment GROUP BY PermissionSetId \
             ORDER BY PermissionSetId LIMIT 2000"
        ]
    );
    let [request] = sets.requests() else {
        return Err("one request was sent".into());
    };
    assert_eq!(request.way, RequestWay::Alone);
    assert_eq!(request.sends, 1);
    let usage = request.api_usage.ok_or("the usage of the answer")?;
    assert_eq!((usage.used, usage.limit), (25, 15000));
    Ok(())
}

#[tokio::test]
async fn a_type_without_group_fields_is_one_group_of_every_record() -> TestResult {
    let org = Org::default().grouping(&[group(json!({"users": 0}))]);

    let counted: Vec<AssignedUsers> = org
        .client()
        .grouped_records(GroupedQuery::new()?)
        .try_collect()
        .await?;

    assert_eq!(counted, [AssignedUsers { users: 0 }]);
    // SOQL refuses LIMIT beside an aggregate without GROUP BY.
    assert_eq!(
        org.queries(),
        ["SELECT COUNT_DISTINCT(AssigneeId) users FROM PermissionSetAssignment"]
    );
    Ok(())
}

#[tokio::test]
async fn fields_of_a_parent_are_grouped_by_and_aggregated() -> TestResult {
    /// The failed sign-ins of the assigned users of one profile.
    #[derive(Debug, Deserialize)]
    #[expect(dead_code, reason = "the org answers no group")]
    struct ProfileLogins {
        /// `Assignee.ProfileId`.
        assignee_profile: Option<RecordId>,
        /// `SUM(Assignee.NumberOfFailedLogins)`.
        failed_logins: Option<f64>,
    }

    impl GroupedRecord for ProfileLogins {
        type Field = AssignmentField;
        const GROUPS: &'static [GroupField<AssignmentField>] = &[GroupField::of_parent(
            &ParentField::new(references::Assignee, UserField::ProfileId),
            "assignee_profile",
        )];
        const AGGREGATES: &'static [Aggregate<AssignmentField>] = &[Aggregate::sum(
            &ParentField::new(references::Assignee, UserField::NumberOfFailedLogins),
            "failed_logins",
        )];
    }

    let soql = Org::soql_of(GroupedQuery::<ProfileLogins>::new()?).await?;

    assert_eq!(
        soql,
        "SELECT Assignee.ProfileId assignee_profile, \
         SUM(Assignee.NumberOfFailedLogins) failed_logins \
         FROM PermissionSetAssignment GROUP BY Assignee.ProfileId \
         ORDER BY Assignee.ProfileId LIMIT 2000"
    );
    Ok(())
}

#[tokio::test]
async fn the_records_grouped_are_narrowed_as_those_of_a_query() -> TestResult {
    let class_authors = Subquery::new(ApexClassField::CreatedById);
    let active = ParentField::new(references::Assignee, UserField::IsActive).equals(true);
    let query = GroupedQuery::<GroupUsers>::new()?
        .matching(active)?
        .matching(
            AssignmentField::AssigneeId
                .in_subquery(class_authors)
                .and(AssignmentField::IsRevoked.equals(false)),
        )?;

    let soql = Org::soql_of(query).await?;

    assert_eq!(
        soql,
        "SELECT PermissionSetGroupId, COUNT(Id) n FROM PermissionSetAssignment \
         WHERE Assignee.IsActive = true \
         AND AssigneeId IN (SELECT CreatedById FROM ApexClass) AND IsRevoked = false \
         GROUP BY PermissionSetGroupId ORDER BY PermissionSetGroupId LIMIT 2000"
    );
    Ok(())
}

#[tokio::test]
async fn groups_beyond_one_answer_are_read_on_from_the_last_key_and_given_once() -> TestResult {
    // The full answer ends within the users of the second group, of whom there are 1,200.
    let no_group = users_of(None, 0, 1);
    let first_group = users_of(Some(FIRST_GROUP), 0, 1_000);
    let second_group = users_of(Some(SECOND_GROUP), 0, 1_200);
    let full: Vec<Value> = [&no_group, &first_group, &second_group]
        .into_iter()
        .flatten()
        .take(FULL)
        .cloned()
        .collect();
    let org = Org::default().grouping(&full).grouping(&second_group);
    let active = AssignmentField::IsActive.equals(true);
    let query = GroupedQuery::<GroupUser>::new()?.matching(active)?;

    let mut groups = org.client().grouped_records(query);
    let mut read = vec![groups.try_next().await?.ok_or("a first group")?];
    assert_eq!(groups.requests().len(), 1, "one answer was asked for");
    while let Some(group) = groups.try_next().await? {
        read.push(group);
    }

    let expected = [no_group, first_group, second_group]
        .concat()
        .into_iter()
        .map(serde_json::from_value)
        .collect::<Result<Vec<GroupUser>, _>>()?;
    assert!(read == expected, "{} of {}", read.len(), expected.len());
    let tail = "GROUP BY PermissionSetGroupId, AssigneeId ORDER BY PermissionSetGroupId LIMIT 2000";
    let head = "SELECT PermissionSetGroupId, AssigneeId, COUNT(Id) n FROM PermissionSetAssignment \
                WHERE IsActive = true";
    assert_eq!(
        org.queries(),
        [
            format!("{head} {tail}"),
            format!("{head} AND PermissionSetGroupId >= '{SECOND_GROUP}' {tail}"),
        ]
    );
    let ways: Vec<_> = groups.requests().iter().map(|sent| sent.way).collect();
    assert_eq!(ways, [RequestWay::Alone, RequestWay::Alone]);
    Ok(())
}

#[tokio::test]
async fn a_key_that_fills_an_answer_ends_the_groups_with_an_error_that_names_it() -> TestResult {
    for key in [Some(FIRST_GROUP), None] {
        let org = Org::default().grouping(&users_of(key, 0, FULL));
        let mut groups = org
            .client()
            .grouped_records(GroupedQuery::<GroupUser>::new()?);

        let mut read = 0;
        let error = loop {
            match groups.try_next().await {
                Ok(Some(_)) => read += 1,
                Ok(None) => return Err("groups are left that were not read".into()),
                Err(error) => break error,
            }
        };

        assert_eq!(read, FULL);
        let value = key.map(str::parse::<RecordId>).transpose()?;
        let ErrorKind::KeyFillsAnswer { field, key, .. } = &error.kind else {
            return Err(error.into());
        };
        assert_eq!(
            field.descriptor,
            AssignmentField::PermissionSetGroupId.descriptor()
        );
        assert_eq!(*key, value.map(Literal::from));
        assert!(groups.try_next().await?.is_none());
        assert_eq!(org.queries(), [USERS_OF_GROUPS]);
    }
    Ok(())
}

#[tokio::test]
async fn groups_of_text_and_an_id_are_read_on_from_the_id() -> TestResult {
    let managed = |managers: std::ops::Range<usize>| -> Vec<Value> {
        managers
            .map(|manager| {
                group(json!({
                    "UserType": "Standard",
                    "ManagerId": format!("005{manager:012}AAA"),
                    "n": 1,
                }))
            })
            .collect()
    };
    let org = Org::default()
        .grouping(&managed(0..FULL))
        .grouping(&managed(FULL - 1..FULL + 1));

    let read: Vec<ManagedUsers> = org
        .client()
        .grouped_records(GroupedQuery::new()?)
        .try_collect()
        .await?;

    let expected = managed(0..FULL + 1)
        .into_iter()
        .map(serde_json::from_value)
        .collect::<Result<Vec<ManagedUsers>, _>>()?;
    assert!(read == expected, "{} of {}", read.len(), expected.len());
    let head = "SELECT UserType, ManagerId, COUNT(Id) n FROM User";
    let tail = "GROUP BY UserType, ManagerId ORDER BY ManagerId LIMIT 2000";
    let last: RecordId = format!("005{:012}AAA", FULL - 1).parse()?;
    assert_eq!(
        org.queries(),
        [
            format!("{head} {tail}"),
            format!("{head} WHERE ManagerId >= '{last}' {tail}"),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn a_full_answer_of_groups_of_text_ends_the_groups_with_an_error() -> TestResult {
    /// The users of one department.
    #[derive(Debug, Deserialize)]
    #[expect(dead_code, reason = "the groups are only counted")]
    struct DepartmentUsers {
        /// `Department`.
        #[serde(rename = "Department")]
        department: Option<String>,
        /// `COUNT(Id)`.
        n: u64,
    }

    impl GroupedRecord for DepartmentUsers {
        type Field = UserField;
        const GROUPS: &'static [GroupField<UserField>] = &[GroupField::new(&UserField::Department)];
        const AGGREGATES: &'static [Aggregate<UserField>] = &[Aggregate::count("n")];
    }

    let departments: Vec<Value> = (0..FULL)
        .map(|number| group(json!({"Department": format!("Department {number}"), "n": 1})))
        .collect();
    let org = Org::default().grouping(&departments);
    let mut groups = org
        .client()
        .grouped_records(GroupedQuery::<DepartmentUsers>::new()?);

    let mut read = 0;
    let error = loop {
        match groups.try_next().await {
            Ok(Some(_)) => read += 1,
            Ok(None) => return Err("groups may be left that were not read".into()),
            Err(error) => break error,
        }
    };

    assert_eq!(read, FULL);
    assert!(
        matches!(error.kind, ErrorKind::KeyNotContinued { .. }),
        "{error}"
    );
    assert_eq!(
        error.to_string(),
        "one answer is full and no read goes on from a group field of User (Department), \
         so groups after it may be unread"
    );
    assert_eq!(org.queries().len(), 1);
    Ok(())
}

#[tokio::test]
async fn grouped_queries_are_parts_of_one_batch() -> TestResult {
    let part = |groups: &[Value]| json!({"statusCode": 200, "result": grouped(groups)});
    let first_group = users_of(Some(FIRST_GROUP), 0, FULL - 1);
    let second_group = users_of(Some(SECOND_GROUP), 0, 1);
    let full = [first_group, second_group.clone()].concat();
    let org = Org::default()
        .answering(
            200,
            &json!({
                "hasErrors": true,
                "results": [
                    part(&[group(json!({"PermissionSetGroupId": FIRST_GROUP, "n": 2}))]),
                    part(&full),
                    part(&users_of(Some(FIRST_GROUP), 0, FULL)),
                    {
                        "statusCode": 400,
                        "result": [{
                            "errorCode": "INVALID_FIELD",
                            "message": "No such column 'IsRevoked' on entity 'PermissionSetAssignment'.",
                        }],
                    },
                    {"statusCode": 200, "result": {"totalSize": 7, "done": true, "records": []}},
                ],
            }),
        )
        .grouping(&second_group)
        .answering(
            200,
            &json!({"hasErrors": false, "results": [part(&second_group)]}),
        );
    let client = org.client();
    let users = GroupedQuery::<GroupUser>::new()?;
    let revoked =
        GroupedQuery::<AssignedUsers>::new()?.matching(AssignmentField::IsRevoked.equals(true))?;

    let batched = client
        .batch((
            GroupedQuery::<GroupUsers>::new()?,
            users.clone(),
            users,
            revoked,
            Query::<PermissionSetAssignment>::new().count(),
        ))
        .await;

    let ways: Vec<_> = batched.requests.iter().map(|sent| sent.way).collect();
    assert_eq!(ways, [RequestWay::CompositeBatch]);
    let (whole, full, one_key, refused, count) = batched.replies;
    let whole = whole?;
    assert_eq!(
        whole.records,
        [GroupUsers {
            group: Some(FIRST_GROUP.parse()?),
            n: 2,
        }]
    );
    assert!(whole.next?.is_none());
    let one_key = one_key?;
    assert_eq!(one_key.records.len(), FULL);
    let Err(error) = one_key.next else {
        return Err("the groups of the key may be more than the answer holds".into());
    };
    assert!(
        matches!(error.kind, ErrorKind::KeyFillsAnswer { .. }),
        "{error}"
    );
    let Err(PartError::Refused(refusal)) = refused else {
        return Err("the org has no such field".into());
    };
    assert_eq!(
        refusal.errors[0].code.listed(),
        Some(StatusCode::INVALIDFIELD)
    );
    assert_eq!(count?, 7);

    // The full answer is read on from its last key, whose groups it leaves to the next.
    let full = full?;
    assert_eq!(full.records.len(), FULL - 1);
    let next = full.next?.ok_or("the groups after these")?;
    let alone = client.grouped_records_after(next.clone());
    let after: Vec<GroupUser> = alone.try_collect().await?;
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].group, Some(SECOND_GROUP.parse()?));
    let page = client.batch(next).await.replies?;
    assert_eq!(page.records, after);
    assert!(page.next?.is_none());
    Ok(())
}

#[tokio::test]
async fn a_grouped_query_refused_for_a_field_is_repeated_for_a_type_without_it() -> TestResult {
    let org = Org::default()
        .answering(
            400,
            &json!([{
                "message": "No such column 'SystemModstamp' on entity 'PermissionSetAssignment'.",
                "errorCode": "INVALID_FIELD",
            }]),
        )
        .grouping(&[group(json!({"users": 4}))]);
    let client = org.client();
    let query =
        GroupedQuery::<SetAssignments>::new()?.matching(AssignmentField::IsActive.equals(true))?;

    let mut refused = client.grouped_records(query.clone());
    let error = refused
        .try_next()
        .await
        .expect_err("the org has no such field");
    let counted: Vec<AssignedUsers> = client
        .grouped_records(query.reading_as()?)
        .try_collect()
        .await?;

    let answer = error.api_errors().ok_or("the org's errors")?;
    assert_eq!(answer.status, 400);
    assert_eq!(
        answer.errors[0].code.listed(),
        Some(StatusCode::INVALIDFIELD)
    );
    assert_eq!(refused.requests().len(), 1, "a refused request is stated");
    assert!(refused.try_next().await?.is_none());
    assert_eq!(counted, [AssignedUsers { users: 4 }]);
    assert_eq!(
        org.queries()[1],
        "SELECT COUNT_DISTINCT(AssigneeId) users FROM PermissionSetAssignment \
         WHERE IsActive = true"
    );
    Ok(())
}

#[test]
fn a_column_the_query_cannot_hold_is_refused_by_name_before_a_request() {
    /// A group of a field of a parent that is not groupable.
    #[derive(Debug, Deserialize)]
    struct ByLogin {}

    impl GroupedRecord for ByLogin {
        type Field = AssignmentField;
        const GROUPS: &'static [GroupField<AssignmentField>] = &[GroupField::of_parent(
            &ParentField::new(references::Assignee, UserField::LastLoginDate),
            "last_login",
        )];
        const AGGREGATES: &'static [Aggregate<AssignmentField>] = &[];
    }

    /// The sum of a field that holds text.
    #[derive(Debug, Deserialize)]
    struct SumOfNames {}

    impl GroupedRecord for SumOfNames {
        type Field = AssignmentField;
        const GROUPS: &'static [GroupField<AssignmentField>] = &[];
        const AGGREGATES: &'static [Aggregate<AssignmentField>] = &[Aggregate::sum(
            &ParentField::new(references::PermissionSet, PermissionSetField::Name),
            "names",
        )];
    }

    /// The latest change to every assignment, with an alias that is not the name of its member.
    #[derive(Debug, Deserialize)]
    #[expect(dead_code, reason = "no record is read")]
    struct LatestChange {
        /// `MAX(SystemModstamp)`.
        latest: Option<DateTime>,
    }

    impl GroupedRecord for LatestChange {
        type Field = AssignmentField;
        const GROUPS: &'static [GroupField<AssignmentField>] = &[];
        const AGGREGATES: &'static [Aggregate<AssignmentField>] =
            &[Aggregate::max(&AssignmentField::SystemModstamp, "lastest")];
    }

    /// The profiles of the assigned users, under two aliases.
    #[derive(Debug, Deserialize)]
    #[expect(dead_code, reason = "no record is read")]
    struct ProfileTwice {
        /// `Assignee.ProfileId`.
        profile: Option<RecordId>,
        /// `Assignee.ProfileId`.
        same_profile: Option<RecordId>,
    }

    impl GroupedRecord for ProfileTwice {
        type Field = AssignmentField;
        const GROUPS: &'static [GroupField<AssignmentField>] = &[
            GroupField::of_parent(
                &ParentField::new(references::Assignee, UserField::ProfileId),
                "profile",
            ),
            GroupField::of_parent(
                &ParentField::new(references::Assignee, UserField::ProfileId),
                "same_profile",
            ),
        ];
        const AGGREGATES: &'static [Aggregate<AssignmentField>] = &[];
    }

    /// The message of the refusal of `G`; empty when it is not refused.
    fn refusal<G: GroupedRecord>() -> String {
        GroupedQuery::<G>::new().map_or_else(|error| error.to_string(), |_| String::new())
    }

    let refusals = [
        refusal::<ByLogin>(),
        refusal::<SumOfNames>(),
        refusal::<LatestChange>(),
        refusal::<ProfileTwice>(),
    ];

    assert_eq!(
        refusals,
        [
            "PermissionSetAssignment.Assignee.LastLoginDate cannot be grouped by",
            "PermissionSetAssignment.PermissionSet.Name is of type string, which SUM does not take",
            "no member of the grouped record of PermissionSetAssignment reads the column lastest",
            "PermissionSetAssignment.Assignee.ProfileId is grouped by twice",
        ]
    );
}

//! Typed queries of records, against an org whose answers have the structure real orgs gave.

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use busbar_sf_client::{
    BoxError, ClientConfig, HttpRequest, HttpResponse, SalesforceClient, SfHttpClient, API_VERSION,
};
use busbar_sf_rest::{
    BuildQueryError, Condition, FiniteNumber, ParentField, Query, QueryField, RecordWithParent,
    RequestWay, SalesforceRestClient, SelectedField, SelectedRecord, SemiJoinCount, StatusCode,
    Subquery,
};
use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::active_scratch_org::{self, ActiveScratchOrg};
use busbar_sf_types::sobjects::apex_class::{ApexClass, ApexClassField, ApexClassStatusValue};
use busbar_sf_types::sobjects::permission_set::{PermissionSet, PermissionSetField};
use busbar_sf_types::sobjects::permission_set_assignment::{
    references, PermissionSetAssignment, PermissionSetAssignmentField,
};
use busbar_sf_types::sobjects::scratch_org_info::ScratchOrgInfoField;
use busbar_sf_types::sobjects::user::{self, User, UserField, UserUserTypeValue};
use busbar_sf_types::sobjects::{DateTime, Picklist, Record, RecordField, SObjectDescriptor};
use bytes::Bytes;
use futures::TryStreamExt;
use serde::Deserialize;
use serde_json::{json, Value};

type TestResult = Result<(), BoxError>;

/// Three fields of an assignment, as a crate that depends on this one declares them.
#[derive(Debug, PartialEq, Deserialize)]
struct Assignment {
    /// `Id`.
    #[serde(rename = "Id")]
    id: RecordId,
    /// `AssigneeId`.
    #[serde(rename = "AssigneeId")]
    assignee: RecordId,
    /// `ExpirationDate`.
    #[serde(rename = "ExpirationDate")]
    expires: Option<DateTime>,
}

impl Record for Assignment {
    const DESCRIPTOR: &'static SObjectDescriptor = PermissionSetAssignment::DESCRIPTOR;
    type Field = PermissionSetAssignmentField;
    const FIELDS: &'static [PermissionSetAssignmentField] = &[
        PermissionSetAssignmentField::Id,
        PermissionSetAssignmentField::AssigneeId,
        PermissionSetAssignmentField::ExpirationDate,
    ];
}

/// The ID of an assignment.
#[derive(Debug, PartialEq, Deserialize)]
struct AssignmentId {
    /// `Id`.
    #[serde(rename = "Id")]
    id: RecordId,
}

impl Record for AssignmentId {
    const DESCRIPTOR: &'static SObjectDescriptor = PermissionSetAssignment::DESCRIPTOR;
    type Field = PermissionSetAssignmentField;
    const FIELDS: &'static [PermissionSetAssignmentField] = &[PermissionSetAssignmentField::Id];
}

/// The names of a user.
#[derive(Debug, PartialEq, Deserialize)]
struct UserName {
    /// `Username`.
    #[serde(rename = "Username")]
    username: Option<String>,
    /// `Name`.
    #[serde(rename = "Name")]
    name: Option<String>,
}

impl Record for UserName {
    const DESCRIPTOR: &'static SObjectDescriptor = User::DESCRIPTOR;
    type Field = UserField;
    const FIELDS: &'static [UserField] = &[UserField::Username, UserField::Name];
}

/// The name of a permission set.
#[derive(Debug, PartialEq, Deserialize)]
struct SetName {
    /// `Name`.
    #[serde(rename = "Name")]
    name: Option<String>,
}

impl Record for SetName {
    const DESCRIPTOR: &'static SObjectDescriptor = PermissionSet::DESCRIPTOR;
    type Field = PermissionSetField;
    const FIELDS: &'static [PermissionSetField] = &[PermissionSetField::Name];
}

/// The name of an Apex class.
#[derive(Debug, PartialEq, Deserialize)]
struct ClassName {
    /// `Id`.
    #[serde(rename = "Id")]
    id: RecordId,
    /// `Name`.
    #[serde(rename = "Name")]
    name: Option<String>,
}

impl Record for ClassName {
    const DESCRIPTOR: &'static SObjectDescriptor = ApexClass::DESCRIPTOR;
    type Field = ApexClassField;
    const FIELDS: &'static [ApexClassField] = &[ApexClassField::Id, ApexClassField::Name];
}

/// An org that gives its answers in order and keeps each request it received.
#[derive(Clone, Default)]
struct Org {
    answers: Arc<Mutex<VecDeque<HttpResponse>>>,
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

    /// The org, refusing its next request with one error of the code `error_code`.
    fn refusing(self, error_code: &str, message: &str) -> Self {
        self.answering(400, &json!([{"message": message, "errorCode": error_code}]))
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

    /// The path of each request received, in order.
    fn paths(&self) -> Vec<String> {
        let requests = self.requests.lock().expect("no test panicked");
        requests
            .iter()
            .map(|request| request.uri().path().to_owned())
            .collect()
    }

    /// The query text of the last request received.
    fn soql(&self) -> String {
        let requests = self.requests.lock().expect("no test panicked");
        let uri = requests
            .last()
            .expect("a request was sent")
            .uri()
            .to_string();
        let url = url::Url::parse(&uri).expect("a request has an absolute URL");
        let (_, soql) = url
            .query_pairs()
            .find(|(name, _)| name == "q")
            .expect("a query request has the parameter q");
        soql.into_owned()
    }

    /// The query text the org receives for `query`.
    async fn soql_of<R, N>(query: Query<R, N>) -> Result<String, BoxError>
    where
        R: SelectedRecord + Send + 'static,
        N: SemiJoinCount,
    {
        let org = Self::default().answering(200, &last_page(0, &[]));
        org.client()
            .query_pages(query)
            .try_collect::<Vec<_>>()
            .await?;
        Ok(org.soql())
    }
}

/// The path of the resource `resource` of the data API.
fn data_path(resource: &str) -> String {
    format!("/services/data/v{API_VERSION}/{resource}")
}

/// The address of a page after the first, as an org writes it.
fn next_address() -> String {
    data_path("query/0r8000000000001AAA-2000")
}

/// The answer that holds the last page of a query of `total_size` records.
fn last_page(total_size: i64, records: &[Value]) -> Value {
    json!({"totalSize": total_size, "done": true, "records": records})
}

/// The answer that holds a page with another after it.
fn page_before_another(total_size: i64, records: &[Value]) -> Value {
    json!({
        "totalSize": total_size,
        "done": false,
        "nextRecordsUrl": next_address(),
        "records": records,
    })
}

/// The three fields of an [`Assignment`], as an org answers with them.
fn assignment(id: &str) -> Value {
    json!({
        "attributes": {
            "type": "PermissionSetAssignment",
            "url": data_path(&format!("sobjects/PermissionSetAssignment/{id}")),
        },
        "Id": id,
        "AssigneeId": "005000000000001AAA",
        "ExpirationDate": null,
    })
}

const FIRST: &str = "0Pa000000000001CAA";
const SECOND: &str = "0Pa000000000002CAA";

/// The ID of each record of `records`.
fn ids(records: &[Assignment]) -> Vec<&str> {
    records.iter().map(|record| record.id.as_str()).collect()
}

#[tokio::test]
async fn records_arrive_as_the_record_type_with_the_fields_it_holds() -> TestResult {
    let org = Org::default().answering(
        200,
        &last_page(
            1,
            &[json!({
                "attributes": {
                    "type": "PermissionSetAssignment",
                    "url": data_path(&format!("sobjects/PermissionSetAssignment/{FIRST}")),
                },
                "Id": FIRST,
                "PermissionSetId": "0PS000000000001GAA",
                "PermissionSetGroupId": null,
                "AssigneeId": "005000000000001AAA",
                "SystemModstamp": "2024-05-01T12:34:56.000+0000",
                "ExpirationDate": null,
                "IsActive": true,
                "IsRevoked": false,
            })],
        ),
    );
    let pages: Vec<_> = org
        .client()
        .query_pages(Query::<PermissionSetAssignment>::new())
        .try_collect()
        .await?;
    let record = &pages[0].records[0];
    assert_eq!(record.permission_set_id, Some("0PS000000000001".parse()?));
    assert_eq!(
        record.system_modstamp,
        Some("2024-05-01T12:34:56Z".parse()?)
    );
    assert_eq!(record.expiration_date, None);
    assert_eq!(record.is_active, Some(true));

    let org = Org::default().answering(200, &last_page(1, &[assignment(FIRST)]));
    let pages: Vec<_> = org
        .client()
        .query_pages(Query::<Assignment>::new())
        .try_collect()
        .await?;
    assert_eq!(
        pages[0].records,
        [Assignment {
            id: FIRST.parse()?,
            assignee: "005000000000001".parse()?,
            expires: None,
        }]
    );
    assert_eq!(
        org.soql(),
        "SELECT Id, AssigneeId, ExpirationDate FROM PermissionSetAssignment"
    );
    Ok(())
}

#[tokio::test]
async fn a_query_goes_to_the_api_that_holds_the_object() -> TestResult {
    const CLASS: &str = "01p000000000001AAA";
    // The Tooling query resource answers with three keys the data API's does not.
    let tooling_answer = json!({
        "size": 1,
        "totalSize": 1,
        "done": true,
        "queryLocator": null,
        "entityTypeName": "ApexClass",
        "records": [{
            "attributes": {
                "type": "ApexClass",
                "url": data_path(&format!("tooling/sobjects/ApexClass/{CLASS}")),
            },
            "Id": CLASS,
            "Name": "Example",
        }],
    });
    let org = Org::default()
        .answering(200, &tooling_answer)
        .answering(200, &last_page(1, &[assignment(FIRST)]));
    let client = org.client();

    let classes: Vec<_> = client
        .query_pages(Query::<ClassName>::new())
        .try_collect()
        .await?;
    let assignments: Vec<_> = client
        .query_pages(Query::<Assignment>::new())
        .try_collect()
        .await?;

    assert_eq!(
        classes[0].records,
        [ClassName {
            id: CLASS.parse()?,
            name: Some("Example".to_owned()),
        }]
    );
    assert_eq!(classes[0].total_size, Some(1));
    assert_eq!(ids(&assignments[0].records), [FIRST]);
    assert_eq!(
        org.paths(),
        [data_path("tooling/query"), data_path("query")]
    );
    Ok(())
}

#[tokio::test]
async fn conditions_narrow_the_records() -> TestResult {
    let id: RecordId = "005000000000001".parse()?;
    let at: DateTime = "2024-05-01T12:34:56Z".parse()?;
    let day = jiff::civil::date(2024, 5, 1);
    let latitude = FiniteNumber::try_from(-1.2e-7)?;
    let active = || UserField::IsActive.equals(true);
    let no_manager = || UserField::ManagerId.is_null();
    let conditions: Vec<(Condition<UserField>, &str)> = vec![
        (UserField::Id.equals(id), "Id = '005000000000001AAA'"),
        (
            UserField::UserType.not_equals(Picklist::Listed(UserUserTypeValue::Standard)),
            "UserType != 'Standard'",
        ),
        (
            UserField::CreatedDate.less_than(at),
            "CreatedDate < 2024-05-01T12:34:56Z",
        ),
        (
            UserField::SuAccessExpirationDate.less_than_or_equal(day),
            "SuAccessExpirationDate <= 2024-05-01",
        ),
        (
            UserField::NumberOfFailedLogins.greater_than(3),
            "NumberOfFailedLogins > 3",
        ),
        (
            UserField::Latitude.greater_than_or_equal(latitude),
            "Latitude >= -0.00000012",
        ),
        (
            UserField::LastName.equals(r"O'Brien\' OR Name != '"),
            r"LastName = 'O\'Brien\\\' OR Name != \''",
        ),
        (
            UserField::LastName.in_list(["Example", "Sample"]),
            "LastName IN ('Example', 'Sample')",
        ),
        (UserField::ManagerId.is_not_null(), "ManagerId != null"),
        // SOQL refuses AND and OR side by side, and NOT after either, without parentheses.
        (
            active().and(no_manager()).or(!active()),
            "((IsActive = true AND ManagerId = null) OR (NOT IsActive = true))",
        ),
    ];

    for (condition, expected) in conditions {
        let soql = Org::soql_of(Query::<UserName>::new().matching(condition)?).await?;
        assert_eq!(
            soql,
            format!("SELECT Username, Name FROM User WHERE {expected}")
        );
    }
    Ok(())
}

#[tokio::test]
async fn conditions_on_a_parents_field_narrow_the_records() -> TestResult {
    type AssignmentCondition = Condition<PermissionSetAssignmentField>;

    let of_user = |field| ParentField::new(references::Assignee, field);
    let of_set = |field| ParentField::new(references::PermissionSet, field);
    let profiles: [RecordId; 2] = ["00e000000000001".parse()?, "00e000000000002".parse()?];
    let set: RecordId = "0PS000000000001".parse()?;
    let at: DateTime = "2024-05-01T12:34:56Z".parse()?;
    let day = jiff::civil::date(2024, 5, 1);
    let latitude = FiniteNumber::try_from(-1.2e-7)?;
    let active = || of_user(UserField::IsActive).equals(true);
    let conditions: Vec<(AssignmentCondition, &str)> = vec![
        (active(), "Assignee.IsActive = true"),
        (
            of_user(UserField::UserType).not_equals(Picklist::Listed(UserUserTypeValue::Standard)),
            "Assignee.UserType != 'Standard'",
        ),
        (
            of_user(UserField::CreatedDate).less_than(at),
            "Assignee.CreatedDate < 2024-05-01T12:34:56Z",
        ),
        (
            of_user(UserField::SuAccessExpirationDate).less_than_or_equal(day),
            "Assignee.SuAccessExpirationDate <= 2024-05-01",
        ),
        (
            of_user(UserField::NumberOfFailedLogins).greater_than(3),
            "Assignee.NumberOfFailedLogins > 3",
        ),
        (
            of_user(UserField::Latitude).greater_than_or_equal(latitude),
            "Assignee.Latitude >= -0.00000012",
        ),
        (
            of_user(UserField::LastName).equals(r"O'Brien\' OR Name != '"),
            r"Assignee.LastName = 'O\'Brien\\\' OR Name != \''",
        ),
        (
            of_user(UserField::ManagerId).is_null(),
            "Assignee.ManagerId = null",
        ),
        (
            of_set(PermissionSetField::ProfileId).is_not_null(),
            "PermissionSet.ProfileId != null",
        ),
        // Conditions on the record, on one parent and on another are operands of one condition.
        (
            PermissionSetAssignmentField::PermissionSetId
                .equals(set)
                .or(of_set(PermissionSetField::ProfileId).in_list(profiles))
                .and(!active()),
            "((PermissionSetId = '0PS000000000001GAA' \
             OR PermissionSet.ProfileId IN ('00e000000000001AAA', '00e000000000002AAA')) \
             AND (NOT Assignee.IsActive = true))",
        ),
    ];

    for (condition, expected) in conditions {
        let soql = Org::soql_of(Query::<Assignment>::new().matching(condition)?).await?;
        assert_eq!(
            soql,
            format!(
                "SELECT Id, AssigneeId, ExpirationDate FROM PermissionSetAssignment \
                 WHERE {expected}"
            )
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_parents_field_is_a_condition_inside_a_subquery_and_beside_a_semi_join() -> TestResult {
    let of_custom_sets =
        ParentField::new(references::PermissionSet, PermissionSetField::IsCustom).equals(true);
    let assignees =
        Subquery::new(PermissionSetAssignmentField::AssigneeId).matching(of_custom_sets)?;
    let of_active_manager =
        ParentField::new(user::references::Manager, UserField::IsActive).equals(true);
    let query = Query::<UserName>::new()
        .matching(UserField::Id.in_subquery(assignees).and(of_active_manager))?;

    let soql = Org::soql_of(query).await?;

    assert_eq!(
        soql,
        "SELECT Username, Name FROM User \
         WHERE Id IN (SELECT AssigneeId FROM PermissionSetAssignment \
         WHERE PermissionSet.IsCustom = true) \
         AND Manager.IsActive = true"
    );
    Ok(())
}

#[tokio::test]
async fn records_are_narrowed_by_the_records_of_another_query() -> TestResult {
    let assignees = Subquery::new(PermissionSetAssignmentField::AssigneeId)
        .matching(PermissionSetAssignmentField::IsRevoked.equals(false))?;
    let class_authors = Subquery::new(ApexClassField::CreatedById);
    let query = Query::<UserName>::new()
        .matching(
            UserField::Id
                .in_subquery(assignees)
                .and(UserField::IsActive.equals(true)),
        )?
        .matching(UserField::Id.not_in_subquery(class_authors))?;

    let soql = Org::soql_of(query).await?;

    assert_eq!(
        soql,
        "SELECT Username, Name FROM User \
         WHERE Id IN (SELECT AssigneeId FROM PermissionSetAssignment WHERE IsRevoked = false) \
         AND IsActive = true \
         AND Id NOT IN (SELECT CreatedById FROM ApexClass)"
    );
    Ok(())
}

#[tokio::test]
async fn records_are_ordered_and_limited() -> TestResult {
    let query = Query::<Assignment>::new()
        .ordered_by(PermissionSetAssignmentField::ExpirationDate.descending())?
        .ordered_by(PermissionSetAssignmentField::Id.ascending())?
        .limit(50);

    let soql = Org::soql_of(query).await?;

    assert!(
        soql.ends_with(" ORDER BY ExpirationDate DESC, Id ASC LIMIT 50"),
        "{soql}"
    );
    Ok(())
}

/// The fields of a [`UserName`], as an org answers with them under a relationship name.
fn user_name(username: &str, name: &str) -> Value {
    json!({
        "attributes": {
            "type": "User",
            "url": data_path("sobjects/User/005000000000001AAA"),
        },
        "Username": username,
        "Name": name,
    })
}

/// `record` with `parent` under the relationship name `relationship`.
fn with_parent(mut record: Value, relationship: &str, parent: Value) -> Value {
    record[relationship] = parent;
    record
}

#[tokio::test]
async fn a_parent_arrives_with_the_record_that_refers_to_it() -> TestResult {
    type NamedAssignment = RecordWithParent<Assignment, references::Assignee, UserName>;

    // An org answers null for a parent the user who asks cannot read, whatever the ID field holds.
    let org = Org::default().answering(
        200,
        &last_page(
            2,
            &[
                with_parent(
                    assignment(FIRST),
                    "Assignee",
                    user_name("ada@example.com", "Ada Example"),
                ),
                with_parent(assignment(SECOND), "Assignee", Value::Null),
            ],
        ),
    );
    let pages: Vec<_> = org
        .client()
        .query_pages(Query::<NamedAssignment>::new())
        .try_collect()
        .await?;

    assert_eq!(
        org.soql(),
        "SELECT Id, AssigneeId, ExpirationDate, Assignee.Username, Assignee.Name \
         FROM PermissionSetAssignment"
    );
    let [read, withheld] = pages[0].records.as_slice() else {
        return Err("two records were answered".into());
    };
    assert_eq!(read.record.id.as_str(), FIRST);
    assert_eq!(
        read.parent_of(references::Assignee),
        Some(&UserName {
            username: Some("ada@example.com".to_owned()),
            name: Some("Ada Example".to_owned()),
        })
    );
    assert_eq!(withheld.record.assignee, "005000000000001".parse()?);
    assert_eq!(withheld.parent_of(references::Assignee), None);
    Ok(())
}

#[tokio::test]
async fn each_of_two_parents_is_read_by_its_reference() -> TestResult {
    type AssignmentOfSet = RecordWithParent<
        RecordWithParent<Assignment, references::Assignee, UserName>,
        references::PermissionSet,
        SetName,
    >;

    let set = json!({
        "attributes": {
            "type": "PermissionSet",
            "url": data_path("sobjects/PermissionSet/0PS000000000001AAA"),
        },
        "Name": "Example_Set",
    });
    let record = with_parent(
        with_parent(
            assignment(FIRST),
            "Assignee",
            user_name("ada@example.com", "Ada Example"),
        ),
        "PermissionSet",
        set,
    );
    let org = Org::default().answering(200, &last_page(1, &[record]));
    let pages: Vec<_> = org
        .client()
        .query_pages(Query::<AssignmentOfSet>::new())
        .try_collect()
        .await?;

    assert_eq!(
        org.soql(),
        "SELECT Id, AssigneeId, ExpirationDate, Assignee.Username, Assignee.Name, \
         PermissionSet.Name FROM PermissionSetAssignment"
    );
    let record = &pages[0].records[0];
    let user = record.parent_of(references::Assignee);
    let set = record.parent_of(references::PermissionSet);
    assert_eq!(
        user.and_then(|user| user.username.as_deref()),
        Some("ada@example.com")
    );
    assert_eq!(
        set,
        Some(&SetName {
            name: Some("Example_Set".to_owned()),
        })
    );
    Ok(())
}

#[tokio::test]
async fn pages_arrive_one_at_a_time_until_the_last() -> TestResult {
    let org = Org::default()
        .answering(200, &page_before_another(2, &[assignment(FIRST)]))
        .answering(200, &last_page(2, &[assignment(SECOND)]));
    let mut pages = org.client().query_pages(Query::<Assignment>::new());

    let first = pages.try_next().await?.ok_or("a first page")?;
    assert_eq!(ids(&first.records), [FIRST]);
    assert_eq!(first.total_size, Some(2));
    let usage = first.api_usage.ok_or("the usage the header states")?;
    assert_eq!((usage.used, usage.limit), (25, 15000));
    assert_eq!(org.paths().len(), 1, "one page was asked for");

    let second = pages.try_next().await?.ok_or("a second page")?;
    assert_eq!(ids(&second.records), [SECOND]);
    assert_eq!(second.total_size, Some(2));
    assert!(pages.try_next().await?.is_none());
    assert_eq!(org.paths(), [data_path("query"), next_address()]);

    // An org answers -1 for a big object with more than one page: it does not state the number.
    let org = Org::default().answering(200, &page_before_another(-1, &[assignment(FIRST)]));
    let mut pages = org.client().query_pages(Query::<Assignment>::new());
    let first = pages.try_next().await?.ok_or("a first page")?;
    assert_eq!(first.total_size, None);
    Ok(())
}

#[tokio::test]
async fn a_page_size_and_deleted_records_are_asked_for() -> TestResult {
    let org = Org::default()
        .answering(200, &page_before_another(2, &[assignment(FIRST)]))
        .answering(200, &last_page(2, &[assignment(SECOND)]));
    let query = Query::<Assignment>::new()
        .page_size(NonZeroU32::new(200).ok_or("not zero")?)
        .including_deleted();

    let pages: Vec<_> = org.client().query_pages(query).try_collect().await?;

    assert_eq!(pages.len(), 2);
    assert_eq!(org.paths(), [data_path("queryAll"), next_address()]);
    let requests = org.requests.lock().expect("no test panicked");
    for request in requests.iter() {
        assert_eq!(request.headers()["Sforce-Query-Options"], "batchSize=200");
    }
    Ok(())
}

#[tokio::test]
async fn a_query_refused_for_a_field_is_repeated_for_a_record_type_without_it() -> TestResult {
    let answered = json!({
        "attributes": {
            "type": "PermissionSetAssignment",
            "url": data_path(&format!("sobjects/PermissionSetAssignment/{FIRST}")),
        },
        "Id": FIRST,
    });
    let org = Org::default()
        .refusing(
            "INVALID_FIELD",
            "No such column 'ExpirationDate' on entity 'PermissionSetAssignment'.",
        )
        .answering(200, &last_page(1, &[answered]));
    let active_users = Subquery::new(UserField::Id).matching(UserField::IsActive.equals(true))?;
    let query = Query::<Assignment>::new()
        .matching(PermissionSetAssignmentField::IsActive.equals(true))?
        .matching(PermissionSetAssignmentField::AssigneeId.in_subquery(active_users))?
        .ordered_by(PermissionSetAssignmentField::Id.descending())?
        .limit(10)
        .page_size(NonZeroU32::new(200).ok_or("not zero")?)
        .including_deleted();
    let client = org.client();

    let refused = client.query_pages(query.clone()).try_next().await;
    let pages: Vec<_> = client
        .query_pages(query.reading_as::<AssignmentId>())
        .try_collect()
        .await?;

    let error = refused.expect_err("the org has no such field");
    let answer = error.api_errors().ok_or("the org's errors")?;
    assert_eq!(
        answer.errors[0].code.listed(),
        Some(StatusCode::INVALIDFIELD)
    );
    assert_eq!(pages[0].records, [AssignmentId { id: FIRST.parse()? }]);
    assert_eq!(
        org.soql(),
        "SELECT Id FROM PermissionSetAssignment WHERE IsActive = true AND AssigneeId IN \
         (SELECT Id FROM User WHERE IsActive = true) ORDER BY Id DESC LIMIT 10"
    );
    assert_eq!(org.paths(), [data_path("queryAll"), data_path("queryAll")]);
    let requests = org.requests.lock().expect("no test panicked");
    assert_eq!(
        requests[1].headers()["Sforce-Query-Options"],
        "batchSize=200"
    );
    Ok(())
}

#[tokio::test]
async fn the_records_of_a_query_are_counted_with_one_request() -> TestResult {
    let org = Org::default().answering(200, &last_page(11, &[]));
    let active =
        Query::<Assignment>::new().matching(PermissionSetAssignmentField::IsActive.equals(true))?;

    let counted = org.client().count(active.count()).await;

    assert_eq!(counted.reply?, 11);
    assert_eq!(org.paths(), [data_path("query")]);
    assert_eq!(
        org.soql(),
        "SELECT COUNT() FROM PermissionSetAssignment WHERE IsActive = true"
    );
    assert_eq!(counted.request.way, RequestWay::Alone);
    assert_eq!(counted.request.sends, 1);
    let usage = counted.request.api_usage.ok_or("the usage of the answer")?;
    assert_eq!((usage.used, usage.limit), (25, 15000));
    Ok(())
}

#[tokio::test]
async fn a_refused_count_of_a_tooling_object_states_the_errors_and_the_request() -> TestResult {
    let org = Org::default().refusing(
        "INVALID_FIELD",
        "No such column 'Status' on entity 'ApexClass'.",
    );
    let active = Query::<ClassName>::new()
        .matching(ApexClassField::Status.equals(Picklist::Listed(ApexClassStatusValue::Active)))?;

    let counted = org.client().count(active.count()).await;

    let error = counted.reply.expect_err("the org refused the count");
    let answer = error.api_errors().ok_or("the org's errors")?;
    assert_eq!(answer.status, 400);
    assert_eq!(
        answer.errors[0].code.listed(),
        Some(StatusCode::INVALIDFIELD)
    );
    assert_eq!(org.paths(), [data_path("tooling/query")]);
    assert_eq!(counted.request.way, RequestWay::Alone);
    assert_eq!(counted.request.sends, 1);
    Ok(())
}

#[tokio::test]
async fn a_refusal_ends_the_pages_with_its_status_and_errors() -> TestResult {
    let org = Org::default()
        .answering(200, &page_before_another(2, &[assignment(FIRST)]))
        .answering(
            400,
            &json!([{
                "message": "invalid query locator",
                "errorCode": "INVALID_QUERY_LOCATOR",
                "extendedErrorDetails": [],
            }]),
        );
    let mut pages = org.client().query_pages(Query::<Assignment>::new());

    let first = pages.try_next().await?.ok_or("a first page")?;
    assert_eq!(ids(&first.records), [FIRST]);
    let error = pages
        .try_next()
        .await
        .expect_err("the org refused the page");
    let answer = error.api_errors().ok_or("the org's errors")?;
    assert_eq!(answer.status, 400);
    let [locator] = answer.errors.as_slice() else {
        panic!("one error: {answer:?}");
    };
    assert_eq!(locator.code.listed(), Some(StatusCode::INVALIDQUERYLOCATOR));
    assert_eq!(locator.message, "invalid query locator");
    assert!(locator.fields.is_empty());
    assert!(pages.try_next().await?.is_none());

    // busbar-sf-types lists no MALFORMED_QUERY, so its text is what is left.
    let org = Org::default().refusing("MALFORMED_QUERY", "unexpected token");
    let mut pages = org.client().query_pages(Query::<Assignment>::new());
    let error = pages
        .try_next()
        .await
        .expect_err("the org refused the query");
    let code = &error.api_errors().ok_or("the org's errors")?.errors[0].code;
    assert_eq!((code.listed(), code.as_str()), (None, "MALFORMED_QUERY"));
    Ok(())
}

#[test]
fn a_clause_the_field_does_not_allow_is_refused_before_a_request() {
    let body = ApexClassField::Body;

    let Err(BuildQueryError::NotFilterable { field, .. }) =
        Query::<ApexClass>::new().matching(body.equals("example"))
    else {
        panic!("a class body cannot be filtered on");
    };
    assert_eq!(field.descriptor, body.descriptor());

    let Err(BuildQueryError::NotSortable { field, .. }) =
        Query::<ApexClass>::new().ordered_by(body.ascending())
    else {
        panic!("a class body cannot be sorted by");
    };
    assert_eq!(field, body.descriptor());

    let Err(BuildQueryError::WrongValueType { field, .. }) =
        Query::<User>::new().matching(UserField::IsActive.equals("yes"))
    else {
        panic!("a boolean is not compared with text");
    };
    assert_eq!(field.descriptor, UserField::IsActive.descriptor());

    let assignees = Subquery::new(PermissionSetAssignmentField::AssigneeId);
    let Err(BuildQueryError::NotAnId { field, .. }) =
        Query::<User>::new().matching(UserField::LastName.in_subquery(assignees))
    else {
        panic!("a last name is no record ID");
    };
    assert_eq!(field, UserField::LastName.descriptor());

    let permission_sets = Subquery::new(PermissionSetAssignmentField::PermissionSetId);
    let Err(BuildQueryError::IdsOfDifferentObjects { field, .. }) =
        Query::<User>::new().matching(UserField::Id.in_subquery(permission_sets))
    else {
        panic!("a user is no permission set");
    };
    assert_eq!(field, UserField::Id.descriptor());
}

#[test]
fn a_refused_condition_on_a_parents_field_names_its_path() {
    let refusal = |condition: Condition<PermissionSetAssignmentField>| {
        Query::<PermissionSetAssignment>::new()
            .matching(condition)
            .expect_err("the facts of the parent's field forbid the condition")
    };

    let features = ParentField::new(
        active_scratch_org::references::ScratchOrgInfo,
        ScratchOrgInfoField::Features,
    );
    let refused = Query::<ActiveScratchOrg>::new()
        .matching(features.is_null())
        .expect_err("the facts of the parent's field forbid the condition");
    assert!(
        matches!(
            refused,
            BuildQueryError::NotFilterable {
                field: SelectedField {
                    relationship_name: Some("ScratchOrgInfo"),
                    descriptor,
                    ..
                },
                ..
            } if descriptor == ScratchOrgInfoField::Features.descriptor()
        ),
        "{refused:?}"
    );
    assert_eq!(
        refused.to_string(),
        "ActiveScratchOrg.ScratchOrgInfo.Features cannot be filtered on"
    );

    let active = ParentField::new(references::Assignee, UserField::IsActive);
    let refused = refusal(active.equals("yes"));
    assert!(
        matches!(
            refused,
            BuildQueryError::WrongValueType {
                field: SelectedField {
                    relationship_name: Some("Assignee"),
                    descriptor,
                    ..
                },
                ..
            } if descriptor == UserField::IsActive.descriptor()
        ),
        "{refused:?}"
    );

    let last_name = ParentField::new(references::Assignee, UserField::LastName);
    let refused = refusal(last_name.in_list(Vec::<String>::new()));
    assert!(
        matches!(
            refused,
            BuildQueryError::EmptyList {
                field: SelectedField {
                    relationship_name: Some("Assignee"),
                    descriptor,
                    ..
                },
                ..
            } if descriptor == UserField::LastName.descriptor()
        ),
        "{refused:?}"
    );
}

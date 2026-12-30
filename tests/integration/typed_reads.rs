//! Typed reads of records against a real org, using SF_AUTH_URL.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;

use super::common::get_credentials;
use busbar_sf_auth::Credentials;
use busbar_sf_bulk::{BulkApiClient, JobFailure, JobThreshold, ReadByCount, UncountedWay};
use busbar_sf_rest::{
    Aggregate, GroupField, GroupedQuery, GroupedRecord, ParentField, Query, QueryField,
    RecordWithParent, RequestWay, SalesforceRestClient, SentRequest,
};
use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::apex_class::{ApexClass, ApexClassField};
use busbar_sf_types::sobjects::permission_set::{PermissionSet, PermissionSetField};
use busbar_sf_types::sobjects::permission_set_assignment::{
    references, PermissionSetAssignment, PermissionSetAssignmentField,
};
use busbar_sf_types::sobjects::user::{User, UserField, UserUserTypeValue};
use busbar_sf_types::sobjects::{
    DateTime, FieldType, Picklist, Record, RecordField, SObjectApi, SObjectDescriptor,
    SObjectFieldDescriptor,
};
use futures::TryStreamExt;
use serde::{Deserialize, Serialize};

/// The user an assignment is made to.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Assignee {
    id: RecordId,
    username: Option<String>,
    is_active: Option<bool>,
    user_type: Option<Picklist<UserUserTypeValue>>,
    created_date: Option<DateTime>,
}

impl Record for Assignee {
    const DESCRIPTOR: &'static SObjectDescriptor = User::DESCRIPTOR;
    type Field = UserField;
    const FIELDS: &'static [UserField] = &[
        UserField::Id,
        UserField::Username,
        UserField::IsActive,
        UserField::UserType,
        UserField::CreatedDate,
    ];
}

/// The permission set an assignment gives.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AssignedSet {
    id: RecordId,
    name: Option<String>,
    description: Option<String>,
    is_owned_by_profile: Option<bool>,
    created_date: Option<DateTime>,
}

impl Record for AssignedSet {
    const DESCRIPTOR: &'static SObjectDescriptor = PermissionSet::DESCRIPTOR;
    type Field = PermissionSetField;
    const FIELDS: &'static [PermissionSetField] = &[
        PermissionSetField::Id,
        PermissionSetField::Name,
        PermissionSetField::Description,
        PermissionSetField::IsOwnedByProfile,
        PermissionSetField::CreatedDate,
    ];
}

/// The owner mark of a permission set.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SetOwner {
    id: RecordId,
    is_owned_by_profile: Option<bool>,
}

impl Record for SetOwner {
    const DESCRIPTOR: &'static SObjectDescriptor = PermissionSet::DESCRIPTOR;
    type Field = PermissionSetField;
    const FIELDS: &'static [PermissionSetField] =
        &[PermissionSetField::Id, PermissionSetField::IsOwnedByProfile];
}

/// An assignment with its assignee and its permission set.
type AssignmentWithParents = RecordWithParent<
    RecordWithParent<PermissionSetAssignment, references::Assignee, Assignee>,
    references::PermissionSet,
    AssignedSet,
>;

/// The name of an Apex class.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ClassName {
    id: RecordId,
    name: Option<String>,
}

impl Record for ClassName {
    const DESCRIPTOR: &'static SObjectDescriptor = ApexClass::DESCRIPTOR;
    type Field = ApexClassField;
    const FIELDS: &'static [ApexClassField] = &[ApexClassField::Id, ApexClassField::Name];
}

/// The access one permission set gives to one field, an object with many records in any org.
#[derive(Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct FieldAccess {
    id: RecordId,
    parent_id: RecordId,
    sobject_type: String,
    field: String,
    permissions_read: bool,
    permissions_edit: bool,
}

/// The fields of [`FieldAccess`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum FieldAccessField {
    Id,
    ParentId,
    SobjectType,
    Field,
    PermissionsRead,
    PermissionsEdit,
}

impl Record for FieldAccess {
    const DESCRIPTOR: &'static SObjectDescriptor = &SObjectDescriptor::new(
        "FieldPermissions",
        "FieldAccess",
        "typed_reads",
        "integration",
        SObjectApi::Rest,
    )
    .with_queryable(true);
    type Field = FieldAccessField;
    const FIELDS: &'static [FieldAccessField] = FieldAccessField::ALL;
}

impl RecordField for FieldAccessField {
    type Record = FieldAccess;

    const ALL: &'static [Self] = &[
        Self::Id,
        Self::ParentId,
        Self::SobjectType,
        Self::Field,
        Self::PermissionsRead,
        Self::PermissionsEdit,
    ];

    fn descriptor(self) -> &'static SObjectFieldDescriptor {
        macro_rules! field {
            ($name:literal, $rust_name:literal, $field_type:ident, $soap_type:literal) => {
                const {
                    &SObjectFieldDescriptor::new(
                        $name,
                        $rust_name,
                        FieldType::$field_type,
                        $soap_type,
                    )
                    .with_filterable(true)
                    .with_sortable(true)
                    .with_groupable(true)
                }
            };
        }
        match self {
            Self::Id => field!("Id", "id", Id, "tns:ID"),
            Self::ParentId => field!("ParentId", "parent_id", Reference, "tns:ID"),
            Self::SobjectType => field!("SobjectType", "sobject_type", Picklist, "xsd:string"),
            Self::Field => field!("Field", "field", Picklist, "xsd:string"),
            Self::PermissionsRead => {
                field!(
                    "PermissionsRead",
                    "permissions_read",
                    Boolean,
                    "xsd:boolean"
                )
            }
            Self::PermissionsEdit => {
                field!(
                    "PermissionsEdit",
                    "permissions_edit",
                    Boolean,
                    "xsd:boolean"
                )
            }
        }
    }
}

/// Assignments by their Ids, each given once.
fn by_id(records: Vec<AssignmentWithParents>) -> HashMap<Option<RecordId>, AssignmentWithParents> {
    let given = records.len();
    let keyed: HashMap<_, _> = records
        .into_iter()
        .map(|record| (record.record.record.id, record))
        .collect();
    assert_eq!(keyed.len(), given, "A read gives each record once");
    keyed
}

/// A query job gives the records and values that the pages of the same typed query give.
#[tokio::test]
async fn test_typed_query_job_matches_pages() {
    let creds = get_credentials().await;
    let rest = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");
    let bulk = BulkApiClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create Bulk client");
    let query = Query::<AssignmentWithParents>::new();

    let pages: Vec<_> = rest
        .query_pages(query.clone())
        .try_collect()
        .await
        .expect("Pages should be read");
    let mut records = bulk.query_records(query);
    let by_job: Result<Vec<_>, _> = (&mut records).try_collect().await;
    if let Some(job) = records.job() {
        bulk.delete_query(job.id)
            .await
            .expect("Query job should be deleted");
    }
    let by_job = by_job.expect("Query job should be read");

    let by_pages: Vec<_> = pages.into_iter().flat_map(|page| page.records).collect();
    let (by_pages, by_job) = (by_id(by_pages), by_id(by_job));
    assert!(!by_pages.is_empty(), "A scratch org has assignments");
    assert_eq!(by_job, by_pages);
}

/// The Apex class the setup creates.
fn echo_class() -> Query<ClassName> {
    Query::<ClassName>::new()
        .matching(ApexClassField::Name.equals("BusbarIntTestEcho"))
        .expect("Name is filterable")
}

/// The assignments whose assignee is active.
fn of_active_assignees() -> Query<AssignmentWithParents> {
    let active = ParentField::new(references::Assignee, UserField::IsActive);
    Query::<AssignmentWithParents>::new()
        .matching(active.equals(true))
        .expect("Assignee.IsActive is filterable")
}

/// The parts of one composite batch each get a reply of their own type.
#[tokio::test]
async fn test_typed_batch_replies_by_part() {
    let creds = get_credentials().await;
    let client = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");
    let assignments = Query::<PermissionSetAssignment>::new()
        .ordered_by(PermissionSetAssignmentField::Id.ascending())
        .expect("Id is sortable");
    let classes = echo_class();

    let batched = client
        .batch((assignments.count(), assignments.clone(), classes.clone()))
        .await;
    let (count, assignment_page, class_page) = batched.replies;
    let count = count.expect("Count should be answered");
    let assignment_page = assignment_page.expect("Data query should be answered");
    let class_page = class_page.expect("Tooling query should be answered");

    let assignment_pages: Vec<_> = client
        .query_pages(assignments)
        .try_collect()
        .await
        .expect("Assignment pages should be read");
    let class_pages: Vec<_> = client
        .query_pages(classes)
        .try_collect()
        .await
        .expect("Class pages should be read");

    let ways: Vec<_> = batched.requests.iter().map(|request| request.way).collect();
    assert_eq!(ways, [RequestWay::CompositeBatch]);
    let read: usize = assignment_pages.iter().map(|page| page.records.len()).sum();
    assert_eq!(usize::try_from(count), Ok(read));
    assert!(
        !assignment_page.records.is_empty(),
        "A scratch org has assignments"
    );
    assert_eq!(assignment_page.records, assignment_pages[0].records);
    assert!(
        !class_page.records.is_empty(),
        "The setup creates the class"
    );
    assert_eq!(class_page.records, class_pages[0].records);
}

/// The field access of five standard objects, in pages of the smallest size an org gives.
fn field_access() -> Query<FieldAccess> {
    let page_size = NonZeroU32::new(200).expect("200 is not zero");
    Query::<FieldAccess>::new()
        .matching(FieldAccessField::SobjectType.in_list([
            "Account",
            "Contact",
            "Lead",
            "Opportunity",
            "Case",
        ]))
        .expect("SobjectType is filterable")
        .page_size(page_size)
}

fn by_job(request: &SentRequest) -> bool {
    request.way == RequestWay::QueryJob
}

/// A read by count gives by a query job the records its pages give.
#[tokio::test]
async fn test_typed_read_by_count_by_job_matches_pages() {
    let creds = get_credentials().await;
    let rest = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");
    let client = BulkApiClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create Bulk client");
    let of_profiles = Query::<AssignedSet>::new()
        .matching(PermissionSetField::IsOwnedByProfile.equals(true))
        .expect("IsOwnedByProfile is filterable");
    let set_pages: Vec<_> = rest
        .query_pages(of_profiles)
        .try_collect()
        .await
        .expect("Permission sets of profiles should be read");
    let query = field_access()
        .matching(
            FieldAccessField::ParentId.in_list(
                set_pages
                    .iter()
                    .flat_map(|page| &page.records)
                    .map(|set| set.id),
            ),
        )
        .expect("ParentId is filterable");
    let read = ReadByCount::new(query, UncountedWay::Pages);

    let mut job_read = client.read_by_count(read.clone().job_threshold(JobThreshold::new(1)));
    let from_job: Result<Vec<_>, _> = (&mut job_read).try_collect().await;
    if let Some(job) = job_read.job() {
        client
            .delete_query(job.id)
            .await
            .expect("Query job should be deleted");
    }
    let from_job = from_job.expect("Read by a job should succeed");
    let mut page_read = client.read_by_count(read);
    let from_pages: Vec<_> = (&mut page_read)
        .try_collect()
        .await
        .expect("Read by pages should succeed");

    assert!(
        from_pages.len() > 200,
        "A scratch org has more than one page of field access, found {}",
        from_pages.len()
    );
    assert!(job_read.requests().iter().any(by_job));
    assert!(
        job_read.job_failure().is_none(),
        "The job should give the records: {:?}",
        job_read.job_failure()
    );
    assert!(!page_read.requests().iter().any(by_job));
    assert_eq!(from_job.len(), from_pages.len());
    let from_job: HashSet<_> = from_job.into_iter().collect();
    let from_pages: HashSet<_> = from_pages.into_iter().collect();
    assert_eq!(from_job, from_pages);
}

/// A read by count gives the records its pages give when its query job states fewer than the org
/// counted.
#[tokio::test]
async fn test_typed_read_by_count_returns_to_pages_when_job_counts_fewer() {
    let creds = get_credentials().await;
    let rest = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");
    let client = BulkApiClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create Bulk client");
    let pages: Vec<_> = rest
        .query_pages(field_access())
        .try_collect()
        .await
        .expect("Pages should be read");
    let from_pages: Vec<_> = pages.into_iter().flat_map(|page| page.records).collect();
    let computed = from_pages
        .iter()
        .filter(|access| access.id.key_prefix().as_str() == "000")
        .count();
    assert!(
        computed > 0,
        "A scratch org of this definition has field access the org computes, found {computed}"
    );

    let read =
        ReadByCount::new(field_access(), UncountedWay::Pages).job_threshold(JobThreshold::new(1));
    let mut records = client.read_by_count(read);
    let by_count: Result<Vec<_>, _> = (&mut records).try_collect().await;
    if let Some(job) = records.job() {
        client
            .delete_query(job.id)
            .await
            .expect("Query job should be deleted");
    }
    let by_count = by_count.expect("Read by count should succeed");

    assert!(records.requests().iter().any(by_job));
    assert!(
        matches!(
            records.job_failure(),
            Some(&JobFailure::FewerRecordsThanCounted {
                counted,
                processed,
                ..
            }) if processed < counted
        ),
        "The job should state fewer records: {:?}",
        records.job_failure()
    );
    assert_eq!(by_count.len(), from_pages.len());
    let by_count: HashSet<_> = by_count.into_iter().collect();
    let from_pages: HashSet<_> = from_pages.into_iter().collect();
    assert_eq!(by_count, from_pages);
}

/// A condition on a parent's field gives the same records by pages, by a query job, as a batch part
/// and in a count.
#[tokio::test]
async fn test_typed_parent_condition_same_records_every_way() {
    let creds = get_credentials().await;
    let rest = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");
    let bulk = BulkApiClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create Bulk client");
    let query = of_active_assignees();

    let pages: Vec<_> = rest
        .query_pages(query.clone())
        .try_collect()
        .await
        .expect("Pages should be read");
    let mut records = bulk.query_records(query.clone());
    let from_job: Result<Vec<_>, _> = (&mut records).try_collect().await;
    if let Some(job) = records.job() {
        bulk.delete_query(job.id)
            .await
            .expect("Query job should be deleted");
    }
    let from_job = from_job.expect("Query job should be read");
    let (first_page, count) = rest.batch((query.clone(), query.count())).await.replies;
    let first_page = first_page.expect("Batched query should be answered");
    let count = count.expect("Batched count should be answered");
    let unconditioned: Vec<_> = rest
        .query_pages(Query::<AssignmentWithParents>::new())
        .try_collect()
        .await
        .expect("Every assignment should be read");

    let from_pages = by_id(pages.into_iter().flat_map(|page| page.records).collect());
    let of_active = by_id(
        unconditioned
            .into_iter()
            .flat_map(|page| page.records)
            .filter(|assignment| {
                assignment
                    .parent_of(references::Assignee)
                    .is_some_and(|assignee| assignee.is_active == Some(true))
            })
            .collect(),
    );
    assert!(
        !from_pages.is_empty(),
        "A scratch org has assignments of active users"
    );
    assert_eq!(from_pages, of_active);
    assert_eq!(by_id(from_job), from_pages);
    assert_eq!(by_id(first_page.records), from_pages);
    assert_eq!(usize::try_from(count), Ok(from_pages.len()));
}

/// A count sent alone equals the number of records the pages give, for a data object and a Tooling
/// object.
#[tokio::test]
async fn test_typed_count_alone_matches_records() {
    let creds = get_credentials().await;
    let client = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");
    let assignments = of_active_assignees();
    let classes = echo_class();

    let assignment_count = client.count(assignments.count()).await;
    let class_count = client.count(classes.count()).await;
    let assignment_pages: Vec<_> = client
        .query_pages(assignments)
        .try_collect()
        .await
        .expect("Assignment pages should be read");
    let class_pages: Vec<_> = client
        .query_pages(classes)
        .try_collect()
        .await
        .expect("Class pages should be read");

    let assignments_read: usize = assignment_pages.iter().map(|page| page.records.len()).sum();
    let classes_read: usize = class_pages.iter().map(|page| page.records.len()).sum();
    assert!(assignments_read > 0, "A scratch org has assignments");
    assert!(classes_read > 0, "The setup creates the class");
    for (counted, read) in [
        (assignment_count, assignments_read),
        (class_count, classes_read),
    ] {
        let count = counted.reply.expect("Count should be answered");
        assert_eq!(usize::try_from(count), Ok(read));
        assert_eq!(counted.request.way, RequestWay::Alone);
        assert!(counted.request.sends >= 1);
    }
}

/// A read by count of a Tooling object gives the records its pages give and asks for no job and no
/// composite request.
#[tokio::test]
async fn test_typed_tooling_read_by_count_reads_pages_alone() {
    let creds = get_credentials().await;
    let rest = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");
    let client = BulkApiClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create Bulk client");
    let read =
        ReadByCount::new(echo_class(), UncountedWay::Pages).job_threshold(JobThreshold::new(1));

    let mut records = client.read_by_count(read);
    let by_count: Vec<_> = (&mut records)
        .try_collect()
        .await
        .expect("Read by count should succeed");
    let pages: Vec<_> = rest
        .query_pages(echo_class())
        .try_collect()
        .await
        .expect("Pages should be read");

    let from_pages: Vec<_> = pages.into_iter().flat_map(|page| page.records).collect();
    assert!(!from_pages.is_empty(), "The setup creates the class");
    assert_eq!(by_count, from_pages);
    assert!(!records.requests().is_empty());
    assert!(
        records
            .requests()
            .iter()
            .all(|request| request.way == RequestWay::Alone),
        "No query job and no composite request: {:?}",
        records.requests()
    );
    assert!(records.job().is_none());
}

/// A query read as another record type of its object keeps its conditions.
#[tokio::test]
async fn test_typed_query_reading_as_keeps_conditions() {
    let creds = get_credentials().await;
    let client = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");
    let of_profiles = Query::<AssignedSet>::new()
        .matching(PermissionSetField::IsOwnedByProfile.equals(true))
        .expect("IsOwnedByProfile is filterable");

    let narrow_pages: Vec<_> = client
        .query_pages(of_profiles.clone().reading_as::<SetOwner>())
        .try_collect()
        .await
        .expect("Narrow records should be read");
    let whole_pages: Vec<_> = client
        .query_pages(of_profiles)
        .try_collect()
        .await
        .expect("Records of the first type should be read");

    let narrow: Vec<_> = narrow_pages
        .into_iter()
        .flat_map(|page| page.records)
        .collect();
    assert!(!narrow.is_empty(), "A scratch org has profiles");
    assert!(narrow
        .iter()
        .all(|set| set.is_owned_by_profile == Some(true)));
    let narrow: HashSet<_> = narrow.into_iter().map(|set| set.id).collect();
    let whole: HashSet<_> = whole_pages
        .into_iter()
        .flat_map(|page| page.records)
        .map(|set| set.id)
        .collect();
    assert_eq!(narrow, whole);
}

/// The number of assignments of one permission set.
#[derive(Debug, PartialEq, Deserialize)]
struct SetAssignments {
    #[serde(rename = "PermissionSetId")]
    permission_set: Option<RecordId>,
    n: u64,
}

impl GroupedRecord for SetAssignments {
    type Field = PermissionSetAssignmentField;
    const GROUPS: &'static [GroupField<PermissionSetAssignmentField>] = &[GroupField::new(
        &PermissionSetAssignmentField::PermissionSetId,
    )];
    const AGGREGATES: &'static [Aggregate<PermissionSetAssignmentField>] = &[Aggregate::count("n")];
}

/// The number of groups under each permission set, each set given once.
fn assignments_by_set(groups: &[SetAssignments]) -> HashMap<Option<RecordId>, u64> {
    let counts: HashMap<_, _> = groups
        .iter()
        .map(|group| (group.permission_set, group.n))
        .collect();
    assert_eq!(counts.len(), groups.len(), "Each group is given once");
    counts
}

/// A grouped query gives, alone and as a batch part, the count of the records of each group.
#[tokio::test]
async fn test_typed_grouped_query_counts_records_of_each_group() {
    let creds = get_credentials().await;
    let client = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");
    let query = GroupedQuery::<SetAssignments>::new().expect("PermissionSetId is groupable");

    let alone: Vec<_> = client
        .grouped_records(query.clone())
        .try_collect()
        .await
        .expect("Groups should be read");
    let (page,) = client.batch((query,)).await.replies;
    let page = page.expect("Batched grouped query should be answered");
    let pages: Vec<_> = client
        .query_pages(Query::<PermissionSetAssignment>::new())
        .try_collect()
        .await
        .expect("Assignment pages should be read");

    let mut counted = HashMap::new();
    for assignment in pages.iter().flat_map(|page| &page.records) {
        *counted.entry(assignment.permission_set_id).or_insert(0) += 1;
    }
    assert!(!counted.is_empty(), "A scratch org has assignments");
    assert_eq!(assignments_by_set(&alone), counted);
    assert_eq!(assignments_by_set(&page.records), counted);
    assert!(
        matches!(page.next, Ok(None)),
        "The one answer holds every group: {:?}",
        page.next
    );
}

/// The number of field access records of one permission set and object.
#[derive(Debug, PartialEq, Deserialize)]
struct SetObjectAccess {
    #[serde(rename = "ParentId")]
    parent_id: RecordId,
    #[serde(rename = "SobjectType")]
    sobject_type: String,
    n: u64,
}

impl GroupedRecord for SetObjectAccess {
    type Field = FieldAccessField;
    const GROUPS: &'static [GroupField<FieldAccessField>] = &[
        GroupField::new(&FieldAccessField::ParentId),
        GroupField::new(&FieldAccessField::SobjectType),
    ];
    const AGGREGATES: &'static [Aggregate<FieldAccessField>] = &[Aggregate::count("n")];
}

/// The count of each permission set and object, each pair given once.
fn access_by_pair<'a>(
    groups: impl IntoIterator<Item = &'a SetObjectAccess>,
) -> HashMap<(RecordId, String), u64> {
    let mut counts = HashMap::new();
    for group in groups {
        let pair = (group.parent_id, group.sobject_type.clone());
        assert!(
            counts.insert(pair, group.n).is_none(),
            "A group is given twice: {group:?}"
        );
    }
    counts
}

/// A permission set and an object.
type SetAndObject = (RecordId, String);

/// The pairs two counts disagree on, with the count of each.
fn disagreements(
    left: &HashMap<SetAndObject, u64>,
    right: &HashMap<SetAndObject, u64>,
) -> Vec<(SetAndObject, Option<u64>, Option<u64>)> {
    let pairs: HashSet<_> = left.keys().chain(right.keys()).collect();
    pairs
        .into_iter()
        .filter(|pair| left.get(*pair) != right.get(*pair))
        .map(|pair| {
            (
                pair.clone(),
                left.get(pair).copied(),
                right.get(pair).copied(),
            )
        })
        .collect()
}

/// A grouped query with more groups than one answer holds is read whole, each group once.
#[tokio::test]
async fn test_typed_grouped_query_is_read_whole_past_one_answer() {
    let creds = get_credentials().await;
    let client = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");
    let query = GroupedQuery::<SetObjectAccess>::new().expect("The group fields are groupable");

    let mut groups = client.grouped_records(query.clone());
    let whole: Vec<_> = (&mut groups)
        .try_collect()
        .await
        .expect("Every group should be read");
    let (page,) = client.batch((query,)).await.replies;
    let page = page.expect("Batched grouped query should be answered");
    let next = page
        .next
        .expect("The groups after a full answer can be asked for")
        .expect("A full answer has groups after it");
    let after: Vec<_> = client
        .grouped_records_after(next)
        .try_collect()
        .await
        .expect("The groups after the part should be read");
    let pages: Vec<_> = client
        .query_pages(Query::<FieldAccess>::new())
        .try_collect()
        .await
        .expect("Field access pages should be read");

    assert!(
        whole.len() > 2_000,
        "The org needs more groups than one answer holds, found {}",
        whole.len()
    );
    assert!(
        groups.requests().len() >= 2,
        "More than one answer: {:?}",
        groups.requests()
    );
    let mut counted = HashMap::new();
    for access in pages.into_iter().flat_map(|page| page.records) {
        *counted
            .entry((access.parent_id, access.sobject_type))
            .or_insert(0) += 1;
    }
    let whole = access_by_pair(&whole);
    let differing = disagreements(&whole, &counted);
    assert!(
        differing.is_empty(),
        "{} of {} groups differ from the {} counted from records, such as {:?}",
        differing.len(),
        whole.len(),
        counted.len(),
        &differing[..differing.len().min(6)]
    );
    assert!(!page.records.is_empty(), "The part holds groups");
    let in_parts = access_by_pair(page.records.iter().chain(&after));
    let differing = disagreements(&in_parts, &whole);
    assert!(
        differing.is_empty(),
        "{} groups differ between the part with the groups after it and the whole read, such as {:?}",
        differing.len(),
        &differing[..differing.len().min(6)]
    );
}

/// The number of assignments of permission sets of one owner mark.
#[derive(Debug, Deserialize)]
struct OwnedAssignments {
    owned: bool,
    n: u64,
}

impl GroupedRecord for OwnedAssignments {
    type Field = PermissionSetAssignmentField;
    const GROUPS: &'static [GroupField<PermissionSetAssignmentField>] = &[GroupField::of_parent(
        &ParentField::new(
            references::PermissionSet,
            PermissionSetField::IsOwnedByProfile,
        ),
        "owned",
    )];
    const AGGREGATES: &'static [Aggregate<PermissionSetAssignmentField>] = &[Aggregate::count("n")];
}

/// A group by a field of a parent is read into a typed member.
#[tokio::test]
async fn test_typed_grouped_query_groups_by_parent_field() {
    let creds = get_credentials().await;
    let client = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");
    let query = GroupedQuery::<OwnedAssignments>::new().expect("IsOwnedByProfile is groupable");

    let groups: Vec<_> = client
        .grouped_records(query)
        .try_collect()
        .await
        .expect("Groups should be read");
    let pages: Vec<_> = client
        .query_pages(Query::<AssignmentWithParents>::new())
        .try_collect()
        .await
        .expect("Every assignment should be read");

    let mut counted = HashMap::new();
    for assignment in pages.iter().flat_map(|page| &page.records) {
        let owned = assignment
            .parent_of(references::PermissionSet)
            .and_then(|set| set.is_owned_by_profile)
            .expect("An assignment has a permission set");
        *counted.entry(owned).or_insert(0) += 1;
    }
    assert!(!counted.is_empty(), "A scratch org has assignments");
    let grouped: HashMap<_, _> = groups.iter().map(|group| (group.owned, group.n)).collect();
    assert_eq!(grouped.len(), groups.len(), "Each group is given once");
    assert_eq!(grouped, counted);
}

/// A license the org holds for its users.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct UserLicense {
    status: Option<String>,
    total_licenses: Option<i32>,
    created_date: Option<DateTime>,
    license_definition_key: Option<String>,
}

/// The fields of [`UserLicense`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum UserLicenseField {
    Status,
    TotalLicenses,
    CreatedDate,
    LicenseDefinitionKey,
}

impl Record for UserLicense {
    const DESCRIPTOR: &'static SObjectDescriptor = &SObjectDescriptor::new(
        "UserLicense",
        "UserLicense",
        "typed_reads",
        "integration",
        SObjectApi::Rest,
    )
    .with_queryable(true);
    type Field = UserLicenseField;
    const FIELDS: &'static [UserLicenseField] = UserLicenseField::ALL;
}

impl RecordField for UserLicenseField {
    type Record = UserLicense;

    const ALL: &'static [Self] = &[
        Self::Status,
        Self::TotalLicenses,
        Self::CreatedDate,
        Self::LicenseDefinitionKey,
    ];

    fn descriptor(self) -> &'static SObjectFieldDescriptor {
        match self {
            Self::Status => {
                const {
                    &SObjectFieldDescriptor::new(
                        "Status",
                        "status",
                        FieldType::Picklist,
                        "xsd:string",
                    )
                    .with_groupable(true)
                }
            }
            Self::TotalLicenses => {
                const {
                    &SObjectFieldDescriptor::new(
                        "TotalLicenses",
                        "total_licenses",
                        FieldType::Int,
                        "xsd:int",
                    )
                }
            }
            Self::CreatedDate => {
                const {
                    &SObjectFieldDescriptor::new(
                        "CreatedDate",
                        "created_date",
                        FieldType::DateTime,
                        "xsd:dateTime",
                    )
                }
            }
            Self::LicenseDefinitionKey => {
                const {
                    &SObjectFieldDescriptor::new(
                        "LicenseDefinitionKey",
                        "license_definition_key",
                        FieldType::String,
                        "xsd:string",
                    )
                }
            }
        }
    }
}

/// The aggregates of the licenses of one status.
#[derive(Debug, PartialEq, Deserialize)]
struct LicensesOfStatus {
    #[serde(rename = "Status")]
    status: Option<String>,
    total: Option<f64>,
    earliest: Option<DateTime>,
    latest: Option<DateTime>,
    kinds: u64,
    n: u64,
}

impl GroupedRecord for LicensesOfStatus {
    type Field = UserLicenseField;
    const GROUPS: &'static [GroupField<UserLicenseField>] =
        &[GroupField::new(&UserLicenseField::Status)];
    const AGGREGATES: &'static [Aggregate<UserLicenseField>] = &[
        Aggregate::sum(&UserLicenseField::TotalLicenses, "total"),
        Aggregate::min(&UserLicenseField::CreatedDate, "earliest"),
        Aggregate::max(&UserLicenseField::CreatedDate, "latest"),
        Aggregate::count_distinct(&UserLicenseField::LicenseDefinitionKey, "kinds"),
        Aggregate::count("n"),
    ];
}

/// The aggregates of `licenses`, all of the status `status`.
fn aggregated(status: Option<String>, licenses: &[UserLicense]) -> LicensesOfStatus {
    let totals = licenses
        .iter()
        .filter_map(|license| license.total_licenses)
        .map(f64::from);
    let created = licenses.iter().filter_map(|license| license.created_date);
    let keys: HashSet<_> = licenses
        .iter()
        .filter_map(|license| license.license_definition_key.as_deref())
        .collect();
    LicensesOfStatus {
        status,
        total: totals.reduce(|sum, total| sum + total),
        earliest: created.clone().min(),
        latest: created.max(),
        kinds: keys.len() as u64,
        n: licenses.len() as u64,
    }
}

/// The sum, least, greatest and distinct count of a field are read into typed members.
#[tokio::test]
async fn test_typed_grouped_query_reads_aggregates() {
    let creds = get_credentials().await;
    let client = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");
    let query = GroupedQuery::<LicensesOfStatus>::new().expect("The columns suit their fields");

    let groups: Vec<_> = client
        .grouped_records(query)
        .try_collect()
        .await
        .expect("Groups should be read");
    let pages: Vec<_> = client
        .query_pages(Query::<UserLicense>::new())
        .try_collect()
        .await
        .expect("Licenses should be read");

    let mut by_status: HashMap<Option<String>, Vec<UserLicense>> = HashMap::new();
    for license in pages.into_iter().flat_map(|page| page.records) {
        by_status
            .entry(license.status.clone())
            .or_default()
            .push(license);
    }
    assert!(!by_status.is_empty(), "A scratch org has licenses");
    assert_eq!(groups.len(), by_status.len(), "One group for each status");
    for group in &groups {
        let licenses = by_status
            .get(&group.status)
            .unwrap_or_else(|| panic!("No license has the status of {group:?}"));
        assert_eq!(group, &aggregated(group.status.clone(), licenses));
    }
}

//! Typed reads of the resources of a real org, using SF_AUTH_URL.

use std::collections::HashSet;

use super::common::get_credentials;
use base64::{engine::general_purpose::STANDARD, Engine};
use busbar_sf_auth::Credentials;
use busbar_sf_rest::{
    BinaryField, LimitName, OAuthAppUsersRequest, OAuthAppsRequest, RequestWay, ResourceName,
    SalesforceRestClient,
};
use busbar_sf_tooling::ToolingClient;
use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::{
    FieldType, Record, RecordField, SObjectApi, SObjectDescriptor, SObjectFieldDescriptor,
};
use futures::TryStreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// The name of an account.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AccountName {
    id: RecordId,
    name: Option<String>,
}

/// The fields of [`AccountName`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum AccountNameField {
    Id,
    Name,
}

impl Record for AccountName {
    const DESCRIPTOR: &'static SObjectDescriptor = &SObjectDescriptor::new(
        "Account",
        "AccountName",
        "typed_resources",
        "integration",
        SObjectApi::Rest,
    )
    .with_retrieveable(true);
    type Field = AccountNameField;
    const FIELDS: &'static [AccountNameField] = AccountNameField::ALL;
}

impl RecordField for AccountNameField {
    type Record = AccountName;

    const ALL: &'static [Self] = &[Self::Id, Self::Name];

    fn descriptor(self) -> &'static SObjectFieldDescriptor {
        match self {
            Self::Id => const { &SObjectFieldDescriptor::new("Id", "id", FieldType::Id, "tns:ID") },
            Self::Name => {
                const { &SObjectFieldDescriptor::new("Name", "name", FieldType::String, "xsd:string") }
            }
        }
    }
}

/// The facts of `Attachment` that a read of its body needs.
static ATTACHMENT: SObjectDescriptor = SObjectDescriptor::new(
    "Attachment",
    "Attachment",
    "typed_resources",
    "integration",
    SObjectApi::Rest,
)
.with_fields(&[SObjectFieldDescriptor::new(
    "Body",
    "body",
    FieldType::Base64,
    "xsd:base64Binary",
)]);

/// A record of `Attachment`.
#[derive(Deserialize)]
struct Attachment {}

/// The fields of [`Attachment`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum AttachmentField {
    Body,
}

impl Record for Attachment {
    const DESCRIPTOR: &'static SObjectDescriptor = &ATTACHMENT;
    type Field = AttachmentField;
    const FIELDS: &'static [AttachmentField] = &[];
}

impl RecordField for AttachmentField {
    type Record = Attachment;

    const ALL: &'static [Self] = &[Self::Body];

    fn descriptor(self) -> &'static SObjectFieldDescriptor {
        &ATTACHMENT.fields[0]
    }
}

/// The field `Attachment.Body`.
struct AttachmentBody;

impl BinaryField for AttachmentBody {
    type Record = Attachment;
    const API_NAME: &'static str = "Body";
}

/// A client of the org of the tests.
async fn rest_client() -> SalesforceRestClient {
    let creds = get_credentials().await;
    SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client")
}

/// The Id and name of a new account of a test.
async fn create_account(client: &SalesforceRestClient, purpose: &str) -> (RecordId, String) {
    let name = format!(
        "BusbarTypedTest_{purpose} {}",
        jiff::Timestamp::now().as_nanosecond()
    );
    let id = client
        .create("Account", &json!({ "Name": name }))
        .await
        .expect("Create test account should succeed");
    (id.parse().expect("A created record has an Id"), name)
}

/// Deletes the accounts of a test.
async fn delete_accounts(client: &SalesforceRestClient, ids: &[RecordId]) {
    for id in ids {
        client
            .delete("Account", &id.to_string())
            .await
            .expect("Test account should be deleted");
    }
}

/// The limits of an org are read by name, a nested limit too.
#[tokio::test]
async fn test_typed_limits_are_read_by_name() {
    let client = rest_client().await;

    let replied = client.limits().await;
    let limits = replied.reply.expect("Limits should be read");

    let requests = limits
        .get(&LimitName::new("DailyApiRequests"))
        .expect("An org has a daily limit of API requests");
    assert!(requests.max > 0);
    assert!(i64::try_from(requests.max).is_ok_and(|max| requests.remaining <= max));
    assert!(
        limits
            .get(&LimitName::new("PermissionSets"))
            .and_then(|sets| sets.nested(&LimitName::new("CreateCustom")))
            .is_some(),
        "PermissionSets states the limit CreateCustom"
    );
    let unread: Vec<_> = limits.unread().collect();
    assert!(unread.is_empty(), "Every limit is read: {unread:?}");
    assert_eq!(replied.request.way, RequestWay::Alone);
    assert!(replied.request.sends >= 1);
}

/// The resources of a version name their addresses, for the REST and the Tooling API.
#[tokio::test]
async fn test_typed_version_resources_name_addresses() {
    let creds = get_credentials().await;
    let rest = rest_client().await;
    let tooling = ToolingClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create Tooling client");

    let of_rest = rest
        .resources()
        .await
        .reply
        .expect("REST resources should be read");
    let of_tooling = tooling
        .resources()
        .await
        .reply
        .expect("Tooling resources should be read");

    for name in ["query", "sobjects", "limits"] {
        assert!(
            of_rest.address(&ResourceName::new(name)).is_some(),
            "The REST API names {name}"
        );
    }
    let query = of_rest
        .address(&ResourceName::new("query"))
        .expect("The REST API names query");
    assert!(query.as_str().ends_with("/query"), "{query}");
    for name in ["query", "executeAnonymous"] {
        assert!(
            of_tooling.address(&ResourceName::new(name)).is_some(),
            "The Tooling API names {name}"
        );
    }
}

/// A retrieve by Id answers each Id in the order asked, with no record for an Id whose record is
/// deleted.
#[tokio::test]
async fn test_typed_retrieve_records_answers_each_id_in_order() {
    let client = rest_client().await;
    let (first, first_name) = create_account(&client, "RetrieveFirst").await;
    let (deleted, _) = create_account(&client, "RetrieveDeleted").await;
    let (third, third_name) = create_account(&client, "RetrieveThird").await;
    delete_accounts(&client, &[deleted]).await;

    let retrieved: Result<Vec<_>, _> = client
        .retrieve_records::<AccountName>([third, deleted, first])
        .try_collect()
        .await;
    delete_accounts(&client, &[first, third]).await;

    let answers: Vec<_> = retrieved
        .expect("Records should be retrieved")
        .into_iter()
        .map(|answer| (answer.id, answer.record))
        .collect();
    let kept = |id, name| {
        Some(AccountName {
            id,
            name: Some(name),
        })
    };
    assert_eq!(
        answers,
        [
            (third, kept(third, third_name)),
            (deleted, None),
            (first, kept(first, first_name)),
        ]
    );
}

/// A binary field arrives as a stream of the bytes the org stores.
#[tokio::test]
async fn test_typed_binary_field_gives_the_stored_bytes() {
    let client = rest_client().await;
    let sent: Vec<u8> = (0..=u8::MAX).cycle().step_by(7).take(300_000).collect();
    let (account, _) = create_account(&client, "BinaryField").await;

    let attachment = client
        .create(
            "Attachment",
            &json!({
                "ParentId": account,
                "Name": "BusbarIntTest_BinaryField.bin",
                "Body": STANDARD.encode(&sent),
            }),
        )
        .await;
    let received: Result<Vec<_>, String> = async {
        let id = attachment
            .map_err(|error| error.to_string())?
            .parse()
            .map_err(|_| "A created record has no Id".to_owned())?;
        let body = client.binary_field::<AttachmentBody>(id).await.reply;
        body.map_err(|error| error.to_string())?
            .try_collect()
            .await
            .map_err(|error| error.to_string())
    }
    .await;
    // The org deletes an account's attachments with it.
    delete_accounts(&client, &[account]).await;

    let received = received.expect("Attachment body should be read").concat();
    assert_eq!(received.len(), sent.len());
    assert!(received == sent, "The bytes differ from those sent");
}

/// The page size the org states for a list of OAuth usage.
const OAUTH_PAGE_SIZE: usize = 100;

/// The OAuth usage of an org is read to its last page, and each user row of an app names that app.
#[tokio::test]
async fn test_typed_oauth_usage_reads_apps_and_their_users() {
    let client = rest_client().await;

    let mut rows = client.oauth_usage_pages(OAuthAppsRequest).into_rows();
    let apps: Vec<_> = (&mut rows)
        .try_collect()
        .await
        .expect("Apps should be read");

    if apps.len() < OAUTH_PAGE_SIZE {
        let ways: Vec<_> = rows.requests().iter().map(|request| request.way).collect();
        assert_eq!(ways, [RequestWay::Alone]);
    }
    for app in apps {
        let users: Vec<_> = client
            .oauth_usage_pages(OAuthAppUsersRequest::new(app.app))
            .into_rows()
            .try_collect()
            .await
            .expect("Users of the app should be read");
        assert!(users
            .iter()
            .all(|user| user.app.is_none_or(|of| of == app.app)));
        let distinct: HashSet<_> = users.iter().map(|user| user.user).collect();
        assert_eq!(distinct.len(), users.len(), "Each user is given once");
    }
}

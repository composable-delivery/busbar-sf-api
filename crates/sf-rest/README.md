# busbar-sf-rest

Salesforce REST API client (CRUD, Query, Describe, Composite, Collections).

This crate is part of the **busbar-sf-api** workspace.

- Prefer the facade crate for most usage: https://crates.io/crates/busbar-sf-api
- Docs: https://docs.rs/busbar-sf-rest
- Repo: https://github.com/composable-delivery/busbar-sf-api

## When to use this crate directly

Use `busbar-sf-rest` if you only want the REST API client without pulling in Bulk/Metadata/Tooling.

## Typed queries of records

A query reads the records of an object into a type that implements `Record` of `busbar-sf-types`: a generated record, or a struct of your own with the fields you need. The type states the object and the fields, so there is no SOQL to write. Enable the feature of each object you read:

```toml
busbar-sf-types = { version = "0.0.2", default-features = false, features = ["sobject-user"] }
```

```rust,no_run
use busbar_sf_rest::{Query, QueryField, Record, SalesforceRestClient};
use busbar_sf_types::sobjects::user::{User, UserField};
use busbar_sf_types::sobjects::SObjectDescriptor;
use futures::TryStreamExt;
use serde::Deserialize;

/// The name of a user.
#[derive(Debug, Deserialize)]
struct UserName {
    /// `Username`.
    #[serde(rename = "Username")]
    username: Option<String>,
}

impl Record for UserName {
    const DESCRIPTOR: &'static SObjectDescriptor = User::DESCRIPTOR;
    type Field = UserField;
    const FIELDS: &'static [UserField] = &[UserField::Username];
}

async fn print_active_users(
    client: &SalesforceRestClient,
) -> Result<(), Box<dyn std::error::Error>> {
    let query = Query::<UserName>::new()
        .matching(UserField::IsActive.equals(true))?
        .ordered_by(UserField::Username.ascending())?;
    let mut pages = client.query_pages(query);
    while let Some(page) = pages.try_next().await? {
        for user in &page.records {
            println!("{:?}", user.username);
        }
    }
    Ok(())
}
```

- Each page is requested when the stream is polled for it. Drop the stream to stop.
- `Page::total_size` is `None` when the org does not state the number of records.
- `reading_as` gives the same query for another record type of its object, such as one without a field the org refuses with `INVALID_FIELD`.
- A field of a parent is a condition through `ParentField::new(reference, field)`, such as `ParentField::new(references::Assignee, UserField::IsActive).equals(true)`. A field of an object that is neither the queried one nor its parent does not compile. A condition the object's facts forbid, such as one on a field that is not filterable, is a `BuildQueryError` before any request.
- In a struct of your own, list in `FIELDS` every member it reads. The compiler does not compare the two, and an `Option` member left out is read as `None`.
- A condition on a field with a fraction takes a `FiniteNumber`, made from an `f64`.
- `including_deleted` reads deleted and archived records too, and `page_size` asks for smaller pages.
- `RecordWithParent` reads a record with the parent of one of its references, and `parent_of` returns the parent by that reference. `Subquery` narrows records by those of another object, at most twice in one query.
- When the org answers with errors, `Error::api_errors` holds the HTTP status and each error with its typed code.
- The Tooling API answers a query of `FullName` or `Metadata` only when it has one record. Read many records of an object with either, such as `ApexClass`, into a record type without them.

## Groups of records

A `GroupedQuery` counts and summarizes records in the org with `GROUP BY`. A struct that implements `GroupedRecord` states the fields it groups by and its aggregates: `COUNT(Id)`, `COUNT_DISTINCT`, `MIN`, `MAX` and `SUM`.

```rust,no_run
use busbar_sf_rest::{
    Aggregate, GroupField, GroupedQuery, GroupedRecord, QueryField, SalesforceRestClient,
};
use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::user::UserField;
use futures::TryStreamExt;
use serde::Deserialize;

/// The users of one profile.
#[derive(Debug, Deserialize)]
struct ProfileUsers {
    /// `ProfileId`.
    #[serde(rename = "ProfileId")]
    profile: Option<RecordId>,
    /// `COUNT(Id)`.
    users: u64,
}

impl GroupedRecord for ProfileUsers {
    type Field = UserField;
    const GROUPS: &'static [GroupField<UserField>] = &[GroupField::new(&UserField::ProfileId)];
    const AGGREGATES: &'static [Aggregate<UserField>] = &[Aggregate::count("users")];
}

async fn print_profiles(client: &SalesforceRestClient) -> Result<(), Box<dyn std::error::Error>> {
    let active = UserField::IsActive.equals(true);
    let query = GroupedQuery::<ProfileUsers>::new()?.matching(active)?;
    let mut profiles = client.grouped_records(query);
    while let Some(profile) = profiles.try_next().await? {
        println!("{:?}: {} users", profile.profile, profile.users);
    }
    Ok(())
}
```

- **Every group.** One answer holds 2,000 groups at most. The read goes on from the last value of the first group field that is an ID, a whole number, a date or a date and time, so of these put the one with the most values first. It does not go on from text or a picklist. When it cannot go on, the stream ends with an error, never with a part of the groups as if they were all.
- **Names.** An aggregate and a field of a parent have an alias, the name of the member that reads the value. A reserved word of SOQL, `expr` alone or with a number, an alias given twice, the name of a field of the object and `attributes` do not compile. A column that no member reads is a `BuildQueryError`.
- **A group by a field of a parent can count fewer records.** An org was observed to leave records of `FieldPermissions` and `ObjectPermissions` out of a group by a field of a parent that it counts in a group by a field of the object and in `Query::count`.
- **A sum has a fraction part.** An org answers `SUM` of an `int` field as `5618.0`; read it into a floating-point member.
- **In a batch.** A `GroupedQuery` is a part of `batch`, whose reply is a `GroupedPage`; `grouped_records_after` reads the groups after it. An org refuses it as a query job, so `busbar-sf-bulk` does not take it.

## Fewer requests for the same records

| You want | Call | Requests |
|---|---|---|
| the pages of one query, each when you ask for it | `query_pages` | one a page |
| every page of one query, up to some ten thousand records | `composite_pages` | one for the first page, then one for five pages |
| the number of records of one query | `count` with `Query::count` | one |
| the first pages or the counts of several queries | `batch`, `batch_each` | one for 25 queries |
| every record of a query of any size | `BulkApiClient::read_by_count` of `busbar-sf-bulk` | chosen from the number of records |

`composite_pages` gives the same stream of pages as `query_pages`:

```rust,no_run
use busbar_sf_rest::{PagesPerRequest, Query, SalesforceRestClient};
use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignment;
use futures::TryStreamExt;

async fn count_records(client: &SalesforceRestClient) -> busbar_sf_rest::Result<usize> {
    let query = Query::<PermissionSetAssignment>::new();
    let mut pages = client.composite_pages(query, PagesPerRequest::Five);
    let mut records = 0;
    while let Some(page) = pages.try_next().await? {
        records += page.records.len();
    }
    println!("{records} records in {} requests", pages.requests().len());
    Ok(records)
}
```

`batch` answers each of its parts in its own type:

```rust,no_run
use busbar_sf_rest::{Query, SalesforceRestClient};
use busbar_sf_types::sobjects::permission_set::PermissionSet;
use busbar_sf_types::sobjects::user::User;

async fn print_sizes(client: &SalesforceRestClient) {
    let parts = (Query::<PermissionSet>::new(), Query::<User>::new().count());
    let (permission_sets, users) = client.batch(parts).await.replies;
    match permission_sets {
        Ok(page) => println!("{:?} permission sets", page.total_size),
        Err(refused) => println!("no permission sets: {refused}"),
    }
    if let Ok(users) = users {
        println!("{users} users");
    }
}
```

- **Time.** Five pages of 2,000 records took two to three seconds in one composite request, and 4.4 seconds one by one.
- **From 50,000 records on, use a query job.** One took three or four requests and 2.9 to 5.5 seconds for 12 to 48,543 records, where 50,000 records are about five composite requests. `read_by_count` changes to a job at that number, which you can set.
- **Memory.** The answer to a composite request or a batch is held whole, up to `ClientConfig::max_response_bytes`. Ask for fewer pages in a request, or smaller ones with `page_size`, for records with long text.
- **Errors.** A refused page ends the stream after the pages before it. A refused part of a batch is a `PartError` in the place of its reply, and the other parts are answered. `?` makes either an `Error` of the kind `ErrorKind::Part`.
- **More than 25 parts** are sent in several batches, up to `ClientConfig::max_requests_in_flight` (four) at the same time. The replies keep the order of the requests.
- **Requests.** `requests()` of the pages or replies has one `SentRequest` for each request, with the way it travelled.
- **A resource of your own** is a part when its type implements `BatchPart`.
- **The Tooling API.** A first page or a count of its objects can be a part of a batch. No org has been asked for their further pages as parts, so `composite_pages` asks for each page of a Tooling object alone, as `query_pages` does.

## Limits, resources, records by ID and binary fields

```rust,no_run
use busbar_sf_rest::{LimitName, ResourceName, SalesforceRestClient};
use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::user::User;
use futures::TryStreamExt;

async fn print_org(
    client: &SalesforceRestClient,
    ids: Vec<RecordId>,
) -> Result<(), busbar_sf_rest::Error> {
    let limits = client.limits().await.reply?;
    if let Some(limit) = limits.get(&LimitName::new("DailyApiRequests")) {
        println!("{} of {} requests left", limit.remaining, limit.max);
    }
    let resources = client.resources().await.reply?;
    println!("{:?}", resources.address(&ResourceName::new("jobs")));

    let mut users = client.retrieve_records::<User>(ids);
    while let Some(user) = users.try_next().await? {
        println!("{}: {}", user.id, user.record.is_some());
    }
    Ok(())
}
```

- **Limits.** `OrgLimits` holds every limit the org sends. An entry of another form does not fail the read, and `unread` gives its name.
- **Records by ID.** `retrieve_records` asks for up to 2,000 IDs in one request and splits a longer list. It gives one `RetrievedRecord` for each ID, in the order asked, whose `record` is `None` when the org gave none.
- **Binary fields.** `binary_field` gives the content of a `base64` field, such as the body of an event log file, as a `ResponseBody`: the bytes arrive as they are read, and none are kept. A type that implements `BinaryField` names the record type and the field.
- **Requests.** `limits`, `resources` and `binary_field` return `Replied`, and `retrieve_records` has `requests()`: each request with the times it was sent and the API usage.

## OAuth usage

`oauth_usage_pages` reads the apps the users of an org have authorized (`OAuthAppsRequest`) or the users of one app (`OAuthAppUsersRequest`):

```rust,no_run
use busbar_sf_rest::{OAuthAppsRequest, OAuthAppUsersRequest, SalesforceRestClient};
use futures::TryStreamExt;

async fn print_users(client: &SalesforceRestClient) -> busbar_sf_rest::Result<()> {
    let mut apps = client.oauth_usage_pages(OAuthAppsRequest).into_rows();
    while let Some(app) = apps.try_next().await? {
        let mut users = client
            .oauth_usage_pages(OAuthAppUsersRequest::new(app.app))
            .into_rows();
        while let Some(user) = users.try_next().await? {
            println!("{}: {} last used {:?}", app.app, user.user, user.last_used_at);
        }
    }
    Ok(())
}
```

- **The last page.** An org gives the address of a next page with every page. A page with fewer rows than the page size its own address states is the last, and no request follows it.
- **Next addresses.** Only an address of the list asked for is followed. Another, the page's own or that of a page before it is an error.
- **Reads only.** The crate has no call that revokes a token, and the address an org sends for that is not kept.
- **In a batch.** Each request is a part of `batch` and `batch_each`, whose reply is the first page; `oauth_usage_pages_after` reads on from `OAuthUsagePage::next`.
- **Requests.** `requests()` of the pages or rows has one `SentRequest` for each request.

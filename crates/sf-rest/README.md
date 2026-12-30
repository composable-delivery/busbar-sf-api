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
- A field of another object is not a condition of the query: it does not compile. A condition the object's facts forbid, such as one on a field that is not filterable, is a `BuildQueryError` before any request.
- In a struct of your own, list in `FIELDS` every member it reads. The compiler does not compare the two, and an `Option` member left out is read as `None`.
- A condition on a field with a fraction takes a `FiniteNumber`, made from an `f64`.
- `including_deleted` reads deleted and archived records too, and `page_size` asks for smaller pages.
- `RecordWithParent` reads a record with the parent of one of its references, and `parent_of` returns the parent by that reference. `Subquery` narrows records by those of another object, at most twice in one query.
- When the org answers with errors, `Error::api_errors` holds the HTTP status and each error with its typed code.
- The Tooling API answers a query of `FullName` or `Metadata` only when it has one record. Read many records of an object with either, such as `ApexClass`, into a record type without them.

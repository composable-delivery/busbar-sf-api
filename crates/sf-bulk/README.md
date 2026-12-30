# busbar-sf-bulk

Salesforce Bulk API 2.0 client for large-scale data operations.

This crate is part of the **busbar-sf-api** workspace.

- Prefer the facade crate for most usage: https://crates.io/crates/busbar-sf-api
- Docs: https://docs.rs/busbar-sf-bulk
- Repo: https://github.com/composable-delivery/busbar-sf-api

## When to use this crate directly

Use `busbar-sf-bulk` if you only need Bulk operations and don’t want the full REST/Metadata/Tooling surface.

## The records of a typed query

`query_records` reads the records of a `Query` by one query job and gives them as a stream of your own type. You write no SOQL and parse no CSV, and no page of results is held in memory.

```rust,no_run
use busbar_sf_bulk::{BulkApiClient, Query, QueryField};
use busbar_sf_types::sobjects::permission_set_assignment::{
    PermissionSetAssignment, PermissionSetAssignmentField,
};
use futures::TryStreamExt;

async fn read(client: BulkApiClient) -> Result<(), Box<dyn std::error::Error>> {
    let query = Query::<PermissionSetAssignment>::new()
        .matching(PermissionSetAssignmentField::IsActive.equals(true))?;
    let mut assignments = client.query_records(query);
    while let Some(assignment) = assignments.try_next().await? {
        println!("{:?}", assignment.assignee_id);
    }
    if let Some(job) = assignments.status() {
        client.delete_query(job.id).await?;
    }
    Ok(())
}
```

- **Size.** A job takes several requests and some seconds at any size. For a few thousand records, `SalesforceRestClient::query_pages` of `busbar-sf-rest` is sooner.
- **Settings.** `with_poll_interval` is the longest time between two reads of the job's state (5 seconds), `with_max_wait` the longest wait for the job (one hour), and `with_page_size` the most records of a page of results (the org's own number). A query with a `page_size` has that instead.
- **Requests.** The creation is sent once: after a timeout, a lost connection or a 5xx answer the error is `ErrorKind::JobCreationUnknown`, as the org may have made the job. Only HTTP 429, which the org answers before it acts, sends it again. Every other request is sent again as the client's `RetryConfig` says.
- **The job stays.** The read never deletes its job. Delete it with `delete_query` and the ID in `status`, which is there after an error too.
- **Parents.** A parent whose columns are all empty is read as absent: the results do not tell a parent the user cannot read from one with no values.
- **Objects.** Enable the `sobject-…` features of `busbar-sf-types` for the objects you read. An object of the Tooling API does not compile.

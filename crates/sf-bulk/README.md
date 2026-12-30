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
    if let Some(job) = assignments.job() {
        client.delete_query(job.id).await?;
    }
    Ok(())
}
```

- **Size.** A job takes several requests and some seconds at any size. For a few thousand records pages are sooner; `read_by_count` below chooses between the two.
- **Settings.** `with_poll_interval` is the longest time between two reads of the job's state (5 seconds), `with_max_wait` the longest wait for the job (one hour), and `with_page_size` the most records of a page of results (the org's own number). A query with a `page_size` has that instead.
- **Requests.** The creation is sent once: after a timeout, a lost connection or a 5xx answer the error is `ErrorKind::JobCreationUnknown`, as the org may have made the job. Only HTTP 429, which the org answers before it acts, sends it again. Every other request is sent again as the client's `RetryConfig` says.
- **The job stays.** The read never deletes its job. Delete it with `delete_query` and the ID in `job`, which is there after an error too.
- **Computed records.** A query job gives no record whose `Id` has the key prefix `000`, as observed on `FieldPermissions` and `ObjectPermissions`; pages give them.
- **Parents.** A parent whose columns are all empty is read as absent: the results do not tell a parent the user cannot read from one with no values.
- **Objects.** Enable the `sobject-…` features of `busbar-sf-types` for the objects you read. A query job for an object of the Tooling API does not compile; `read_by_count` below reads such an object by pages.

## The records of a query of any size

`read_by_count` reads the first page alone and chooses the way of the rest from the number of records the org states with it:

| The first page | The read |
|---|---|
| is the last | is over, with one request |
| states fewer than 50,000 records | goes on with composite requests of five pages |
| states 50,000 or more | is one query job for the whole query, in place of the first page |
| states no number, as for a big object | goes on as you say: `UncountedWay::Pages` or `UncountedWay::Job` |
| is of an object of the Tooling API | goes on with one request for each further page, whatever their number |

```rust,no_run
use busbar_sf_bulk::{BulkApiClient, Query, ReadByCount, UncountedWay};
use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignment;
use futures::TryStreamExt;

async fn read(client: BulkApiClient) -> busbar_sf_bulk::Result<()> {
    let query = Query::<PermissionSetAssignment>::new();
    let mut assignments = client.read_by_count(ReadByCount::new(query, UncountedWay::Job));
    while let Some(assignment) = assignments.try_next().await? {
        println!("{:?}", assignment.assignee_id);
    }
    println!("{} requests", assignments.requests().len());
    if let Some(failure) = assignments.job_failure() {
        println!("read by pages: {failure}");
    }
    if let Some(job) = assignments.job() {
        client.delete_query(job.id).await?;
    }
    Ok(())
}
```

- **The threshold.** A query job took three or four requests and 2.9 to 5.5 seconds for 12 to 48,543 records. A composite request brings 10,000 records in two to three seconds, so 50,000 are about five of them. Set another with `job_threshold`.
- **A job that gives no record** returns the read to pages, from the first page on. `job_failure` says what happened to it. The job of a read that ended its wait is left running.
- **A job that counts fewer.** A job that completes with fewer records processed than the org stated with the first page returns the read to pages, with none of its records. Nothing is compared when the org states no number.
- **Page sizes.** The query's `page_size` is that of its pages, and `with_page_size` that of the results of the job. Neither is used for the other.
- **Values.** A parent with no value in any selected field is absent when a job reads it and present when pages do. Give its record type the `Id` to read the same either way.
- **The number.** `total_size` is the number of records the org states with the first page, read between records, from the first one on. To show the number while the read waits for a query job, read the steps (`read_steps`), which give `ReadStep::TotalSize` before the job.
- **The Tooling API.** No org has been asked for the pages of a Tooling object by a composite request or a query job, so neither is sent for one.
- **Every step.** `read_steps` gives each request, the number of records the org states, the news of the job and the records as they happen.

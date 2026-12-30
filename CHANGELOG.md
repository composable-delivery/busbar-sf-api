# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `busbar-sf-client`: `SfHttpClient::with_service` builds a client over a caller-supplied `tower` service, and `SfHttpClient::send_once` and `SalesforceClient::send_once` send a request once, without retry.
- `busbar-sf-client`: `HttpRequest`, `HttpResponse`, `HttpService` and `BoxError` name the transport's types; `ReqwestService` is the default transport and `ReqwestService::without_redirects` one that follows no redirect.
- `busbar-sf-client`: `RequestBuilder::credential` with `Placement` states where a request's credential goes, and `Authorize`, `AuthorizeLayer`, `AccessToken` and `AuthorizeError` apply it inside the transport.
- `busbar-sf-client`: `SalesforceClient::with_http_client` builds a client over an `SfHttpClient`, and `Response::from_http` builds a response from an `HttpResponse`.
- `busbar-sf-client`: `ReqwestService::from_builder` takes a `reqwest::ClientBuilder` and sets the same-origin redirect policy of `ReqwestService::new` on it, replacing any policy the caller set, so no `ReqwestService` sends a request body that carries a credential to another origin by a redirect.
- `busbar-sf-client`: the `reqwest` feature, on by default, gates the reqwest transport.
- `busbar-sf-client`: a response body cannot grow without bound in memory. `ClientConfig::max_response_bytes` (default `ClientConfig::DEFAULT_MAX_RESPONSE_BYTES`, 256 MiB; set with `ClientConfigBuilder::with_max_response_bytes`) is the most bytes of one body the client holds. `ReqwestService` refuses a body whose `Content-Length` exceeds it before reading and stops reading a body of unknown length once it exceeds it (`ReqwestService::with_max_response_bytes` sets the limit of a service built by `from_builder`), returning a boxed `BodyLimitExceeded`; `SfHttpClient` refuses any longer body a caller-supplied service returns. Both are the new, non-retried `ErrorKind::ResponseTooLarge { limit }`, which holds none of the body. `ClientConfig` gains the public field, so a struct literal of it must set it.
- `busbar-sf-rest`: typed queries of records. `SalesforceRestClient::query_pages` takes a `Query<R>` for any `R` that implements `busbar_sf_types::sobjects::Record`, a generated record or a struct of your own with some of an object's fields, and returns `Pages<R>`, a stream of `Page<R>` with the records, the number of records of the whole query and the API usage. Each page is requested when the stream is polled for it. The record's descriptor decides the object and whether the REST or the Tooling API is asked; no SOQL, name or URL is written as text.
- `busbar-sf-rest`: `QueryField` gives each field of a generated field enum its conditions (`Condition`, and `SemiJoin` for the values of a `Subquery`) and its `Order`; `Literal` is the typed value of a condition. `RecordWithParent` reads a record with the parent of a generated `Reference`. `RecordWithParent::parent_of` returns a parent by its reference, and `FiniteNumber` is a number with a fraction in a condition. A field or reference of another object, a record type whose `DESCRIPTOR` and `Field` are of two objects, one reference followed twice, a semi-join under `or`, `!` or another semi-join, a third semi-join (`SemiJoinCount`), an object that is not queryable, and deleted records of a Tooling API object do not compile. `BuildQueryError` refuses, before any request, a condition on a field that is not filterable, an order by one that is not sortable, a value of a type the field does not hold, an empty list, a semi-join by a field that holds no record ID and one of the IDs of two different objects.
- `busbar-sf-rest`: `ParentField` is a field of a parent, reached through a generated `Reference`, in a condition: `ParentField::new(references::Assignee, UserField::IsActive).equals(true)`. It has every comparison of `QueryField`, which is sealed, is not a subtrait of `RecordField` and names the field enum of the queried object as `QueryField::Field`. The `field` of `BuildQueryError::NotFilterable`, `EmptyList` and `WrongValueType` is a `SelectedField`, which names the parent that has the field, if any. The struct variants of `BuildQueryError` are `#[non_exhaustive]`: a pattern of one ends in `..`.
- `busbar-sf-client`, `busbar-sf-rest`: `Error::api_errors` returns the `ApiErrors` of an org's answer: its HTTP status and every `ApiError` of its body, each with an `ApiErrorCode` (a `StatusCode` where `busbar-sf-types` lists the code, its text where it does not), its message and its fields. It is present for 429 and 5xx answers too. No error kind changes.
- `busbar-sf-bulk`: the records of a typed query read by one query job. `BulkApiClient::query_records` takes a `Query<R>` and returns `JobRecords<R>`, a stream of `R`. It creates the job, reads its state until the job is over and reads the results page by page, giving each record as its line arrives; no page is held in memory. `JobRecords::job` returns the job (`QueryJobStatus`, with a typed `QueryJobId`) and `JobRecords::requests` each request with the API usage its answer states. `Query::page_size` sets the most records of a results page, and `BulkApiClient::with_page_size` that of a query without one. A query of an object whose descriptor names the Tooling API does not compile. A query job gives no record whose `Id` has the key prefix `000`, as observed on `FieldPermissions` and `ObjectPermissions`.
- `busbar-sf-bulk`: `BulkApiClient::abort_query` and `delete_query` take a `QueryJobId`, which is made from a `RecordId` with the key prefix `750`; any other is a `NotJobIdError`.
- `busbar-sf-bulk`: `Error::api_errors` returns the `ApiErrors` of an org's answer, and `ErrorKind` has `JobCreationUnknown`, `JobWaitEnded`, `JobNotCompleted`, `UnexpectedColumn`, `UnreadableRecord`, `IncompletePage` and `MissingLocator` for the read of a typed query.
- `busbar-sf-client`: a response body read as it arrives. `SfHttpClient::execute_streamed` and `SalesforceClient::execute_streamed` return a `Response<ResponseBody>`, whose `ResponseBody` is a stream of chunks, decoded from gzip as it is read and with no limit on its length. The request carries the mark `StreamedBody`, which a transport service follows by returning a body made with `ResponseBody::from_stream`; `ReqwestService` does. A body that sends nothing for `ClientConfig::body_idle_timeout` (default one minute) ends with `ErrorKind::BodyIdle`, also when the client collects it for `execute` or `send_once`.
- `busbar-sf-client`: `RequestBuilder::retry` takes a `RetryCondition`, the faults after which the request is sent again. `RetryCondition::RateLimited` is for a request that makes something in the org each time it is carried out: it is sent again after HTTP 429 alone.
- `busbar-sf-client`: `SalesforceClient::config` returns the configuration of its HTTP client, and `security::message::redact` redacts access tokens and session IDs in a message.
- `busbar-sf-rest`: `Query::soql` returns the SOQL of a typed query, `Query::includes_deleted` whether it reads deleted records, `Query::asked_page_size` the page size it asks for (a `NonZeroU32`, as `Query::page_size` takes), and `SelectedRecord::selected_fields` the `SelectedField`s it selects.
- `busbar-sf-rest`: the pages of a typed query with fewer requests. `SalesforceRestClient::composite_pages` reads the first page alone and the pages after it up to five to one composite request (`PagesPerRequest`; six do not compile), as the same `Pages<R>` that `query_pages` gives. `Page::next` is the page after a page (`NextPage`), and `pages_after` and `composite_pages_after` read on from it. A page the org refuses as a part ends the stream with `ErrorKind::Part`, whose errors `Error::api_errors` holds. Each page of an object of the Tooling API is asked for alone.
- `busbar-sf-rest`: `Query::reading_as` returns the same query for another record type of its object, with every condition, order, limit, page size and the choice of deleted records. A record type of another object does not compile.
- `busbar-sf-rest`: grouped queries. A type that implements `GroupedRecord` states the fields it groups by (`GroupField`, a field of the object or of a parent) and its aggregates (`Aggregate`: `COUNT(Id)`, `COUNT_DISTINCT`, `MIN`, `MAX` and `SUM`), and `GroupedQuery` takes every condition a `Query` takes. `SalesforceRestClient::grouped_records` returns `GroupedRecords`, a stream of every group: after a full answer of 2,000 groups it asks again from the last value of the first group field that is an ID, a whole number, a date or a date and time, and gives each group once. As a part of a batch the reply is a `GroupedPage`, and `grouped_records_after` reads the groups after it (`GroupedPage::next`, a `NextGroups`). A full answer that cannot be read on from is `ErrorKind::KeyFillsAnswer` or `ErrorKind::KeyNotContinued`. A field of another object, and an alias that is a reserved word, `expr` alone or with a number, a field name, `attributes` or given twice, do not compile; `BuildQueryError` has `NotGroupable`, `GroupedTwice`, `NotAggregatable` and `ColumnNotRead`. `ParentField::new` is a `const fn`.
- `busbar-sf-rest`: `SalesforceRestClient::count` sends the `CountQuery` of `Query::count` as one request of its own, to the REST or the Tooling API, and returns `Counted`, the number or the error with the `SentRequest`.
- `busbar-sf-rest`: independent typed requests as parts of composite batches. `SalesforceRestClient::batch` takes a part, a `Vec` of parts or a tuple of up to eight of these, and returns each reply in its own type (`Batched`); `batch_each` takes any number of parts of one type and returns their replies as a stream (`BatchReplies`). A part is a `Query`, whose reply is its first page, a `CountQuery` made by `Query::count`, whose reply is a number, or a type of your own that implements `BatchPart` and `BatchResource`. More than 25 parts are sent in several batches at the same time. A part that is refused, or whose batch fails, is a `PartError` in the place of its reply, and the other replies are given. `PartError<E>` holds the error type `E` of the part, and `?` makes an `Error` of the kind `ErrorKind::Part` of it.
- `busbar-sf-bulk`: `BulkApiClient::read_by_count` reads the records of a typed query in the way their number asks for: one request when the first page is the last, composite requests under a threshold, and one query job from it on. `ReadByCount` holds the query, the `UncountedWay` for a query whose number of records the org does not state, and the `JobThreshold`. The default threshold is 50,000 records: a query job took three or four requests and 2.9 to 5.5 seconds for 12 to 48,543 records, and a composite request brings 10,000 records in two to three seconds. A job that gives no record, or that completes with fewer records processed than the org stated with the first page (`JobFailure::FewerRecordsThanCounted`), returns the read to pages, and `RecordsByCount::job_failure` holds the `JobFailure`. `BulkApiClient::read_steps` gives each request, the number of records the org states (`ReadStep::TotalSize`, also `RecordsByCount::total_size`), the news of the job and the records as `ReadStep`s. The records of an object of the Tooling API are read one page per request, with no composite request and no query job.
- `busbar-sf-rest`: `SentRequest` states the way a request travelled (`RequestWay`: alone, a composite request, a composite batch or a query job), the number of times it was sent and the API usage of its answer. `Pages::requests`, `BatchReplies::requests`, `Batched::requests`, `JobRecords::requests` and `RecordsByCount::requests` return those of a read.
- `busbar-sf-client`: `ClientConfig::max_requests_in_flight`, four by default, is the most requests one call that sends several has in flight. `ApiErrors::from_body` reads the errors of an answer's body.
- `busbar-sf-client`: the source of an `ErrorKind::RetriesExhausted` error is the error of the last attempt.
- `busbar-sf-wasm-types`: `DEFAULT_API_VERSION` names the API version a `MetadataRetrieveRequest` uses when it names none; its value is unchanged.
- `busbar-sf-auth`, `busbar-sf-rest`, `busbar-sf-bulk`, `busbar-sf-tooling` and `busbar-sf-metadata`: a `reqwest` feature, on by default, forwards to the `reqwest` feature of `busbar-sf-client` and of the member crates each depends on; the root `busbar-sf-api` crate has a `reqwest` feature, on by default, that forwards to every enabled member. With `default-features = false`, none of these crates compiles reqwest and a caller supplies its own transport.
- `busbar-sf-auth`: `OAuthClient::with_http_client`, `WebFlowAuth::with_http_client` and `JwtAuth::with_http_client` send every request through a caller-supplied client.
- `busbar-sf-auth`: `OAuthClient::exchange_token` performs the OAuth 2.0 token exchange, with `SubjectToken`, `ClientId`, `HandlerName`, `TokenExchangeResponse`, `ReplyInstanceUrl`, `TokenExchangeRefusal`, `RefusalSource`, `TokenExchangeUnreadable` and `UnreadableBody`.
- `busbar-sf-auth`: `TokenExchangeRequest` is the RFC 8693 token exchange request, with `TokenTypeIdentifier` for the token type URIs and the redacted secrets `ActorToken` and `ClientSecret`.
- `busbar-sf-auth`: `ReplyInstanceUrl::as_str` returns the text of an instance URL the reply held.
- `busbar-sf-auth`: `OAuthClient::revoke_access` revokes the access token held by the client's transport.
- `busbar-sf-auth`: `IncompleteTokenReply` holds the live access token, the refresh token, and the `instance_url`, `id`, `token_type`, `scope` and `issued_at` members of a successful token reply that a flow cannot return, and `Error::incomplete_token_reply` returns it.
- `busbar-sf-client`: `AccessToken::expose_secret` returns the token text.
- `busbar-sf-auth`: `SfdxAuthUrl` parses a `force://` auth URL.
- `busbar-sf-auth`: `SalesforceCredentials::revoke_session_with_http_client` and `SalesforceCredentials::from_sfdx_auth_url_with_http_client` send their request through a caller-supplied `SfHttpClient` and are available without the `reqwest` feature; `revoke_session` and `from_sfdx_auth_url` run the same code with the default client.
- `busbar-sf-metadata`: `MetadataClient::from_client` builds a client over a `SalesforceClient`, and `Error::http_status` returns the status of a non-2xx answer.
- `busbar-sf-metadata`: `MetadataClient::retrieve` starts the retrieve a generated `RetrieveRequest` describes.
- `busbar-sf-metadata`: `ErrorKind::RequestNotSerialized`, `InvalidApiVersion` and `TooManyComponents`.
- `busbar-sf-metadata`: `ComponentArchive` builds, without a client, the zip file of typed metadata components and their `package.xml` (`typed` feature). Each component is written by the Metadata API XML writer of `busbar-sf-types` at the path its registry of metadata types gives, and the manifest is the generated `Package`. `MetadataClient::deploy_component`, `deploy_components` and `deploy_component_archive` deploy one component, several of one type, and an archive of several types; they take the generated `DeployOptions`, return the generated `AsyncResult`, and send `singlePackage` true.
- `busbar-sf-metadata`: `ErrorKind::NoComponents`, `MissingFullName`, `InvalidFullName`, `UnexpectedFullName`, `DuplicateComponent`, `ComponentNotSerialized` and `UnsupportedComponent`, with the reason enum `UnsupportedReason` (`Unregistered`, `ContentFile`, `Child`, `InSubdirectory`, `Folder`, `OtherFileLayout`), are the refusals of a typed deployment. None holds component content.
- `busbar-sf-metadata`: `ComponentArchive` places a type of org settings. A `SecuritySettings` is written to `settings/Security.settings` and listed in the manifest as the member `Security` of the type `Settings`; its `fullName` is absent or is `Security`, another `fullName` is `ErrorKind::UnexpectedFullName`, as it is for a `CustomLabels` not named `CustomLabels`, and a second component of one settings type is `ErrorKind::DuplicateComponent`. A component is placed by the registry type and the settings member that its `busbar_sf_types::descriptor::TypeDescriptor` states (`registry_type_name`, `settings_member`), not by its type's name, so a type outside `busbar-sf-types` states them with `TypeDescriptor::with_registry_type_name` and `with_settings_member`, and is `UnsupportedReason::Unregistered` without the first.
- `busbar-sf-metadata`: a component of a type with a legacy suffix, such as `CustomPageWebLink`, is written with the type's suffix (`weblinks/<name>.weblink`). The registry's legacy suffix only recognises existing source files and is never written.

- `busbar-sf-client`: `Response::sends` and `Error::sends` return the number of times a request was sent, the client's repeats included; `Error::sends` is `None` for an error that states no request, such as one a `ResponseBody` ends with. A JSON method asked for an `Answer<T>` in place of a `T` returns the value with that number. A layer of the transport service that sends a request again itself adds its sends with `Sends::add_one`, from the extensions of the `HttpRequest`. `Error::sends` of `busbar-sf-rest`, `busbar-sf-tooling`, `busbar-sf-bulk` and `busbar-sf-metadata` returns the number of the client's error.
- `busbar-sf-client`: `RetryCondition::Unavailable` sends a request again after the faults of `AnyFault` but HTTP 500, and `execute_any_status` of `SfHttpClient` and `SalesforceClient` sends a request again as its condition says and returns the last answer whatever its status.
- `busbar-sf-client`: `ClientConfig::span` returns the span of a client's method, disabled when `enable_tracing` is false.

- `busbar-sf-rest`: `SalesforceRestClient::resources` asks for the resources of the REST API, as `ToolingClient::resources` of `busbar-sf-tooling` does for those of the Tooling API. Both give `VersionResources`: every resource the org lists, a `ResourceName` with its `ResourceAddress`.
- `busbar-sf-rest`: `OrgLimits` holds every limit an org sends, a `LimitName` with its `Limit`. An entry that has not the form of a limit does not fail the read: `OrgLimits::unread`, and `Limit::unread` for a member of a limit, give its name.
- `busbar-sf-rest`: `SalesforceRestClient::retrieve_records` reads the records of given IDs as a record type `R`, up to 2,000 IDs to a request, and returns `RetrievedRecords<R>`: a stream of one `RetrievedRecord<R>` for each ID, in the order asked, whose `record` is `None` when the org gave none. An object that is not retrieveable and one of the Tooling API do not compile. An answer with another number of records than IDs asked is `ErrorKind::UnexpectedRecordCount`.
- `busbar-sf-rest`: `SalesforceRestClient::binary_field` gives the content of a binary field of one record as a `ResponseBody`, a stream of bytes that arrive. The field is a type that implements `BinaryField`, which names its record type; one its object does not have, and one that holds no binary content, do not compile.
- `busbar-sf-rest`: `Replied<T>` is the reply to one request sent alone, or its error, with the `SentRequest`. `Counted` is `Replied<u64>`.
- `busbar-sf-rest`: the OAuth usage of an org. `SalesforceRestClient::oauth_usage_pages` takes `OAuthAppsRequest`, the apps the users of the org have authorized, or `OAuthAppUsersRequest`, the users of one app, and returns `OAuthUsagePages`, a stream of `OAuthUsagePage`; `into_rows` gives the `OAuthAppUsage` or `OAuthUserUsage` rows. Each request is a part of a composite batch too, whose reply is its first page, and `oauth_usage_pages_after` reads on from `OAuthUsagePage::next`, a `NextOAuthUsagePage`. A page with fewer rows than the page size its own address states, or with no rows when it states none, is the last. A next address of anything but the list asked for is `ErrorKind::UnexpectedNextPage`, and that of the page itself or of a page before it `ErrorKind::RepeatedNextPage`. Every request is a `GET`, and the address that revokes a user's tokens is not kept.
- `busbar-sf-rest`: `ClientError` and `ClientErrorKind` are the error of `busbar-sf-client` and its kind, which a `ResponseBody` ends with.

### Breaking: the limits of an org and the resources of the Tooling API are typed

`SalesforceRestClient::limits` returns `Replied<OrgLimits>` and `ToolingClient::resources` returns `Replied<VersionResources, Error>`, where both returned `Result<serde_json::Value>`. These do not compile:

| Code | Repair |
|---|---|
| `client.limits().await?` | `client.limits().await.reply?` |
| `limits["DailyApiRequests"]["Max"]` | `limits.get(&LimitName::new("DailyApiRequests")).map(\|limit\| limit.max)`; what is left is `limit.remaining` |
| a limit nested in one, such as `limits["DailyApiRequests"]["My App"]` | `limit.nested(&LimitName::new("My App"))`, a `Limit` again; `limit.iter_nested()` gives all of them |
| `client.resources().await?` of a `ToolingClient` | `client.resources().await.reply?` |
| `resources["query"]` | `resources.address(&ResourceName::new("query"))` |
| either value where a `serde_json::Value` is needed | `serde_json::to_value(&limits)?`, with the JSON the org sent |

### Breaking: a request states the number of times it was sent

These do not compile:

| Code | Repair |
|---|---|
| `busbar_sf_client::Error { kind, source }` as a literal | `Error::new(kind)` or `Error::with_source(kind, source)`; for a source that is boxed already, set the field `source` of `Error::new(kind)` |
| `busbar_sf_client::Error { kind, source }` as a pattern | `Error { kind, source, .. }` |
| `SentRequest::new(way, api_usage)` | `SentRequest::new(way, sends, api_usage)` |
| the result of `SalesforceClient::patch_json`, `rest_patch`, `delete_request` or `rest_delete` used as `Result<()>` | the result is `Result<Answer<()>>`: `client.rest_delete(path).await?; Ok(())` |

### Breaking: `DeployOptions::default()` no longer rolls back on error

`busbar-sf-metadata`: `DeployOptions` is the type `busbar-sf-types` generates, and its `default()` is every option false and no test level. Code that deploys with `DeployOptions::default()`, or with `..DeployOptions::default()` for the options it does not name, compiles unchanged and now sends three options with other values:

| Option | The hand-written default | `DeployOptions::default()` now | Effect of the new value |
|---|---|---|---|
| `rollback_on_error` | `true` | `false` | a deployment in which a component fails keeps the components that succeeded; the Metadata API requires `true` for a production org |
| `single_package` | `true` | `false` | an archive whose files are at its root is not read as one package |
| `ignore_warnings` | `true` | `false` | a warning fails the deployment |

Set each of the three explicitly. `deploy_component`, `deploy_components` and `deploy_component_archive` send `singlePackage` true whatever the options hold.

### Breaking: a transport service answers with a `ResponseBody`

`busbar-sf-client`: `HttpService` answers `HttpResponse<ResponseBody>`, a body that is whole or read as it arrives, where it answered `HttpResponse`, whose body is `Bytes`. A service that returns `HttpResponse` and is given to `SfHttpClient::with_service` compiles and works as before. These do not compile:

| Code | Repair |
|---|---|
| `HttpService::new(service)` over a service that returns `HttpResponse` | `HttpService::new(service.map_response(\|response\| response.map(ResponseBody::from)))` |
| a service of your own around `ReqwestService` or `HttpService` whose `Response` is `HttpResponse` | return `HttpResponse<ResponseBody>`, or be generic over the body with `HttpResponse<B>` |
| a call of `ReqwestService` or `HttpService` that reads the body as `Bytes` | `response.into_body().into_bytes(limit).await?` |
| `SfHttpClient::with_service::<S>(service, config)` | `SfHttpClient::with_service::<S, _>(service, config)` |

`ClientConfig` gains the public fields `body_idle_timeout` and `max_requests_in_flight`, so a struct literal that names every field must set them.

### Breaking: `SOAP_ENVELOPE_OPEN` is removed and a SOAP body is authorized as XML

`busbar-sf-client`: the constant `SOAP_ENVELOPE_OPEN` is removed. `Authorize` no longer requires the body of a request with `Placement::SoapSessionHeader` to start with that text. It reads the body as XML events with `quick-xml`, now a dependency of the crate, and writes it back with the session header added:

| The body | Result |
|---|---|
| one XML document whose root is `Envelope` in the namespace `http://schemas.xmlsoap.org/soap/envelope/`, under any prefix or as the default namespace, with or without an XML declaration, white space, comments and processing instructions around it | a `Header` element in that namespace, under the root's prefix, is written immediately after the root's start tag; it holds `SessionHeader` in the namespace of the `SoapApi` with one `sessionId` whose text is the token, escaped. Everything else is written as it was read |
| the `Envelope` has a `Header` child in the SOAP envelope namespace, at any position | refused with `AuthorizeError::SoapHeaderPresent` |
| not XML, empty, another root element, an `Envelope` in another namespace or written as an empty-element tag, an unclosed root, text or a second element outside the root, or a document type declaration | refused with `AuthorizeError::NotSoapEnvelope` |

A refused request is not sent. A caller that built a body from `SOAP_ENVELOPE_OPEN` writes its own SOAP 1.1 envelope.

`busbar-sf-metadata`: a request no longer has a line break between the XML declaration and the `soap:Envelope` start tag.

### Changed

- `busbar-sf-client`: a request whose connection is lost before the whole answer arrives is now repeated as a failed connect is, and ends with `ErrorKind::Connection`; an answer read whole ended with the non-retried `ErrorKind::Other`.
- `busbar-sf-metadata`: `MetadataClient::read_metadata` is sent again, as the client's `RetryConfig` allows, after HTTP 429, 502, 503 and 504 and when no answer came, and not after a SOAP fault; it was sent once. When the last attempt had no answer, the source of the error is an `ErrorKind::RetriesExhausted` of `busbar-sf-client`. Every other operation is sent once, as before. A client made `without_retry` sends every operation once.
- `busbar-sf-client`, `busbar-sf-rest`, `busbar-sf-tooling`, `busbar-sf-bulk` and `busbar-sf-metadata`: no span and no event is made when `ClientConfig::enable_tracing` is false; the spans of the methods and the warning of a repeat were made at either setting. When it is true, no query string of an address, text of a query, message of an org or access token is recorded: a span has no field for an argument that is sent in the query string or is part of a query, and the warning of a repeat states the kind of the fault and its HTTP status in place of the error's text.
- `busbar-sf-rest`: `ErrorKind` is `#[non_exhaustive]`, so a `match` on it needs a wildcard arm, and has the variants `MissingNextPage` (the org says another page of a typed query follows and gives no address for it), `Part` and `UnexpectedPartCount`.
- `busbar-sf-bulk`: `ErrorKind` is `#[non_exhaustive]`, so a `match` on it needs a wildcard arm. `busbar-sf-rest` and `busbar-sf-types` are required dependencies, so the implicit feature `busbar-sf-rest` is gone; `query-builder` still gates `execute_query`.
- `busbar-sf-client`: `busbar-sf-types` is a required dependency, with its `metadata_api` feature, for `StatusCode`. `busbar-sf-rest` re-exports the traits `Record`, `RecordField` and `Reference` of it, and enables no object: enable the `sobject-…` features of the objects you read.
- `busbar-sf-metadata`: every request and every reply is a typed value. Requests are serialized, and replies deserialized, by `quick-xml`'s serde support, inside a typed SOAP envelope; no XML is written or searched as text. `busbar-sf-types` is a required dependency with only its API message features (`metadata_api`, `deploy`), and no metadata component type is enabled by this crate. The generated message types are re-exported at the crate root and are what the client takes and returns:

  | Call | Was | Is |
  |---|---|---|
  | `deploy` | `(&[u8], DeployOptions) -> String` with the hand-written options | `(&[u8], &DeployOptions) -> AsyncResult` with the generated options |
  | `check_deploy_status`, `poll_deploy_status`, `deploy_and_wait` | the hand-written `DeployResult` | the generated `DeployResult`, whose component and test results are under `details` |
  | `cancel_deploy` | the hand-written `CancelDeployResult` | the generated `CancelDeployResult` |
  | `retrieve_unpackaged`, `retrieve_unpackaged_and_wait` | `&PackageManifest`, returning the id | `&Package`, returning `AsyncResult` |
  | `retrieve_packaged` | `(&str) -> String` | `(package_name, api_version) -> AsyncResult` |
  | `check_retrieve_status`, `poll_retrieve_status` | the hand-written `RetrieveResult` | the generated `RetrieveResult` |
  | `describe_metadata`, `describe_value_type` | hand-written results | the generated `DescribeMetadataResult` and `DescribeValueTypeResult` |
  | `list_metadata` | `(&str, Option<&str>) -> Vec<MetadataComponent>` | `(&[ListMetadataQuery]) -> Vec<FileProperties>` |
  | `create_metadata`, `update_metadata`, `upsert_metadata` | `(&str, &[serde_json::Value])` | `(&[T])` for any `T: MetadataType`, returning the generated `SaveResult` or `UpsertResult` |
  | `read_metadata` | `(&str, &[&str]) -> ReadResult` of JSON values | `(&[&str]) -> Vec<Option<T>>`, `None` for a name the org holds no component for |
  | `delete_metadata`, `rename_metadata` | hand-written results | the generated `DeleteResult` and `SaveResult` |

- `busbar-sf-metadata`: every member of `DeployOptions` is sent as given, `run_tests` included whatever the test level.
- `busbar-sf-metadata`: `ErrorKind::RetrieveFailed` holds the `RetrieveResult`, as `DeploymentFailed` holds the `DeployResult`; it held the error message. The message of `DeploymentFailed` also names the test failures.
- `busbar-sf-metadata`: `ErrorKind::Http` is `Http { status, body, omitted_bytes }`; it was `Http(String)` and held only the status. `body` is the reply's body with anything of the form of a session id replaced, cut to its first 2048 bytes, and the message shows it and says when it is cut. The error has no source.
- `busbar-sf-metadata`: `ErrorKind::Timeout` is `Timeout { async_process_id, timeout }`; it was a unit variant that named no deployment or retrieve. `poll_deploy_status` and `poll_retrieve_status` read the state again after a read that fails by a connection failure or a request timeout, where they returned that error; when the time runs out after such a read, its error is the source of the `Timeout`. A SOAP fault, a non-2xx reply and a reply that does not parse still end the poll at once.
- `busbar-sf-metadata`: every error of `deploy_and_wait` and `retrieve_unpackaged_and_wait` after the deployment or retrieve has started names it, and `Error::async_process_id` returns its id. An error that named none, such as a SOAP fault on a read of the status, is now the source of an error of the new kind `ErrorKind::StatusNotRead { async_process_id, cause }`.
- `busbar-sf-metadata`: `read_metadata` reads a `records` element only when its `xsi:type` attribute states the Metadata API name of the type asked for, compared after any prefix; an element that states another type, or none, is an `ErrorKind::Parse` that names both. More than ten names are refused with `ErrorKind::TooManyComponents` before anything is sent, as `delete_metadata` refuses them.
- `busbar-sf-metadata`: a reply is read as a SOAP fault only when the first element of its SOAP body is `Fault` in the SOAP envelope namespace, under any prefix; an element named `Fault` in another namespace is not the operation's `Response` and is an `ErrorKind::Parse`. The crate no longer depends on `tracing`.
- `busbar-sf-metadata`: `ErrorKind::Parse` holds the deserializer's message with anything of the form of a session id replaced, and has no source. A reply whose body holds the `Response` element of another operation is this error.
- `busbar-sf-metadata`: `SoapFault` derives `Deserialize`, `PartialEq` and `Eq` and no longer `Serialize`.
- `busbar-sf-metadata`: `ErrorKind::SoapFault` holds the `SoapFault` of the reply, so its `faultcode` and `faultstring` are its fields; it was `SoapFault(String)` holding formatted text.
- `busbar-sf-auth`: `TokenTypeIdentifier::Other` holding the URI of another variant is equal to that variant and hashes as it.
- `busbar-sf-metadata`: the `typed` feature depends on `zip` with only the deflate method and the `zlib-rs` backend of `flate2`, so it no longer links bzip2, lzma or the zstd C library and builds without the `reqwest` feature.
- `busbar-sf-bridge`: `sf_metadata_deploy` sends `singlePackage` and `ignoreWarnings`, which the removed hand-written `DeployOptions` set by default.
- `busbar-sf-bridge`: `sf_metadata_retrieve` asks for the metadata of a packaged retrieve at the request's `api_version`; it was the client's version. `sf_metadata_deploy` accepts the test level `RunRelevantTests`.
- `busbar-sf-bridge`: `sf_metadata_deploy` refuses, with the code `INVALID_REQUEST` and before anything is sent, a request that names tests in `run_tests` while its `test_level` is not `RunSpecifiedTests`.
- `busbar-sf-bridge`: the REST host functions are always compiled, and `busbar-sf-rest` and `busbar-sf-client` are required dependencies. The `rest` feature enables nothing and remains so that `features = ["rest"]` resolves; `bulk`, `tooling` and `metadata` each add their own host functions. A build with no feature is the bridge with the REST host functions; it did not compile without warnings, and nothing in it could be constructed.
- `busbar-sf-metadata`: `ErrorKind` is `#[non_exhaustive]` and gains the variants above, so a match on it outside the crate needs a wildcard arm.
- `busbar-sf-metadata`: a typed deployment produces Metadata API XML. `TypedMetadataExt::deploy_typed` and `deploy_typed_batch` wrote JSON inside an XML root element, which Salesforce does not accept, placed files with a table of sixteen types and a fallback directory, and reported refusals as `ErrorKind::Other`. They are replaced by `MetadataClient::deploy_component` and `deploy_components` (see Added and Removed). A type that is not one XML file per component (one with content files such as `ApexClass`, a child type such as `CustomField`, a type whose files are in subdirectories of its directory such as `Report`, a folder type, or a type whose descriptor names no type of the registry) is now refused with `ErrorKind::UnsupportedComponent` instead of being written to a guessed path.
- `busbar-sf-auth`: `SfdxAuthUrl::parse` splits the credentials from the instance at the last `@`, so an email-shaped username no longer leaks into the instance, and it refuses an empty client id, refresh token or instance with `ErrorKind::InvalidInput`.
- `busbar-sf-auth`: `OAuthClient` and `JwtAuth` build their default client once and reuse it, shared by their clones, instead of building one per request; the token exchange's no-redirect client is built once separately.
- Constructors that build the default reqwest client exist only with the `reqwest` feature, which is on by default: `OAuthClient::new`, `WebFlowAuth::new`, `JwtAuth::new`, `JwtAuth::from_key_file`, `SalesforceCredentials::revoke_session` and `SalesforceCredentials::from_sfdx_auth_url` in `busbar-sf-auth`; `SalesforceRestClient::new` and `with_config`; `BulkApiClient::new` and `with_config`; `ToolingClient::new` and `with_config`; `MetadataClient::new` and `from_parts`. Without the feature use `with_http_client` (`busbar-sf-auth`) or `from_client` (the other crates).
- `busbar-sf-bulk`: with the `query-builder` feature off, the query-job internals that only it uses are no longer compiled.
- `busbar-sf-client`: a request refused by the `Authorize` layer returns `ErrorKind::RequestRefused`, which is not retryable and has the `AuthorizeError` as its `source()`; it was a retried `ErrorKind::Connection`. Any other error from a caller-supplied service is still `ErrorKind::Connection`.
- `busbar-sf-client`: `ErrorKind` is `#[non_exhaustive]`, and gains the `RequestRefused` variant.
- `busbar-sf-client`: `Authorize` removes the `Placement` from a request's extensions once it applies the credential, and `AuthorizeError` gains `PlacementNotApplied`.
- `busbar-sf-client`: `Placement::SoapSessionHeader` is `Placement::SoapSessionHeader(SoapApi)`, and the `SessionHeader` it writes is in the namespace of that `SoapApi` (Metadata, Apex, Partner, Enterprise or Tooling), so a request to any of those SOAP APIs can be authorized; it was always the Metadata API namespace. A body whose `Envelope` already has a `Header` child in the SOAP envelope namespace is refused with the new `AuthorizeError::SoapHeaderPresent` instead of receiving a second header.
- `busbar-sf-client`: `ReqwestService` refuses, before any network I/O, a request that still carries a `Placement`, with `AuthorizeError::PlacementNotApplied`, which `SfHttpClient` returns as the non-retryable `ErrorKind::RequestRefused`; such a request was sent with no credential. Its `tower::Service::Error` is `BoxError` instead of `reqwest::Error`.
- `busbar-sf-auth`: `OAuthClient::revoke_access` on a client made with `OAuthClient::new` returns `ErrorKind::Config` and sends nothing; it sent a revocation with an empty body.
- `busbar-sf-client`: the API version is `68.0`. `DEFAULT_API_VERSION` is renamed `API_VERSION`, since it is the only version a client sends to and no longer a default, and `busbar-sf-metadata::API_VERSION` re-exports it in place of `busbar-sf-metadata::DEFAULT_API_VERSION`.
- Every client sends to `busbar_sf_client::API_VERSION` and cannot be pointed at another version, because the request and reply types describe that version only (see Removed). `api_version()` on `SalesforceClient`, `SalesforceRestClient`, `BulkApiClient`, `ToolingClient` and `MetadataClient` returns that constant as a `&'static str`.
- `busbar-sf-auth`: `SalesforceCredentials::new(instance_url, access_token, api_version)` is `SalesforceCredentials::new(instance_url, access_token)`, and `TokenResponse::to_credentials(&self, api_version)` is `TokenResponse::to_credentials(&self)`. `SalesforceCredentials::api_version` is an inherent method that returns `busbar_sf_client::API_VERSION`, and the URLs the credentials build name that version.
- `busbar-sf-auth`: `SalesforceCredentials::from_env` no longer reads `SF_API_VERSION` or `SALESFORCE_API_VERSION`, and `SalesforceCredentials::from_sfdx_alias` no longer takes the `apiVersion` the `sf` CLI reports.
- `busbar-sf-client`: `Response::into_inner` returns an `HttpResponse`.
- `busbar-sf-client`: `RequestMethod` converts to `http::Method` with `From`.
- `busbar-sf-client`: the reqwest transport follows no redirect to another origin.
- `busbar-sf-auth`: a token reply that holds an `access_token` is read member by member in the refresh, web server and JWT bearer flows; an optional member of another type is read as absent.
- `busbar-sf-auth`: an `access_token` or `instance_url` that is empty or only white space is an error in the refresh, web server and JWT bearer flows, and an empty `access_token` is an error in the token exchange.
- `busbar-sf-auth`: no flow sends a request the caller did not ask for. When a successful token reply holds an access token but no usable `instance_url`, `OAuthClient::refresh_token`, `WebFlowAuth::exchange_code` and `JwtAuth::authenticate` send no revocation and return the `ErrorKind::Json` error with an `IncompleteTokenReply` as its source, which holds that live token for the caller to use or to revoke with `OAuthClient::revoke_token`.
- `busbar-sf-auth`: `OAuthClient::exchange_token` returns the same `IncompleteTokenReply` error when a successful reply's `instance_url` is present and is not a string or `null`; it returned the token with `ReplyInstanceUrl::NotText`. `TokenExchangeResponse::instance_url` is an `Option<String>`, and `ReplyInstanceUrl` describes `IncompleteTokenReply::instance_url`.
- `busbar-sf-auth`: `OAuthClient::exchange_token(&SubjectToken, &ClientId, &HandlerName, &str)` is `OAuthClient::exchange_token(&TokenExchangeRequest, &str)`. The subject token type is the caller's (it was always `jwt`), `token_handler` is optional and sent only when set (it was required), and `scope`, `client_secret`, `actor_token` with `actor_token_type`, `requested_token_type`, `audience` and `resource` are sent when set.
- `busbar-sf-auth`: `TokenExchangeResponse` keeps the reply's `token_type`, `issued_token_type`, `refresh_token`, `scope`, `id`, `issued_at`, `expires_in` and `signature` when present; it kept only `access_token` and `instance_url`. Its `Debug` redacts `refresh_token` and `signature`.
- `busbar-sf-auth`: the error for a refused token request has no source and holds no part of the reply other than an `error` code of the shape `[a-z0-9_]{1,64}` and the `error_description` text; any other code is `unrecognized_error`.
- `busbar-sf-auth`: `JwtAuth::with_expiration` takes a `jiff::SignedDuration` instead of a `chrono::Duration`, and the `chrono` dependency, which RUSTSEC-2026-0543 reports unmaintained, is replaced by `jiff`; the token file's `stored_at` text is unchanged.
- `busbar-sf-bulk`, `busbar-sf-client` and `busbar-sf-rest`: the unused `chrono` dependency is removed; no public item changes.
- `busbar-sf-metadata`: `MetadataClient::from_parts` returns a `Result`, and the client sends through `busbar-sf-client`.
- `busbar-sf-metadata`: the `quick-xml` dependency is 0.42.0, which fixes RUSTSEC-2026-0194 and RUSTSEC-2026-0195.
- The minimum supported Rust version is 1.94 for every workspace crate, up from 1.88, because `busbar-sf-types` 0.0.2 requires it.
- `busbar-sf-rest`: `KnowledgeSettings::languages` is a `Vec<KnowledgeLanguage>` (`active`, `assignee_id`, `name`); it was a `Vec<serde_json::Value>`. A member the org always sends is no longer optional or defaulted: `KnowledgeArticlesResponse::current_page_url` is a `String` and `page_number` a `u32`; `KnowledgeArticle::title`, `url_name` and `url` are `String`. `KnowledgeArticle` gains `category_groups`, `last_published_date`, `next_review_date`, `up_vote_count`, `down_vote_count`, `view_count` and `view_score`.
- `busbar-sf-rest`: `knowledge_articles` takes the language as its first argument and sends it as the `Accept-Language` header, which the org requires. `data_category_groups(top_categories_only: bool)` replaces `data_category_groups(sobject)` and always sends `sObjectName=KnowledgeArticleVersion` with `topCategoriesOnly`. `DataCategoryGroup` has `id`, a `String` `object_usage` and `top_categories: Vec<DataCategory>`, replacing `top_categories_url`. `DataCategory` has an `id`, a `String` `url`, and `child_categories: Option<Vec<DataCategory>>`, which is `None` when the reply lists only top categories; it derives `PartialEq` and `Eq`.
- `busbar-sf-wasm-types`, `busbar-sf-bridge` and `busbar-sf-guest-sdk`: the Knowledge request types, host functions and guest functions follow the REST client. `KnowledgeArticlesRequest` has `language`, `DataCategoryGroupsRequest` has `top_categories_only` in place of `sobject`, and `DataCategoriesRequest` (host function `sf_data_categories`, `host_fn_names::DATA_CATEGORIES`) is `DataCategoryRequest` with `group` and `category` (host function `sf_data_category`, `host_fn_names::DATA_CATEGORY`). Guest functions: `knowledge_articles(language, query, channel)`, `data_category_groups(top_categories_only)` and `data_category(group, category)` replace `data_categories`.
- `busbar-sf-wasm-types` and `busbar-sf-rest`: `Debug` of `SetUserPasswordRequest`, `SetPasswordRequest` and `SetPasswordResponse` prints `[REDACTED]` in place of the password.
- The scratch org definition `config/project-scratch-def.json` enables Knowledge (`knowledgeSettings.enableKnowledge`), which the Knowledge endpoints need to answer. The `setup-scratch-org` binary creates the invocable Apex class `BusbarIntTestEcho` through the Tooling API, makes the running user a Knowledge user, and publishes the Knowledge article the live REST tests read, each unless it exists already.
- The live tests: the REST tests require the Knowledge article, data category, invocable Apex action and settings that the setup binary supplies and assert what the org returns for them. The Metadata tests check each delete and rename against the org: `rename_metadata` is tested on a `RemoteSiteSetting`, since the org reports success for a `CustomLabel` rename and leaves the label under its old name. The `busbar-sf-bridge` live tests fail, where they returned early and passed, when the test WASM plugin is not built. The integration tests no longer print any part of an `SF_AUTH_URL` that is not a `force://` URL.

### Removed

- `busbar-sf-client`: `ReqwestService::from_client`, which kept the caller's own redirect policy; `ReqwestService::from_builder` replaces it.
- `busbar-sf-client`: `SalesforceClient::access_token`, `RequestBuilder::bearer_auth` and `RequestMethod::to_reqwest`.
- `busbar-sf-metadata`: `MetadataClient::with_http_client` and `From<reqwest::Error>` for `Error`.
- `with_api_version` on `SalesforceClient`, `SalesforceRestClient`, `BulkApiClient`, `ToolingClient`, `MetadataClient` and `SalesforceCredentials`, and the `api_version` method of the `Credentials` trait. The version written in a package manifest (`Package::version`, `ComponentArchive::new`, `MetadataRetrieveRequest::api_version`) is still the caller's.
- `busbar-sf-metadata`: the `TypedMetadataExt` trait and its methods `deploy_typed` and `deploy_typed_batch` (`typed` feature). Use the inherent methods `MetadataClient::deploy_component` and `deploy_components`, which take the generated `&DeployOptions` and return the `AsyncResult` in place of its id.
- `busbar-sf-metadata`: the hand-written types `PackageManifest`, `PackageTypeMembers`, `RetrieveOptions`, `MetadataComponent`, `MetadataType` (the struct), `ComponentFailure`, `ComponentSuccess`, `TestFailure`, `MetadataError` and `ReadResult`, and the hand-written `DeployOptions`, `DeployResult`, `DeployStatus`, `CancelDeployResult`, `RetrieveResult`, `RetrieveStatus`, `RetrieveMessage`, `FileProperties`, `DescribeMetadataResult`, `DescribeValueTypeResult`, `ValueTypeField`, `PicklistEntry`, `SaveResult`, `UpsertResult`, `DeleteResult` and `TestLevel`, whose names are now the generated types of `busbar-sf-types`. `MetadataType` at the crate root is the component trait of `busbar-sf-types`, which the alias `TypedMetadata` named.
- `busbar-sf-metadata`: `ErrorKind::Deploy`, `Retrieve`, `InvalidResponse` and `Other`, which nothing returns.
- `busbar-sf-metadata`: the `serde_json` dependency.
- `busbar-sf-rest`: `data_categories` and `DataCategoriesResponse`; `data_category` returns one category of a group.

### Fixed

- `busbar-sf-client`: an org's error message of more than 500 bytes is truncated between characters; it caused a panic when byte 500 was inside one.
- `busbar-sf-metadata`: `describe_value_type` reads a field of a nested type with its own name and type and with its nested fields; the name and type were those of its first nested field, and the nested fields were lost.
- `busbar-sf-metadata`: `retrieve_unpackaged` writes the manifest's version as the `apiVersion` of the retrieve request, so the org returns the metadata as it is at that version.
- `busbar-sf-metadata`: a deploy whose `DeployOptions` hold no test level writes no `testLevel` element, which leaves test execution to the service's default.
- `busbar-sf-metadata`: `check_deploy_status` with details reads the deployment's own `id` and `success`; they were those of the first component.
- `busbar-sf-metadata`: text of a reply is unescaped, so `&lt;` in a test failure's message is read as `<`.
- `busbar-sf-metadata`: `deploy_recent_validation` sends the element `validationID` the API declares; it sent `validationId`.
- `busbar-sf-metadata`: `read_metadata` returns every component of the reply; it returned one JSON value for the whole reply, with the `fullName` and `label` of the first component and the reply's text.

## [0.0.3] - 2026-02-01

### Architecture

- **Modular client architecture**: Split monolithic `client.rs` files into per-feature modules
  - `sf-rest`: 1 file (970 lines) → 21 module files
  - `sf-tooling`: 1 file (974 lines) → 14 module files
  - `sf-metadata`: 1 file (1,387 lines) → 7 module files
- No public API changes — all `lib.rs` re-exports remain identical
- **166 public async methods** across 5 crates (up from ~40 in 0.0.2)
- **547 tests**: 411 unit tests + 136 integration tests (every endpoint tested against live Salesforce org)

### Added — REST API (`busbar-sf-rest`)

**Quick Actions** — `quick_actions.rs`
- `list_global_quick_actions()`, `describe_global_quick_action()`
- `list_quick_actions()`, `describe_quick_action()`, `invoke_quick_action()`

**List Views** — `list_views.rs`
- `list_views()`, `get_list_view()`, `describe_list_view()`, `execute_list_view()`

**Process Rules & Approvals** — `process.rs`
- `list_process_rules()`, `list_process_rules_for_sobject()`, `trigger_process_rules()`
- `list_pending_approvals()`, `submit_approval()`

**Invocable Actions** — `invocable_actions.rs`
- `list_standard_actions()`, `list_custom_action_types()`, `list_custom_actions()`
- `describe_standard_action()`, `describe_custom_action()`
- `invoke_standard_action()`, `invoke_custom_action()`

**Composite Graph** — `composite.rs`
- `composite_graph()` for multi-level dependent operations

**Parameterized Search** — `search.rs`
- `parameterized_search()`, `search_suggestions()`, `search_scope_order()`, `search_result_layouts()`

**Consent API** — `consent.rs`
- `read_consent()`, `write_consent()`, `read_multi_consent()`

**Knowledge Management** — `knowledge.rs`
- `knowledge_settings()`, `knowledge_articles()`, `data_category_groups()`, `data_categories()`

**Scheduler** — `scheduler.rs`
- `appointment_candidates()`, `appointment_slots()`

**User Password** — `user_password.rs`
- `get_user_password_status()`, `set_user_password()`, `reset_user_password()`

**Embedded Service** — `embedded_service.rs`
- `get_embedded_service_config()`

**Tabs, Theme & App Menu** — `standalone.rs`
- `tabs()`, `theme()`, `app_menu()`, `compact_layouts()`
- `recent_items()`, `relevant_items()`

**Platform Events & Lightning Metrics** — `standalone.rs`
- `platform_event_schema()`, `lightning_toggle_metrics()`, `lightning_usage()`

**SObject Sync** — `sync.rs`
- `get_deleted()`, `get_updated()`

**Binary Content** — `binary.rs`
- `get_blob()`, `get_rich_text_image()`, `get_relationship()`, `get_sobject_basic_info()`

**Layout Enhancements** — `layout.rs`
- `describe_named_layout()`, `describe_approval_layouts()`, `describe_global_publisher_layouts()`

### Added — Tooling API (`busbar-sf-tooling`)

**CRUD & Discovery** — `sobject.rs`, `describe.rs`
- `get()`, `create()`, `update()`, `delete()`
- `describe_global()`, `describe_sobject()`, `basic_info()`, `resources()`

**Test Execution** — `test_execution.rs`
- `run_tests_async()`, `run_tests_sync()`, `discover_tests()`, `run_tests()`

**Code Intelligence** — `code_intelligence.rs`
- `completions_apex()`, `completions_visualforce()`

**SObject Collections** — `collections.rs`
- `get_multiple()`, `create_multiple()`, `update_multiple()`, `delete_multiple()`

**Composite API** — `composite.rs`
- `composite()`, `composite_batch()`, `composite_tree()`

**MetadataComponentDependency** — `dependencies.rs`
- `get_metadata_component_dependencies()` — via Tooling API SOQL (feature-gated: `dependencies`)

### Added — Metadata API (`busbar-sf-metadata`)

**CRUD Sync Operations** — `crud_sync.rs`
- `create_metadata()`, `read_metadata()`, `update_metadata()`
- `upsert_metadata()`, `delete_metadata()`, `rename_metadata()`

**Deployment Enhancements** — `deploy.rs`
- `cancel_deploy()`, `deploy_recent_validation()`

**SOAP Describe** — `describe.rs`
- `describe_value_type()` — full ValueTypeDescribe with field-level metadata

### Added — Bulk API 2.0 (`busbar-sf-bulk`)

**Parallel Query Results** — `client.rs`
- `get_parallel_query_results()`, `get_all_query_results_parallel()`
- Fetches query result locators in parallel for large datasets

### Fixed

- Upsert now handles HTTP 200 (newer Salesforce API versions) in addition to 201/204
- Per-SObject process rules endpoint deserialization (array response, not map)
- External ID field excluded from upsert request body (URL path only)
- `InvocableActionResult.errors` handles `null` from Salesforce API
- `RunTestsSyncResult` tolerates missing fields across API versions
- OAuth token revocation tests handle parallel test interference
- Codecov coverage reports include all workspace crates (`--workspace`)
- CI job summaries show real coverage data across all crates
- Setup binary (`src/bin/`) excluded from patch coverage calculations

### Testing

- **411 unit tests** — wiremock-based HTTP tests for every client method, deserialization edge cases (null arrays, missing fields, dotted action names)
- **136 integration tests** — live Salesforce org tests covering every endpoint, no `#[ignore]`, no silent error swallowing
- **100% patch coverage** on all changed code (target: 80%)
- Scratch org setup binary (`src/bin/setup_scratch_org.rs`) for reproducible integration test environments

## [0.0.2]

### Added
- Reconfigured release workflows and information for better publishing on crates.io and docs.rs
- Comprehensive code review documentation (CODE_REVIEW.md)
- Security policy and best practices (SECURITY.md)
- Example programs demonstrating API usage:
  - `basic_auth.rs` - Authentication methods (OAuth, JWT, SFDX, environment)
  - `rest_crud.rs` - REST API CRUD operations
  - `queries.rs` - SOQL queries with security best practices
  - `error_handling.rs` - Error handling patterns and retry logic
  - `bulk_operations.rs` - Bulk API 2.0 operations
- This CHANGELOG file

## [0.0.1] - 2026-01-27

### Added
- **Core Infrastructure** (`busbar-sf-client`)
  - HTTP client with automatic retry logic
  - Exponential backoff for transient errors
  - Rate limit detection and handling
  - Comprehensive error types with context
  - Security utilities for injection prevention:
    - SOQL injection prevention (escape_string, escape_like, field validation)
    - URL parameter encoding
    - XML escaping for Metadata API
    - Salesforce ID validation
  - Request/response tracing with sensitive data redaction

- **Authentication** (`busbar-sf-auth`)
  - OAuth 2.0 Web Server Flow
  - OAuth 2.0 JWT Bearer Flow for server-to-server
  - OAuth token refresh
  - OAuth token validation and revocation
  - Salesforce CLI (SFDX) integration
  - Environment variable configuration
  - Secure credential storage with file permissions
  - Automatic credential redaction in logs/debug output

- **REST API** (`busbar-sf-rest`)
  - CRUD operations (Create, Read, Update, Delete, Upsert)
  - SOQL query execution with automatic pagination
  - SOSL search
  - Describe operations (global and per-SObject)
  - Composite API for batching requests
  - SObject Collections (bulk operations up to 200 records)
  - API limits checking
  - API version discovery

- **Bulk API 2.0** (`busbar-sf-bulk`)
  - Ingest jobs (Insert, Update, Upsert, Delete, HardDelete)
  - Query jobs for large data extraction
  - CSV data upload and download
  - Job monitoring with configurable polling
  - Automatic job completion waiting
  - Success/failure/unprocessed results retrieval
  - High-level convenience methods

- **Metadata API** (`busbar-sf-metadata`)
  - Metadata describe operations
  - Metadata list operations
  - Deploy operations
  - Retrieve operations
  - SOAP envelope handling
  - ZIP file processing for metadata packages

- **Tooling API** (`busbar-sf-tooling`)
  - Apex execution (anonymous and named)
  - Debug log management
  - Code coverage operations
  - Query execution on tooling objects

### Security
- All sensitive credentials automatically redacted in Debug output
- Tracing/logging excludes authentication parameters
- SOQL injection prevention utilities with comprehensive tests
- URL parameter encoding to prevent path traversal
- XML escaping for SOAP APIs
- Salesforce ID format validation
- Field name validation
- Secure token storage with restrictive file permissions (Unix: 0o600)
- POST with body for token operations (not GET with query params)

### Documentation
- Comprehensive README with examples
- API documentation for all public types and methods
- Security best practices guide
- Contribution guidelines
- Dual licensing (MIT / Apache 2.0)

### Dependencies
- `tokio` 1.40 - Async runtime
- `reqwest` 0.13 - HTTP client with rustls
- `serde` 1.0 - Serialization framework
- `serde_json` 1.0 - JSON handling
- `tracing` 0.1 - Structured logging
- `thiserror` 2.0 - Error handling
- `chrono` 0.4 - Date/time handling
- `jsonwebtoken` 9.3 - JWT creation
- `quick-xml` 0.36 - XML parsing for SOAP
- `csv` 1.3 - CSV handling for Bulk API

[Unreleased]: https://github.com/composable-delivery/busbar-sf-api/compare/v0.0.3...HEAD
[0.0.3]: https://github.com/composable-delivery/busbar-sf-api/compare/v0.0.2...v0.0.3
[0.0.2]: https://github.com/composable-delivery/busbar-sf-api/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/composable-delivery/busbar-sf-api/releases/tag/v0.0.1

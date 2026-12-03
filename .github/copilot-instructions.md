# Agent Instructions for busbar-sf-api

## Project Overview

busbar-sf-api is a suite of Rust crates implementing typed clients for Salesforce APIs.
It provides a low-level, generic framework for building orchestrations against Salesforce
REST, Bulk 2.0, Metadata (SOAP), and Tooling APIs.

This is a **low-level API client library only**. No orchestration, no examples directory,
no wrapper scripts. Documentation belongs in rustdoc (`///` comments) and on docs.rs.

## Workspace Structure

```
crates/
  sf-client/      Core HTTP client: retry, compression, rate limiting, conditional requests
  sf-auth/        Authentication: OAuth 2.0 Web Flow, JWT Bearer, Refresh Token, SFDX CLI
  sf-rest/        REST API: SObject CRUD, Query, Search, Composite, Collections, Describe
  sf-bulk/        Bulk API 2.0: Ingest jobs, Query jobs, CSV upload/download
  sf-metadata/    Metadata API: Deploy, Retrieve, List/Describe metadata (SOAP/XML)
  sf-tooling/     Tooling API: Execute Apex, Debug Logs, Code Coverage, Tooling Query
  sf-wasm-types/  Shared ABI types for the WASM bridge (compiles to native + wasm32)
  sf-bridge/      Extism host bridge: runs WASM plugins with access to Salesforce APIs
  sf-guest-sdk/   Extism guest SDK: ergonomic Rust wrappers for WASM plugin authors
tests/
  integration/    Real-org integration tests (one file per API module)
examples/
  wasm-guest-plugin/  Example WASM guest plugin demonstrating the guest SDK
```

## Enforcement Rules

These rules are non-negotiable. CI will fail if any are violated.

1. **No examples/ directory.** Documentation goes in rustdoc. Remove any `examples/` files.
2. **No standalone documentation files.** Do not create `*.md` files for CI fixes, test
   architecture, coverage reports, job summary formats, or other operational notes.
   The only allowed markdown files are: `README.md`, `CHANGELOG.md`, `CONTRIBUTING.md`,
   `SECURITY.md`, and `.github/copilot-instructions.md`.
3. **No shell scripts.** Do not create `*.sh` verification scripts or build helpers.
4. **`cargo fmt --all --check` must pass.** Always run `cargo fmt` before committing.
5. **`cargo clippy --workspace --all-targets --all-features -- -D warnings` must pass.**
6. **All unit tests must pass:** `cargo test --workspace --lib`
7. **All integration tests must pass against a real org:**
   `SF_AUTH_URL=... cargo test --test integration`
8. **Every public client method must have an integration test** in `tests/integration/`.
9. **Coverage must not decrease.** Codecov enforces this on every PR.

## Code Patterns

### Adding a new REST/Tooling endpoint

1. Add the method to the client struct in `crates/sf-{crate}/src/client.rs`
2. Follow existing method patterns:
   ```rust
   pub async fn new_endpoint(&self, param: &str) -> Result<ResponseType> {
       let url = self.client.rest_url(&format!("path/{}", param));
       self.client.get_json(&url).await.map_err(Into::into)
   }
   ```
3. Define request/response types with `#[derive(Debug, Clone, Serialize, Deserialize)]`
4. Place types in `client.rs` or a dedicated module (e.g., `composite.rs`)
5. Re-export public types from `lib.rs`
6. Add a unit test with mocked HTTP in the same file's `#[cfg(test)]` module
7. Add an integration test in `tests/integration/{module}.rs`

### SObject Collections responses

The Salesforce SObject Collections GET endpoint returns a JSON array that may contain
`null` entries for records that could not be retrieved. Always deserialize as
`Vec<Option<T>>` and filter out `None` values:

```rust
let results: Vec<Option<T>> = self.client.get_json(&url).await?;
Ok(results.into_iter().flatten().collect())
```

### Adding a new Metadata SOAP operation

1. Add a private serde struct for the content of the operation's element to `crates/sf-metadata/src/operations.rs`, and implement `Operation` for it: `NAME` is the element's name and `Reply` is `Single<T>` or `Each<T>` of the generated `busbar_sf_types::metadata::metadata_api` type the reply holds
2. Add the method to `MetadataClient` in the module of `crates/sf-metadata/src/client/` it belongs to; it calls `self.call(&operation)` and returns the generated type
3. Never write or search XML as text: requests are serialized and replies deserialized by `quick-xml`'s serde support
4. Add a reply recorded from an org to `crates/sf-metadata/tests/fixtures/replies/` and a test that asserts specific values of it

## Security Requirements

- **SOQL Injection Prevention**: Always use `QueryBuilder` or `soql::escape_string()`
- **XML Escaping**: Use `xml::escape()` for values inserted into SOAP envelopes
- **ID Validation**: Use `url::is_valid_salesforce_id()` before interpolating IDs into URLs
- **URL Encoding**: Use `url::encode_param()` for query parameters
- **Credential Redaction**: Never log or expose access tokens

## Testing Requirements

### Unit Tests (No SF_AUTH_URL Required)

- Unit tests for all new public methods in `crates/sf-*/src/*.rs`
- Mock HTTP responses using wiremock
- Doc tests with `/// # Examples` blocks for public APIs
- **Unit tests MUST NOT require SF_AUTH_URL or a real Salesforce org**
- Run with: `cargo test --workspace --lib`

### Integration Tests (SF_AUTH_URL Required)

- Integration tests go in `tests/integration/` directory
- Organized by API module: `auth.rs`, `bulk.rs`, `metadata.rs`, `rest.rs`, `tooling.rs`
- **Integration tests MUST run against a real Salesforce org**
- **Integration tests MUST fail clearly** if SF_AUTH_URL is not set
- Run with: `SF_AUTH_URL=... cargo test --test integration`

### Integration Test Principles

1. **Use `common::get_credentials()`** which panics with a clear message if SF_AUTH_URL
   is not set or invalid. Never silently skip tests.

2. **Test behavior, not execution.** Every test must have meaningful assertions:
   - Assert on specific values, not just "didn't error"
   - Verify state changes (create -> verify -> delete -> verify deleted)
   - Test error conditions explicitly

3. **Clean up after yourself.** Always delete test data you create.

4. **Use descriptive test names:**
   - `test_composite_batch_executes_subrequests_independently`
   - `test_query_with_invalid_field_returns_error`

### Test Organization

```
crates/sf-*/src/
    *.rs            # Unit tests in #[cfg(test)] modules
tests/integration/
    common.rs       # Shared test helpers (get_credentials)
    auth.rs         # Authentication/OAuth tests
    bulk.rs         # Bulk API 2.0 tests
    metadata.rs     # Metadata API tests
    rest.rs         # REST API tests
    tooling.rs      # Tooling API tests
```

## CI Pipeline

The CI pipeline (`ci.yml`) runs these parallel jobs on every PR:

| Job | What it checks |
|-----|---------------|
| **fmt** | `cargo fmt --all --check` |
| **clippy** | `cargo clippy --workspace --all-targets --all-features -- -D warnings` |
| **test** | Unit tests + coverage via `cargo-llvm-cov`, uploaded to Codecov |
| **docs** | `cargo doc` with `-D warnings` |
| **msrv** | `cargo check` with Rust 1.88 |
| **integration** | Integration tests + coverage against real org (requires `scratch` environment) |

Coverage is uploaded to Codecov with separate flags for `unit-tests` and `integration-tests`.
The `codecov.yml` config enforces that coverage does not decrease on any PR.

## Style Guide

- Run `cargo fmt --workspace` before committing
- Run `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- Public APIs must have `///` doc comments
- Use `Result<T>` with the crate's error type (not `anyhow` or `Box<dyn Error>`)
- Follow Rust API Guidelines: https://rust-lang.github.io/api-guidelines/

## API Version

- Every client sends to one API version, `busbar_sf_client::API_VERSION` (`68.0`)
- No client, credential or environment variable can select another version: the request and reply types describe that version only
- The version written in a package manifest (`Package::version`, `ComponentArchive::new`) and the version a retrieve asks for metadata as (`RetrieveRequest::api_version`, the `api_version` of `MetadataClient::retrieve_packaged`) are the caller's data and are separate

## WASM Bridge Architecture

The bridge enables untrusted or declarative code to run in WASM sandboxes while
accessing Salesforce APIs. The host manages all credentials — WASM guests never
see access tokens.

### Three-crate design

1. **sf-wasm-types** — Pure serde types shared by host and guest. Compiles to
   both native and `wasm32-unknown-unknown`. Defines `BridgeResult<T>` (tagged
   `ok`/`err` enum) for all ABI boundary values.

2. **sf-bridge** (host) — Registers Extism host functions (`sf_query`,
   `sf_create`, etc.) that wrap the native `SalesforceRestClient`. Each host
   function callback deserializes a request from guest memory, calls the async
   Salesforce API via `Handle::block_on()`, and writes a `BridgeResult<T>` back.

3. **sf-guest-sdk** (guest) — Provides ergonomic Rust wrappers (`query()`,
   `create()`, `get()`, etc.) that call the host function imports and handle
   serialization. Plugin authors depend only on this crate and `extism-pdk`.

### Workspace membership

`sf-wasm-types` and `sf-bridge` are regular workspace members. `sf-guest-sdk`
and `examples/wasm-guest-plugin` are **excluded** from the workspace because
they target `wasm32-unknown-unknown` and depend on `extism-pdk` (guest), not
`extism` (host). They are built separately with:

```sh
rustup target add wasm32-unknown-unknown
cargo build --manifest-path crates/sf-guest-sdk/Cargo.toml --target wasm32-unknown-unknown
cargo build --manifest-path examples/wasm-guest-plugin/Cargo.toml --target wasm32-unknown-unknown
```

### Credential isolation

WASM guests **cannot**:
- Make raw HTTP calls (no network access in the sandbox)
- Read environment variables or filesystem
- Access the access token or refresh token

All Salesforce API calls go through host functions registered by `sf-bridge`.
The host authenticates using the existing `sf-auth` crate and injects the token
into requests. Guests only see the API response data.

### Concurrency model

`SfBridge::call()` uses `tokio::task::spawn_blocking()` to run each WASM
invocation on a blocking thread. Inside host function callbacks,
`Handle::block_on()` bridges back to the async runtime for Salesforce API calls.
The underlying `reqwest::Client` connection pool is shared across all concurrent
guest invocations.

### Adding a new host function

1. Add the request/response types to `sf-wasm-types/src/lib.rs`
2. Add the host function name constant to `host_fn_names` module
3. Add the async handler in `sf-bridge/src/host_functions.rs`
4. Register the host function in `sf-bridge/src/lib.rs` (`create_plugin()`)
5. Add the `extern "ExtismHost"` import in `sf-guest-sdk/src/lib.rs`
6. Add the ergonomic wrapper function in `sf-guest-sdk/src/lib.rs`
7. Add unit tests for any type conversion logic

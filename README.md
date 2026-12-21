# busbar-sf-api

[![Crates.io](https://img.shields.io/crates/v/busbar-sf-api.svg)](https://crates.io/crates/busbar-sf-api)
[![Documentation](https://docs.rs/busbar-sf-api/badge.svg)](https://docs.rs/busbar-sf-api)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)

A comprehensive Salesforce API client library for Rust, providing type-safe access to Salesforce APIs with built-in authentication, retry logic, and error handling.

This repository is undergoing rapid development and is not yet stable for production use. We're refactoring these API's out of other projects as reusable crates after realizing there is shockingly little coverage of Salesforce APIs in Rust, yet. More to come on that front. For now, if you're interested in providing feedback or even collaborating, let us know in [Discussions](<https://github.com/composable-delivery/busbar-sf-api>i>.

## Features

- **Authentication** - OAuth 2.0 flows, JWT Bearer, and credentials management
- **REST API** - CRUD operations, queries, composite requests, and collections
- **QueryBuilder** - Fluent API with automatic SOQL injection prevention (secure by default)
- **Bulk API 2.0** - Large-scale data operations with efficient processing
- **Tooling API** - Apex operations, debug logs, and code coverage
- **Metadata API** - Deploy and retrieve Salesforce metadata
- **Async/Await** - Built on Tokio for high-performance async operations
- **Retry Logic** - Automatic retries with exponential backoff
- **Security** - Sensitive data redaction in debug output and logging
- **Tracing** - Built-in tracing support for observability

## Crates

This workspace includes the following crates:

- **[busbar-sf-client](crates/sf-client)** - Core HTTP client infrastructure with retry, compression, and rate limiting
- **[busbar-sf-auth](crates/sf-auth)** - Authentication: OAuth 2.0 flows, JWT Bearer, credentials management
- **[busbar-sf-rest](crates/sf-rest)** - REST API: CRUD, Query, Describe, Composite, Collections
- **[busbar-sf-tooling](crates/sf-tooling)** - Tooling API: Apex operations, debug logs, code coverage
- **[busbar-sf-bulk](crates/sf-bulk)** - Bulk API 2.0: Large-scale data operations
- **[busbar-sf-metadata](crates/sf-metadata)** - Metadata API: Deploy and retrieve metadata

## Installation

Add this to your `Cargo.toml`:

```toml
[dependencies]
busbar-sf-api = "0.0.4"
tokio = { version = "1.40", features = ["full"] }
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
```

Or install individual crates as needed:

```toml
[dependencies]
busbar-sf-auth = "0.0.4"
busbar-sf-rest = "0.0.4"
```

### Transport and the `reqwest` feature

Every request the clients send goes through a [`tower`](https://docs.rs/tower) service over `http` request and response types with fully buffered bodies (`busbar_sf_client::HttpService`). By default that service is `ReqwestService`, built by the `reqwest` feature, which is on by default in `busbar-sf-api` and in each member crate and forwards to the member crates it enables.

To send through your own transport, turn the default features off and build the client over a service:

```toml
[dependencies]
busbar-sf-api = { version = "0.0.4", default-features = false, features = ["full"] }
```

- `SfHttpClient::with_service` and `SalesforceClient::with_http_client` build a client over a caller-supplied service. `OAuthClient::with_http_client`, `WebFlowAuth::with_http_client` and `JwtAuth::with_http_client` do the same for authentication.
- A request states where its credential goes (`RequestBuilder::credential` with `Placement`). The credential is written by `Authorize`, a layer that must sit between the client and the service that sends the request, as in `SfHttpClient::with_service(Authorize::new(inner, token, instance_url)?, config)`. A service that reaches the network must refuse a request that still carries a `Placement`; `ReqwestService` does.
- A response body longer than `ClientConfig::max_response_bytes` (256 MiB by default) is refused with `ErrorKind::ResponseTooLarge`.
- `ReqwestService` follows no redirect to another origin.

Without the `reqwest` feature, reqwest is not compiled and the caller supplies the service. See the [`busbar-sf-client` documentation](https://docs.rs/busbar-sf-client) for the types.

## Quick Start

### Safe Query Builder (Recommended)

The QueryBuilder provides a fluent API with automatic SOQL injection prevention:

```rust
use busbar_sf_auth::SalesforceCredentials;
use busbar_sf_rest::{QueryBuilder, SalesforceRestClient};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Account {
    #[serde(rename = "Id")]
    id: String,
    #[serde(rename = "Name")]
    name: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let creds = SalesforceCredentials::from_sfdx_alias("my-org").await?;
    let client = SalesforceRestClient::new(
        creds.instance_url(),
        creds.access_token(),
    )?;

    // User input is automatically escaped - safe by default!
    let user_input = "O'Brien's Company";
    
    let accounts: Vec<Account> = QueryBuilder::new("Account")?
        .select(&["Id", "Name", "Industry"])
        .where_eq("Name", user_input)?  // Automatically escaped!
        .limit(10)
        .execute(&client)
        .await?;

    for account in accounts {
        println!("{}: {}", account.id, account.name);
    }

    Ok(())
}
```

### Using Credentials from Salesforce CLI

```rust
use busbar_sf_auth::SalesforceCredentials;
use busbar_sf_rest::SalesforceRestClient;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Get credentials from SF CLI
    let creds = SalesforceCredentials::from_sfdx_alias("my-org").await?;

    // Create REST client
    let client = SalesforceRestClient::new(
        creds.instance_url(),
        creds.access_token(),
    )?;

    // Query accounts
    let accounts: Vec<serde_json::Value> = client
        .query_all("SELECT Id, Name FROM Account LIMIT 10")
        .await?;

    println!("Retrieved {} accounts", accounts.len());
    // Note: In production, be cautious about logging sensitive data
    // For debugging:
    // for account in &accounts {
    //     println!("Account: {}", account["Name"]);
    // }

    Ok(())
}
```

### OAuth 2.0 Authentication

```rust
use busbar_sf_auth::{OAuthConfig, OAuthFlow};
use std::env;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Load credentials from environment variables - NEVER hardcode credentials!
    let config = OAuthConfig {
        client_id: env::var("SF_CLIENT_ID")?,
        client_secret: env::var("SF_CLIENT_SECRET").ok(),
        redirect_uri: env::var("SF_REDIRECT_URI")
            .unwrap_or_else(|_| "http://localhost:8080/callback".to_string()),
        ..Default::default()
    };

    let flow = OAuthFlow::new(config);
    
    // Get authorization URL
    let auth_url = flow.authorization_url(&["api", "refresh_token"]);
    println!("Visit: {}", auth_url);

    // After user authorizes, exchange code for token
    let token = flow.exchange_code("authorization_code").await?;
    
    Ok(())
}
```

### Bulk API Operations

```rust
use busbar_sf_bulk::{BulkClient, BulkOperation};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
struct Account {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "Industry")]
    industry: Option<String>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let creds = SalesforceCredentials::from_sfdx_alias("my-org").await?;
    let client = BulkClient::new(
        creds.instance_url(),
        creds.access_token(),
    )?;

    // Create insert job
    let accounts = vec![
        Account { name: "Acme Corp".to_string(), industry: Some("Technology".to_string()) },
        Account { name: "Global Industries".to_string(), industry: Some("Manufacturing".to_string()) },
    ];

    let job_id = client
        .create_job("Account", BulkOperation::Insert)
        .await?;

    client.upload_job_data(&job_id, &accounts).await?;
    let results = client.wait_for_job(&job_id).await?;

    println!("Processed {} records", results.number_records_processed);
    
    Ok(())
}
```

### Metadata API

```rust
use busbar_sf_metadata::{MetadataClient, Package, PackageTypeMembers, API_VERSION};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let creds = SalesforceCredentials::from_sfdx_alias("my-org").await?;
    let client = MetadataClient::new(&creds)?;

    // Retrieve every Apex class and trigger
    let manifest = Package {
        types: ["ApexClass", "ApexTrigger"]
            .into_iter()
            .map(|name| PackageTypeMembers {
                members: vec!["*".to_string()],
                name: name.to_string(),
            })
            .collect(),
        version: API_VERSION.to_string(),
        ..Package::default()
    };
    let started = client.retrieve_unpackaged(&manifest).await?;

    // Check retrieve status
    let status = client.check_retrieve_status(&started.id, true).await?;

    if status.done {
        println!("Retrieve complete: {:?}", status.status);
    }

    Ok(())
}
```

## Examples

See the [examples](examples) directory for comprehensive examples:

- **[basic_auth.rs](examples/basic_auth.rs)** - Authentication methods (OAuth, JWT, SFDX, environment variables)
- **[rest_crud.rs](examples/rest_crud.rs)** - REST API CRUD operations
- **[queries.rs](examples/queries.rs)** - SOQL queries with security best practices
- **[error_handling.rs](examples/error_handling.rs)** - Error handling patterns and retry logic
- **[bulk_operations.rs](examples/bulk_operations.rs)** - Bulk API 2.0 insert, update, and query operations

Run any example with:


```bash
cargo run --example basic_auth
cargo run --example rest_crud
cargo run --example queries
```

## Security

This library is designed with security in mind. See [SECURITY.md](SECURITY.md) for full details.


**Key Security Features:**

- ✅ **QueryBuilder** - Fluent API with automatic SOQL injection prevention (RECOMMENDED)
- ✅ Automatic credential redaction in logs and debug output
- ✅ SOQL injection prevention utilities (escape_string, field validation)
- ✅ URL parameter encoding to prevent path traversal
- ✅ Secure token storage with restrictive file permissions
- ✅ Input validation for IDs, field names, and SObject names


**Security Best Practices:**

```rust
use busbar_sf_rest::QueryBuilder;

// RECOMMENDED - QueryBuilder is safe by default
let accounts: Vec<Account> = QueryBuilder::new("Account")?
    .select(&["Id", "Name"])
    .where_eq("Name", user_input)?  // Automatically escaped!
    .execute(&client)
    .await?;

// Alternative - Manual escaping (easy to forget!)
use busbar_sf_client::security::soql;
let safe_name = soql::escape_string(user_input);
let query = format!("SELECT Id FROM Account WHERE Name = '{}'", safe_name);
```

For security vulnerabilities, see our [Security Policy](SECURITY.md)

## Requirements

- Rust 1.94 or later
- Tokio runtime for async operations

## Documentation

- 📖 [API Documentation](https://docs.rs/busbar-sf-api) - Complete API reference
- 🔒 [Security Policy](SECURITY.md) - Security best practices and vulnerability reporting
- 📝 [Changelog](CHANGELOG.md) - Version history and release notes
- 🤝 [Contributing Guidelines](CONTRIBUTING.md) - How to contribute

## Contributing

We welcome contributions! Please see our [Contributing Guidelines](CONTRIBUTING.md) for details.

### Development

```bash
# Clone the repository
git clone https://github.com/composable-delivery/busbar-sf-api.git
cd busbar-sf-api

# Build all crates
cargo build --workspace

# Run tests
cargo test --workspace

# Run integration tests (requires SF_AUTH_URL or authenticated SF CLI)
# See CONTRIBUTING.md for details
SF_AUTH_URL="force://..." cargo test --test integration -- --nocapture

# Run linter
cargo clippy --workspace -- -D warnings

# Format code
cargo fmt --workspace
```

## Community

- 💬 [GitHub Discussions](https://github.com/composable-delivery/busbar-sf-api/discussions) - Ask questions, share ideas, and discuss the project
- 🐛 [Issue Tracker](https://github.com/composable-delivery/busbar-sf-api/issues) - Report bugs and request features
- 📖 [Documentation](https://docs.rs/busbar-sf-api) - API documentation

## License
<http://www.apache.org/licenses/LICENSE-2.0>
Licensed under either of:<http://opensource.org/licenses/MIT>

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

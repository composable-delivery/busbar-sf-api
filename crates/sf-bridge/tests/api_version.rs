//! The package manifest version the wasm request types default to is the clients' API version.

#![cfg(feature = "rest")]

use busbar_sf_wasm_types::MetadataRetrieveRequest;

#[test]
fn the_wasm_default_manifest_version_is_the_client_api_version() {
    let request: MetadataRetrieveRequest = serde_json::from_str("{}").unwrap();

    assert_eq!(request.api_version, busbar_sf_client::API_VERSION);
}

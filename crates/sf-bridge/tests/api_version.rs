//! The API version the wasm request types default to is the one the clients default to.

#![cfg(feature = "rest")]

use busbar_sf_wasm_types::MetadataRetrieveRequest;

#[test]
fn the_wasm_default_api_version_is_the_client_default() {
    let request: MetadataRetrieveRequest = serde_json::from_str("{}").unwrap();

    assert_eq!(request.api_version, busbar_sf_client::DEFAULT_API_VERSION);
}

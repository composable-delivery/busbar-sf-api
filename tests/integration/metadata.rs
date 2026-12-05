//! Metadata API integration tests using SF_AUTH_URL.

use super::common::get_credentials;
use busbar_sf_auth::Credentials;
use busbar_sf_metadata::{
    DeployOptions, DeployStatus, ListMetadataQuery, MetadataClient, API_VERSION,
};
use busbar_sf_types::metadata::custommetadata::CustomLabel;
use busbar_sf_types::metadata::integration::RemoteSiteSetting;
use std::io::Write;
use std::time::Duration;

/// The options of a deployment of a zip file whose files are at its root, which rolls back on
/// an error and is not stopped by a warning.
fn deploy_options() -> DeployOptions {
    DeployOptions {
        ignore_warnings: true,
        rollback_on_error: true,
        single_package: true,
        ..DeployOptions::default()
    }
}

/// A custom label named `name`, in English, whose text is `value`.
fn label(name: &str, value: &str) -> CustomLabel {
    CustomLabel {
        full_name: Some(name.to_string()),
        language: "en_US".to_string(),
        protected: false,
        short_description: name.to_string(),
        value: value.to_string(),
        ..CustomLabel::default()
    }
}

/// Deletes the custom labels named `names` with `deleteMetadata` and asserts that the org
/// deleted each one.
async fn delete_labels(client: &MetadataClient, names: &[&str]) {
    let results = client
        .delete_metadata("CustomLabel", names)
        .await
        .expect("delete_metadata should succeed");
    assert_eq!(results.len(), names.len());
    for result in &results {
        assert!(
            result.success,
            "delete of {} should succeed: {:?}",
            result.full_name, result.errors
        );
    }
}

/// Asserts that the org holds no custom label named `name`.
async fn assert_label_is_absent(client: &MetadataClient, name: &str) {
    let read: Vec<Option<CustomLabel>> = client
        .read_metadata(&[name])
        .await
        .expect("read_metadata should succeed");
    assert_eq!(read, [None], "the org should hold no label named {name}");
}

// ============================================================================
// Metadata API Tests
// ============================================================================

#[tokio::test]
async fn test_metadata_describe_types() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let result = client
        .describe_metadata()
        .await
        .expect("Describe metadata should succeed");

    assert!(
        !result.metadata_objects.is_empty(),
        "Should return metadata objects"
    );
}

#[tokio::test]
async fn test_metadata_list_types() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let types = client
        .list_metadata_types()
        .await
        .expect("List metadata types should succeed");

    assert!(!types.is_empty(), "Should return metadata type names");
    assert!(
        types
            .iter()
            .any(|t| t == "ApexClass" || t == "CustomObject"),
        "Should include ApexClass or CustomObject metadata types"
    );
}

#[tokio::test]
async fn test_metadata_list_custom_objects() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let custom_objects = ListMetadataQuery {
        r#type: "CustomObject".to_string(),
        ..ListMetadataQuery::default()
    };
    let result = client
        .list_metadata(&[custom_objects])
        .await
        .expect("List metadata should succeed");

    for component in &result {
        assert_eq!(component.r#type, "CustomObject");
        assert!(!component.full_name.is_empty());
    }
}

// ============================================================================
// Error Handling Tests
// ============================================================================

#[tokio::test]
async fn test_metadata_error_invalid_token() {
    let creds = get_credentials().await;
    let client = MetadataClient::from_parts(creds.instance_url(), "invalid-token")
        .expect("Failed to create Metadata client");

    let result = client.describe_metadata().await;

    assert!(result.is_err(), "Describe with invalid token should fail");
}

// ============================================================================
// PR #60: describeValueType Tests
// ============================================================================

#[tokio::test]
async fn test_metadata_describe_value_type() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let result = client
        .describe_value_type("{http://soap.sforce.com/2006/04/metadata}CustomObject")
        .await
        .expect("describeValueType should succeed");

    assert!(
        !result.value_type_fields.is_empty(),
        "Should return value type fields"
    );

    let has_full_name = result
        .value_type_fields
        .iter()
        .any(|f| f.name == "fullName");
    assert!(has_full_name, "Should have a fullName field");
}

// ============================================================================
// PR #57: cancelDeploy + deployRecentValidation Tests
// ============================================================================

/// Create a minimal deploy package zip for testing.
fn create_test_package() -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        zip.start_file("package.xml", options).unwrap();
        zip.write_all(
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<Package xmlns="http://soap.sforce.com/2006/04/metadata">
    <version>{API_VERSION}</version>
</Package>"#
            )
            .as_bytes(),
        )
        .unwrap();
        zip.finish().unwrap();
    }
    buf
}

#[tokio::test]
async fn test_metadata_cancel_deploy() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let package_zip = create_test_package();
    let async_id = client
        .deploy(&package_zip, &deploy_options())
        .await
        .expect("Deploy should succeed")
        .id;

    // Cancel may race with deploy finalization — both outcomes are valid.
    let cancel_result = client.cancel_deploy(&async_id).await;
    match &cancel_result {
        Ok(_) => {} // Successfully cancelled
        Err(e) => {
            let msg = e.to_string();
            // Deploy may have already reached finalizing/succeeded state
            assert!(
                msg.contains("INVALID_ID_FIELD") || msg.contains("finalizing"),
                "cancel_deploy error should be about finalizing race, got: {msg}"
            );
            return; // Deploy already completed, can't cancel — valid outcome
        }
    }

    // Poll to let SF finish cancelling
    tokio::time::sleep(Duration::from_secs(2)).await;

    let status = client
        .check_deploy_status(&async_id, false)
        .await
        .expect("check_deploy_status after cancel should succeed");

    assert!(
        status.status == DeployStatus::Canceled
            || status.status == DeployStatus::Canceling
            || status.status == DeployStatus::Succeeded
            || status.status == DeployStatus::Failed,
        "Status should be Canceled, Canceling, Succeeded, or Failed but was {:?}",
        status.status
    );
}

#[tokio::test]
async fn test_metadata_deploy_recent_validation() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let package_zip = create_test_package();
    let opts = DeployOptions {
        check_only: true,
        ..deploy_options()
    };

    let async_id = client
        .deploy(&package_zip, &opts)
        .await
        .expect("Validation deploy should succeed")
        .id;

    let result = client
        .poll_deploy_status(&async_id, Duration::from_secs(120), Duration::from_secs(3))
        .await
        .expect("Validation should complete");

    assert!(result.success, "Validation deploy should succeed");

    let quick_deploy_result = client.deploy_recent_validation(&async_id).await;
    // Quick-deploy may fail if the validation wasn't test-covered, that's OK.
    // We just verify the call round-trips without panicking.
    match quick_deploy_result {
        Ok(new_id) => {
            assert!(!new_id.is_empty(), "Should return a non-empty async ID");
        }
        Err(e) => {
            let msg = format!("{:?}", e);
            assert!(
                msg.contains("SoapFault") || msg.contains("INVALID"),
                "Error should be a SOAP fault or validation error, got: {}",
                msg
            );
        }
    }
}

#[tokio::test]
async fn test_metadata_cancel_deploy_invalid_id() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let result = client.cancel_deploy("0Af000000000000AAA").await;
    assert!(result.is_err(), "cancel_deploy with invalid ID should fail");
}

#[tokio::test]
async fn test_metadata_deploy_recent_validation_invalid_id() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let result = client.deploy_recent_validation("0Af000000000000AAA").await;
    assert!(
        result.is_err(),
        "deploy_recent_validation with invalid ID should fail"
    );
}

// ============================================================================
// PR #58: CRUD Sync Operations Tests
// ============================================================================

#[tokio::test]
async fn test_metadata_crud_custom_label_lifecycle() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let label_name = format!("BusbarTest_{}", jiff::Timestamp::now().as_millisecond());

    // Create
    let create_results = client
        .create_metadata(&[label(&label_name, "Initial value")])
        .await
        .expect("create_metadata should succeed");

    assert_eq!(create_results.len(), 1);
    assert!(
        create_results[0].success,
        "Create should succeed: {:?}",
        create_results[0].errors
    );

    // Read
    let read: Vec<Option<CustomLabel>> = client
        .read_metadata(&[&label_name])
        .await
        .expect("read_metadata should succeed");

    assert_eq!(read.len(), 1);
    let read_label = read[0].as_ref().expect("Should read back the label");
    assert_eq!(read_label.value, "Initial value");

    // Update
    let update_results = client
        .update_metadata(&[label(&label_name, "Updated value")])
        .await
        .expect("update_metadata should succeed");

    assert_eq!(update_results.len(), 1);
    assert!(
        update_results[0].success,
        "Update should succeed: {:?}",
        update_results[0].errors
    );

    // Delete
    delete_labels(&client, &[&label_name]).await;
    assert_label_is_absent(&client, &label_name).await;
}

#[tokio::test]
async fn test_metadata_destructive_change_deletes_a_custom_label() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let label_name = format!("BusbarDestr_{}", jiff::Timestamp::now().as_millisecond());

    let create_results = client
        .create_metadata(&[label(&label_name, "Deleted by a deployment")])
        .await
        .expect("create_metadata should succeed");
    assert_eq!(create_results.len(), 1);
    assert!(
        create_results[0].success,
        "Create should succeed: {:?}",
        create_results[0].errors
    );

    delete_custom_label_via_deploy(&client, &label_name).await;
    assert_label_is_absent(&client, &label_name).await;
}

/// Deletes the custom label named `label_name` with a deployment whose
/// `destructiveChangesPost.xml` names it.
async fn delete_custom_label_via_deploy(client: &MetadataClient, label_name: &str) {
    let mut buf = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        zip.start_file("package.xml", options).unwrap();
        zip.write_all(
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<Package xmlns="http://soap.sforce.com/2006/04/metadata">
    <version>{API_VERSION}</version>
</Package>"#
            )
            .as_bytes(),
        )
        .unwrap();

        zip.start_file("destructiveChangesPost.xml", options)
            .unwrap();
        zip.write_all(
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<Package xmlns="http://soap.sforce.com/2006/04/metadata">
    <types>
        <members>{label_name}</members>
        <name>CustomLabel</name>
    </types>
    <version>{API_VERSION}</version>
</Package>"#
            )
            .as_bytes(),
        )
        .unwrap();

        zip.finish().unwrap();
    }

    let opts = DeployOptions {
        purge_on_delete: true,
        ..deploy_options()
    };

    let result = client
        .deploy_and_wait(
            &buf,
            &opts,
            Duration::from_secs(120),
            Duration::from_secs(3),
        )
        .await
        .expect("destructive-change deploy should succeed");

    assert!(
        result.success,
        "CustomLabel delete via destructive change should succeed: {:?}",
        result.details.component_failures
    );
}

#[tokio::test]
async fn test_metadata_upsert_custom_label() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let label_name = format!("BusbarUpsert_{}", jiff::Timestamp::now().as_millisecond());

    // Upsert (create)
    let upsert_results = client
        .upsert_metadata(&[label(&label_name, "Upserted value")])
        .await
        .expect("upsert_metadata should succeed");

    assert_eq!(upsert_results.len(), 1);
    assert!(
        upsert_results[0].success,
        "Upsert should succeed: {:?}",
        upsert_results[0].errors
    );
    assert!(
        upsert_results[0].created,
        "Should be created on first upsert"
    );

    // Cleanup
    delete_labels(&client, &[&label_name]).await;
}

#[tokio::test]
async fn test_metadata_rename_remote_site_setting() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let ts = jiff::Timestamp::now().as_millisecond();
    let old_name = format!("BusbarRenOld_{}", ts);
    let new_name = format!("BusbarRenNew_{}", ts);

    // Create. The component is a remote site setting because the org renames one. For a
    // custom label the org answers `success` and leaves the label under its old name.
    let site = RemoteSiteSetting {
        full_name: Some(old_name.clone()),
        is_active: true,
        url: "https://rename.example.com".to_string(),
        ..RemoteSiteSetting::default()
    };
    let create_results = client
        .create_metadata(&[site])
        .await
        .expect("create should succeed");
    assert_eq!(create_results.len(), 1);
    assert!(
        create_results[0].success,
        "Create should succeed: {:?}",
        create_results[0].errors
    );

    // Rename
    let rename_result = client
        .rename_metadata("RemoteSiteSetting", &old_name, &new_name)
        .await
        .expect("rename_metadata should succeed");

    assert!(
        rename_result.success,
        "Rename should succeed: {:?}",
        rename_result.errors
    );

    // The org holds the component under the new name only.
    let read: Vec<Option<RemoteSiteSetting>> = client
        .read_metadata(&[&old_name, &new_name])
        .await
        .expect("read_metadata should succeed");
    let names: Vec<Option<&str>> = read
        .iter()
        .map(|site| site.as_ref().and_then(|site| site.full_name.as_deref()))
        .collect();
    assert_eq!(names, [None, Some(new_name.as_str())]);

    // Cleanup
    let delete_results = client
        .delete_metadata("RemoteSiteSetting", &[&new_name])
        .await
        .expect("delete_metadata should succeed");
    assert_eq!(delete_results.len(), 1);
    assert!(
        delete_results[0].success,
        "Delete should succeed: {:?}",
        delete_results[0].errors
    );
}

#[tokio::test]
async fn test_metadata_create_multiple_labels() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let ts = jiff::Timestamp::now().as_millisecond();
    let names: Vec<String> = (0..3)
        .map(|i| format!("BusbarMulti_{}_{}", ts, i))
        .collect();

    let labels: Vec<CustomLabel> = names
        .iter()
        .map(|name| label(name, &format!("Value for {}", name)))
        .collect();

    let create_results = client
        .create_metadata(&labels)
        .await
        .expect("create_metadata should succeed");

    assert_eq!(create_results.len(), 3);
    for result in &create_results {
        assert!(result.success, "Create should succeed: {:?}", result.errors);
    }

    // Cleanup
    let name_refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    delete_labels(&client, &name_refs).await;
}

#[tokio::test]
async fn test_metadata_crud_validation_max_limit() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let objects: Vec<CustomLabel> = (0..11)
        .map(|i| label(&format!("Obj{}", i), "value"))
        .collect();

    let result = client.create_metadata(&objects).await;
    assert!(result.is_err(), "Should reject more than 10 components");

    let names: Vec<&str> = (0..11).map(|_| "x").collect();
    let result = client.delete_metadata("CustomLabel", &names).await;
    assert!(result.is_err(), "Should reject more than 10 components");
}

#[tokio::test]
async fn test_metadata_read_nonexistent() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let result: Vec<Option<CustomLabel>> = client
        .read_metadata(&["NonExistentLabel_xyz_123"])
        .await
        .expect("read_metadata should not error for nonexistent");

    // The reply has one item for the name asked for, and none for a name the org does not hold.
    assert_eq!(result, [None]);
}

#[tokio::test]
async fn test_metadata_delete_nonexistent() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let result = client
        .delete_metadata("CustomLabel", &["NonExistentLabel_xyz_123"])
        .await
        .expect("delete_metadata should not panic");

    assert_eq!(result.len(), 1);
    assert!(
        !result[0].success,
        "the org should refuse to delete a label it does not hold"
    );
    assert!(
        !result[0].errors.is_empty(),
        "the refusal should say why: {:?}",
        result[0]
    );
}

#[tokio::test]
async fn test_metadata_create_with_xml_escaping() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let label_name = format!("BusbarEsc_{}", jiff::Timestamp::now().as_millisecond());

    let create_results = client
        .create_metadata(&[label(&label_name, "Value with <special> & \"characters\"")])
        .await
        .expect("create_metadata with special chars should succeed");

    assert_eq!(create_results.len(), 1);
    assert!(
        create_results[0].success,
        "Create with special chars should succeed: {:?}",
        create_results[0].errors
    );

    // Cleanup
    delete_labels(&client, &[&label_name]).await;
}

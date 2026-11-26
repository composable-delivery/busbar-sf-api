//! Typed Metadata API integration tests using SF_AUTH_URL.
//!
//! These tests require the `typed-metadata` feature to be enabled. Each deployment is a
//! validation (`checkOnly`), so the org checks the archive and the components and keeps
//! nothing.

use std::time::Duration;

use super::common::get_credentials;
use busbar_sf_metadata::typed_deploy::{DeployOptions, DeployResult, DeployStatus};
use busbar_sf_metadata::{ComponentArchive, ErrorKind, MetadataClient, UnsupportedComponent};
use busbar_sf_types::metadata::apex::ApexClass;
use busbar_sf_types::metadata::custommetadata::{CustomLabel, CustomLabels};
use busbar_sf_types::metadata::integration::RemoteSiteSetting;

/// How long a validation may take before the test gives up on it.
const VALIDATION_TIMEOUT: Duration = Duration::from_secs(300);

/// The pause between two reads of a validation's state.
const POLL_INTERVAL: Duration = Duration::from_secs(3);

fn validate_only() -> DeployOptions {
    DeployOptions {
        check_only: true,
        rollback_on_error: true,
        ..DeployOptions::default()
    }
}

fn labels() -> CustomLabels {
    CustomLabels {
        labels: vec![CustomLabel {
            full_name: Some("BusbarTypedDeployGreeting".to_string()),
            language: "en_US".to_string(),
            protected: false,
            short_description: "Busbar typed deploy greeting".to_string(),
            value: "Hello <world> & everyone".to_string(),
            ..CustomLabel::default()
        }],
        ..CustomLabels::default()
    }
}

fn site(name: &str) -> RemoteSiteSetting {
    RemoteSiteSetting {
        full_name: Some(name.to_string()),
        description: Some("Typed deploy test <site> & more".to_string()),
        is_active: true,
        url: "https://typed-deploy.example.com".to_string(),
        ..RemoteSiteSetting::default()
    }
}

/// Reads the state of the deployment `id` until it is done.
async fn finished(client: &MetadataClient, id: &str) -> DeployResult {
    let poll = async {
        loop {
            let result = client
                .deploy_status(id, true)
                .await
                .expect("the deployment's state is read");
            if result.done {
                return result;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    };
    tokio::time::timeout(VALIDATION_TIMEOUT, poll)
        .await
        .expect("the validation finishes in time")
}

/// The distinct file names of the components the deployment checked, sorted, without
/// `package.xml`. A labels file is reported once for itself and once for each label in it.
fn checked_files(result: &DeployResult) -> Vec<&str> {
    let mut files: Vec<&str> = result
        .details
        .component_successes
        .iter()
        .map(|message| message.file_name.as_str())
        .filter(|file| *file != "package.xml")
        .collect();
    files.sort_unstable();
    files.dedup();
    files
}

fn assert_succeeded(result: &DeployResult) {
    assert!(
        result.success && result.status == DeployStatus::Succeeded,
        "status {:?}, failures {:?}",
        result.status,
        result.details.component_failures
    );
    assert!(result.check_only, "the deployment was a validation");
    assert_eq!(result.number_component_errors, 0);
}

#[tokio::test]
async fn test_typed_deploy_validates_one_component() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let started = client
        .deploy_component(&labels(), &validate_only())
        .await
        .expect("the org accepts the deploy call");
    assert!(!started.id.is_empty(), "the deployment has an id");

    let result = finished(&client, &started.id).await;
    assert_succeeded(&result);
    assert_eq!(checked_files(&result), ["labels/CustomLabels.labels"]);
}

#[tokio::test]
async fn test_typed_deploy_validates_components_of_one_type() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");
    let sites = [
        site("BusbarTypedDeployAlpha"),
        site("BusbarTypedDeployBeta"),
    ];

    let started = client
        .deploy_components(&sites, &validate_only())
        .await
        .expect("the org accepts the deploy call");

    let result = finished(&client, &started.id).await;
    assert_succeeded(&result);
    assert_eq!(
        checked_files(&result),
        [
            "remoteSiteSettings/BusbarTypedDeployAlpha.remoteSite",
            "remoteSiteSettings/BusbarTypedDeployBeta.remoteSite",
        ]
    );
}

#[tokio::test]
async fn test_typed_deploy_validates_an_archive_of_two_types() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");
    let mut archive = ComponentArchive::new(client.api_version());
    archive
        .add(&labels())
        .expect("custom labels are one XML file")
        .add(&site("BusbarTypedDeployGamma"))
        .expect("a remote site setting is one XML file");

    let started = client
        .deploy_component_archive(&archive, &validate_only())
        .await
        .expect("the org accepts the deploy call");

    let result = finished(&client, &started.id).await;
    assert_succeeded(&result);
    assert_eq!(
        checked_files(&result),
        [
            "labels/CustomLabels.labels",
            "remoteSiteSettings/BusbarTypedDeployGamma.remoteSite",
        ]
    );
}

#[tokio::test]
async fn test_typed_deploy_refuses_before_sending() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let none: [RemoteSiteSetting; 0] = [];
    let error = client
        .deploy_components(&none, &validate_only())
        .await
        .expect_err("no components are not deployed");
    assert!(matches!(error.kind, ErrorKind::NoComponents), "{error:?}");

    let unnamed = RemoteSiteSetting {
        full_name: None,
        ..site("Unused")
    };
    let error = client
        .deploy_component(&unnamed, &validate_only())
        .await
        .expect_err("a component without a full name is not deployed");
    assert!(
        matches!(
            error.kind,
            ErrorKind::MissingFullName {
                metadata_type: "RemoteSiteSetting"
            }
        ),
        "{error:?}"
    );

    let class = ApexClass {
        full_name: Some("BusbarTypedDeployClass".to_string()),
        ..ApexClass::default()
    };
    let error = client
        .deploy_component(&class, &validate_only())
        .await
        .expect_err("an Apex class needs its body beside it");
    assert!(
        matches!(
            error.kind,
            ErrorKind::UnsupportedComponent {
                metadata_type: "ApexClass",
                reason: UnsupportedComponent::ContentFile,
            }
        ),
        "{error:?}"
    );
}

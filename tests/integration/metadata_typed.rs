//! Typed Metadata API integration tests using SF_AUTH_URL.
//!
//! These tests require the `typed-metadata` feature to be enabled. Each deployment is a
//! validation (`checkOnly`), so the org checks the archive and the components and keeps
//! nothing.

use std::time::Duration;

use super::common::get_credentials;
use busbar_sf_metadata::typed_deploy::{DeployOptions, DeployResult, DeployStatus};
use busbar_sf_metadata::{ComponentArchive, MetadataClient};
use busbar_sf_types::common::{
    Encoding, LayoutSectionStyle, UiBehavior, WebLinkAvailability, WebLinkDisplayType,
    WebLinkPosition, WebLinkType, WebLinkWindowType,
};
use busbar_sf_types::metadata::custommetadata::{CustomLabel, CustomLabels, CustomPageWebLink};
use busbar_sf_types::metadata::integration::RemoteSiteSetting;
use busbar_sf_types::metadata::layouts::{Layout, LayoutColumn, LayoutItem, LayoutSection};
use busbar_sf_types::metadata::objects::{
    CustomField, CustomObject, DeploymentStatus, FieldType, SharingModel,
};
use busbar_sf_types::settings::org_settings::PathAssistantSettings;
use tokio::sync::Mutex;

/// How long a validation may take before the test gives up on it.
const VALIDATION_TIMEOUT: Duration = Duration::from_secs(300);

/// The pause between two reads of a validation's state.
const POLL_INTERVAL: Duration = Duration::from_secs(3);

/// Held by a test from before it starts a validation until the validation is done.
///
/// The tests run concurrently and [`VALIDATION_TIMEOUT`] counts from the start of a
/// validation, so without it a validation that waits in the org's deployment queue behind
/// the others could run out of time.
static ONE_VALIDATION: Mutex<()> = Mutex::const_new(());

/// The custom object the tests validate.
const OBJECT: &str = "BusbarTypedDeploy__c";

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

/// A custom object with every element a new custom object needs, and one custom field.
fn object() -> CustomObject {
    CustomObject {
        full_name: Some(OBJECT.to_string()),
        label: Some("Busbar Typed Deploy".to_string()),
        plural_label: Some("Busbar Typed Deploys".to_string()),
        description: Some("Validated by the typed deploy tests <only> & never kept".to_string()),
        deployment_status: Some(DeploymentStatus::Deployed),
        sharing_model: Some(SharingModel::ReadWrite),
        name_field: Some(CustomField {
            label: Some("Busbar Typed Deploy Name".to_string()),
            r#type: Some(FieldType::Text),
            ..CustomField::default()
        }),
        fields: vec![CustomField {
            full_name: Some("Note__c".to_string()),
            label: Some("Note".to_string()),
            r#type: Some(FieldType::Text),
            length: Some(80),
            ..CustomField::default()
        }],
        ..CustomObject::default()
    }
}

/// A page layout of [`object`] named `name`, with the object's name field.
fn layout(name: &str) -> Layout {
    Layout {
        full_name: Some(format!("{OBJECT}-{name}")),
        layout_sections: vec![LayoutSection {
            edit_heading: Some(true),
            label: Some("Information".to_string()),
            layout_columns: vec![
                LayoutColumn {
                    layout_items: vec![LayoutItem {
                        behavior: Some(UiBehavior::Required),
                        field: Some("Name".to_string()),
                        ..LayoutItem::default()
                    }],
                    ..LayoutColumn::default()
                },
                LayoutColumn::default(),
            ],
            style: LayoutSectionStyle::TwoColumnsTopToBottom,
            ..LayoutSection::default()
        }],
        ..Layout::default()
    }
}

fn web_link() -> CustomPageWebLink {
    CustomPageWebLink {
        full_name: Some("BusbarTypedDeployLink".to_string()),
        availability: WebLinkAvailability::Online,
        display_type: WebLinkDisplayType::Link,
        encoding_key: Some(Encoding::UTF8),
        link_type: WebLinkType::Url,
        master_label: Some("Busbar Typed Deploy Link".to_string()),
        open_type: WebLinkWindowType::NewWindow,
        position: Some(WebLinkPosition::None),
        protected: false,
        url: Some("https://typed-deploy.example.com/?a=1&b=2".to_string()),
        ..CustomPageWebLink::default()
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

/// Validates `archive` in the org and returns the finished validation.
async fn validated(archive: &ComponentArchive) -> DeployResult {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");
    let _one_validation = ONE_VALIDATION.lock().await;
    let started = client
        .deploy_component_archive(archive, &validate_only())
        .await
        .expect("the org accepts the deploy call");
    finished(&client, &started.id).await
}

/// The distinct file names of the components the deployment checked, sorted, without
/// `package.xml`. A file is reported once for itself and once for each component in it, such
/// as each label of a labels file.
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
    let problems: Vec<(&str, Option<&str>)> = result
        .details
        .component_failures
        .iter()
        .map(|failure| (failure.file_name.as_str(), failure.problem.as_deref()))
        .collect();
    assert!(
        result.success && result.status == DeployStatus::Succeeded,
        "status {:?}, problems {problems:?}",
        result.status
    );
    assert!(result.check_only, "the deployment was a validation");
    assert_eq!(result.number_component_errors, 0);
}

#[tokio::test]
async fn test_typed_deploy_validates_one_component() {
    let creds = get_credentials().await;
    let client = MetadataClient::new(&creds).expect("Failed to create Metadata client");

    let _one_validation = ONE_VALIDATION.lock().await;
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

    let _one_validation = ONE_VALIDATION.lock().await;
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
    let mut archive = ComponentArchive::new(busbar_sf_metadata::DEFAULT_API_VERSION);
    archive
        .add(&labels())
        .expect("custom labels are one XML file")
        .add(&site("BusbarTypedDeployGamma"))
        .expect("a remote site setting is one XML file");

    let result = validated(&archive).await;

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
async fn test_typed_deploy_validates_a_fixed_name_component_that_states_its_name() {
    let named = CustomLabels {
        full_name: Some("CustomLabels".to_string()),
        ..labels()
    };
    let mut archive = ComponentArchive::new(busbar_sf_metadata::DEFAULT_API_VERSION);
    archive.add(&named).expect("the name is the type's");

    let result = validated(&archive).await;

    assert_succeeded(&result);
    assert_eq!(checked_files(&result), ["labels/CustomLabels.labels"]);
}

#[tokio::test]
async fn test_typed_deploy_validates_a_custom_object() {
    let mut archive = ComponentArchive::new(busbar_sf_metadata::DEFAULT_API_VERSION);
    archive
        .add(&object())
        .expect("a custom object is one XML file");

    let result = validated(&archive).await;

    assert_succeeded(&result);
    assert_eq!(
        checked_files(&result),
        ["objects/BusbarTypedDeploy__c.object"]
    );
}

#[tokio::test]
async fn test_typed_deploy_validates_a_layout_named_with_spaces_and_parentheses() {
    let mut archive = ComponentArchive::new(busbar_sf_metadata::DEFAULT_API_VERSION);
    archive
        .add(&object())
        .expect("a custom object is one XML file")
        .add(&layout("Busbar Typed (Test) Layout"))
        .expect("a layout is one XML file");

    let result = validated(&archive).await;

    assert_succeeded(&result);
    assert_eq!(
        checked_files(&result),
        [
            "layouts/BusbarTypedDeploy__c-Busbar Typed (Test) Layout.layout",
            "objects/BusbarTypedDeploy__c.object",
        ]
    );
}

/// A retrieved archive names the same layout with `%28` and `%29`. The org validates that
/// form of the name too, in the file name and the manifest alike, and reports the layout
/// under one of the two spellings of its name.
#[tokio::test]
async fn test_typed_deploy_validates_a_layout_named_as_a_retrieved_archive_names_it() {
    const LAYOUT_FILE: &str = "layouts/BusbarTypedDeploy__c-Busbar Typed %28Test%29 Layout.layout";
    let mut archive = ComponentArchive::new(busbar_sf_metadata::DEFAULT_API_VERSION);
    archive
        .add(&object())
        .expect("a custom object is one XML file")
        .add(&layout("Busbar Typed %28Test%29 Layout"))
        .expect("a layout is one XML file");

    let result = validated(&archive).await;

    assert_succeeded(&result);
    assert_eq!(
        checked_files(&result),
        [LAYOUT_FILE, "objects/BusbarTypedDeploy__c.object"]
    );
    let reported: Vec<&str> = result
        .details
        .component_successes
        .iter()
        .filter(|message| message.file_name == LAYOUT_FILE)
        .map(|message| message.full_name.as_str())
        .collect();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(
        matches!(
            reported[0],
            "BusbarTypedDeploy__c-Busbar Typed %28Test%29 Layout"
                | "BusbarTypedDeploy__c-Busbar Typed (Test) Layout"
        ),
        "{reported:?}"
    );
}

#[tokio::test]
async fn test_typed_deploy_validates_a_custom_page_web_link() {
    let mut archive = ComponentArchive::new(busbar_sf_metadata::DEFAULT_API_VERSION);
    archive
        .add(&web_link())
        .expect("a web link is one XML file");

    let result = validated(&archive).await;

    assert_succeeded(&result);
    assert_eq!(
        checked_files(&result),
        ["weblinks/BusbarTypedDeployLink.weblink"]
    );
}

#[tokio::test]
async fn test_typed_deploy_validates_org_settings() {
    let settings = PathAssistantSettings {
        path_assistant_enabled: Some(true),
        ..PathAssistantSettings::default()
    };
    let mut archive = ComponentArchive::new(busbar_sf_metadata::DEFAULT_API_VERSION);
    archive
        .add(&settings)
        .expect("a type of org settings is one XML file");
    assert_eq!(
        archive.paths().collect::<Vec<_>>(),
        ["settings/PathAssistant.settings"]
    );
    let manifest = archive.package();
    assert_eq!(manifest.types.len(), 1);
    assert_eq!(manifest.types[0].name, "Settings");
    assert_eq!(manifest.types[0].members, ["PathAssistant"]);

    let result = validated(&archive).await;

    assert_succeeded(&result);
    assert_eq!(checked_files(&result), ["settings/PathAssistant.settings"]);
    let checked: Vec<(Option<&str>, &str)> = result
        .details
        .component_successes
        .iter()
        .filter(|message| message.file_name != "package.xml")
        .map(|message| {
            (
                message.component_type.as_deref(),
                message.full_name.as_str(),
            )
        })
        .collect();
    // The manifest names the type `Settings`; the org reports the component under the name of
    // its settings type.
    assert_eq!(checked, [(Some("PathAssistantSettings"), "PathAssistant")]);
}

//! Typed deploy requests and replies.
//!
//! The functions here build the `deploy` and `checkDeployStatus` operation
//! elements from [`DeployOptions`] and read the replies into [`AsyncResult`]
//! and [`DeployResult`]. They perform no I/O.
//!
//! [`DeployOptions`], [`AsyncResult`], [`DeployResult`] and [`DeployStatus`]
//! here are the types `busbar-sf-types` generates from the Metadata API's
//! declarations, re-exported. They are what
//! [`MetadataClient::deploy_archive`](crate::MetadataClient::deploy_archive)
//! and [`MetadataClient::deploy_status`](crate::MetadataClient::deploy_status)
//! take and return, and hold every member the API declares. The types of the
//! same names at the crate root ([`crate::DeployOptions`],
//! [`crate::DeployResult`], [`crate::DeployStatus`]) are a smaller hand-written
//! set, available without the `typed` feature, that
//! [`MetadataClient::deploy`](crate::MetadataClient::deploy) and
//! [`MetadataClient::check_deploy_status`](crate::MetadataClient::check_deploy_status)
//! use.

use base64::{engine::general_purpose, Engine as _};
use busbar_sf_client::security::xml;
pub use busbar_sf_types::metadata::deploy::DeployOptions;
pub use busbar_sf_types::metadata::metadata_api::{AsyncResult, DeployResult, DeployStatus};
use serde::Deserialize;

use crate::error::{Error, ErrorKind, Result};

/// The default namespace of Metadata API operation elements.
const METADATA_NAMESPACE: &str = "http://soap.sforce.com/2006/04/metadata";

/// Build the `deploy` operation element: the archive as base64 in `ZipFile`,
/// and `options` serialized as `DeployOptions`.
pub fn deploy_body(archive: &[u8], options: &DeployOptions) -> Result<String> {
    let zip_file = general_purpose::STANDARD.encode(archive);
    let options = quick_xml::se::to_string_with_root("DeployOptions", options)
        .map_err(|e| Error::with_source(ErrorKind::Parse(e.to_string()), e))?;
    Ok(format!(
        r#"<deploy xmlns="{METADATA_NAMESPACE}"><ZipFile>{zip_file}</ZipFile>{options}</deploy>"#
    ))
}

/// Build the `checkDeployStatus` operation element for the deployment `id`.
pub fn check_deploy_status_body(id: &str, include_details: bool) -> String {
    format!(
        r#"<checkDeployStatus xmlns="{METADATA_NAMESPACE}"><asyncProcessId>{}</asyncProcessId><includeDetails>{include_details}</includeDetails></checkDeployStatus>"#,
        xml::escape(id)
    )
}

/// Read the `result` of a `deployResponse`.
pub fn parse_deploy_response(xml: &str) -> Result<AsyncResult> {
    let envelope: Envelope<DeployBody> = parse(xml)?;
    Ok(envelope.body.response.result)
}

/// Read the `result` of a `checkDeployStatusResponse`.
pub fn parse_check_deploy_status_response(xml: &str) -> Result<DeployResult> {
    let envelope: Envelope<CheckDeployStatusBody> = parse(xml)?;
    Ok(envelope.body.response.result)
}

fn parse<'de, T: Deserialize<'de>>(xml: &'de str) -> Result<T> {
    quick_xml::de::from_str(xml).map_err(|e| Error::with_source(ErrorKind::Parse(e.to_string()), e))
}

#[derive(Deserialize)]
struct Envelope<B> {
    #[serde(rename = "Body")]
    body: B,
}

#[derive(Deserialize)]
struct DeployBody {
    #[serde(rename = "deployResponse")]
    response: DeployResponse,
}

#[derive(Deserialize)]
struct DeployResponse {
    result: AsyncResult,
}

#[derive(Deserialize)]
struct CheckDeployStatusBody {
    #[serde(rename = "checkDeployStatusResponse")]
    response: CheckDeployStatusResponse,
}

#[derive(Deserialize)]
struct CheckDeployStatusResponse {
    result: DeployResult,
}

#[cfg(test)]
mod tests {
    use super::*;
    use busbar_sf_types::metadata::deploy::TestLevel;
    use busbar_sf_types::metadata::metadata_api::{
        AsyncRequestState, DeployProblemType, DeployStatus,
    };

    const VALIDATE_DEPLOY: &str =
        include_str!("../tests/fixtures/deploy/validate-with-tests-deploy.xml");
    const VALIDATE_FIRST: &str =
        include_str!("../tests/fixtures/deploy/validate-with-tests-first.xml");
    const VALIDATE_FINAL: &str =
        include_str!("../tests/fixtures/deploy/validate-with-tests-final.xml");
    const COMPILE_ERROR_FINAL: &str =
        include_str!("../tests/fixtures/deploy/compile-error-final.xml");
    const DEPLOY_FIRST: &str = include_str!("../tests/fixtures/deploy/deploy-first.xml");
    const DEPLOY_FINAL: &str = include_str!("../tests/fixtures/deploy/deploy-final.xml");
    const FAULT: &str = include_str!("../tests/fixtures/deploy/fault-unknown-id.xml");

    #[test]
    fn deploy_reply_is_a_queued_async_result() {
        let result = parse_deploy_response(VALIDATE_DEPLOY).unwrap();
        assert!(!result.done);
        assert_eq!(result.id, "0Af000000000001AAA");
        assert_eq!(result.state, AsyncRequestState::Queued);
    }

    #[test]
    fn pending_reply_has_no_completed_date() {
        let result = parse_check_deploy_status_response(VALIDATE_FIRST).unwrap();
        assert!(!result.done);
        assert_eq!(result.status, DeployStatus::Pending);
        assert!(result.completed_date.is_none());
    }

    #[test]
    fn validation_with_tests_final_reply() {
        let result = parse_check_deploy_status_response(VALIDATE_FINAL).unwrap();
        assert!(result.done);
        assert!(result.success);
        assert_eq!(result.status, DeployStatus::Succeeded);
        assert!(result.check_only);
        assert_eq!(result.number_components_deployed, 2);
        assert_eq!(result.number_components_total, 2);
        assert_eq!(result.number_tests_completed, 1);
        assert_eq!(result.number_test_errors, 0);

        let successes = &result.details.component_successes;
        assert_eq!(successes.len(), 3);
        let package = successes
            .iter()
            .find(|s| s.file_name == "package.xml")
            .unwrap();
        assert_eq!(package.component_type.as_deref(), Some(""));

        let tests = result.details.run_test_result.as_ref().unwrap();
        assert_eq!(tests.successes.len(), 1);
        assert_eq!(tests.successes[0].name, "BusbarFixtureTest");
        assert_eq!(tests.successes[0].method_name, "doubles");
        assert_eq!(tests.code_coverage.len(), 1);
        let coverage = &tests.code_coverage[0];
        assert_eq!(coverage.name, "BusbarFixture");
        assert_eq!(coverage.locations_covered.len(), 2);
        assert_eq!(coverage.num_locations_not_covered, 0);
    }

    #[test]
    fn compile_error_final_reply() {
        let result = parse_check_deploy_status_response(COMPILE_ERROR_FINAL).unwrap();
        assert!(result.done);
        assert!(!result.success);
        assert_eq!(result.status, DeployStatus::Failed);
        assert_eq!(result.number_component_errors, 1);

        let failures = &result.details.component_failures;
        assert_eq!(failures.len(), 1);
        let failure = &failures[0];
        assert_eq!(failure.file_name, "classes/BusbarBroken.cls");
        assert_eq!(failure.line_number, Some(3));
        assert_eq!(failure.column_number, Some(16));
        assert_eq!(failure.problem_type, Some(DeployProblemType::Error));
        assert_eq!(
            failure.problem.as_deref(),
            Some("Variable does not exist: undefinedVariable")
        );
    }

    #[test]
    fn deployment_in_progress_then_succeeded() {
        let first = parse_check_deploy_status_response(DEPLOY_FIRST).unwrap();
        assert_eq!(first.status, DeployStatus::InProgress);
        assert!(!first.check_only);

        let last = parse_check_deploy_status_response(DEPLOY_FINAL).unwrap();
        assert_eq!(last.status, DeployStatus::Succeeded);
        assert!(!last.check_only);
    }

    #[test]
    fn a_fault_is_not_a_deploy_result() {
        assert!(parse_check_deploy_status_response(FAULT).is_err());
    }

    #[test]
    fn deploy_body_carries_options_and_archive() {
        let options = DeployOptions {
            check_only: true,
            rollback_on_error: true,
            single_package: true,
            test_level: Some(TestLevel::RunSpecifiedTests),
            run_tests: vec!["FirstTest".to_string(), "SecondTest".to_string()],
            ..DeployOptions::default()
        };
        let body = deploy_body(b"archive bytes", &options).unwrap();

        assert_eq!(body.matches("<runTests>").count(), 2);
        assert!(body.contains("<runTests>FirstTest</runTests>"));
        assert!(body.contains("<runTests>SecondTest</runTests>"));
        assert!(body.contains("<testLevel>RunSpecifiedTests</testLevel>"));
        assert!(body.contains("<checkOnly>true</checkOnly>"));
        assert!(body.contains("<rollbackOnError>true</rollbackOnError>"));
        assert!(body.contains("<singlePackage>true</singlePackage>"));
        assert!(body.contains(&format!(
            "<ZipFile>{}</ZipFile>",
            general_purpose::STANDARD.encode(b"archive bytes")
        )));

        let mut reader = quick_xml::Reader::from_str(&body);
        loop {
            if reader.read_event().unwrap() == quick_xml::events::Event::Eof {
                break;
            }
        }
    }

    #[test]
    fn deploy_body_of_options_without_a_test_level_has_no_test_level_element() {
        let body = deploy_body(b"archive bytes", &DeployOptions::default()).unwrap();
        assert!(!body.contains("testLevel"), "{body}");
    }

    #[test]
    fn check_deploy_status_body_escapes_the_id() {
        let body = check_deploy_status_body("a&b<c", true);
        assert!(body.contains("<asyncProcessId>a&amp;b&lt;c</asyncProcessId>"));
        assert!(body.contains("<includeDetails>true</includeDetails>"));
    }
}

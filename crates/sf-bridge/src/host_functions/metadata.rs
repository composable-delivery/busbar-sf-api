//! Metadata API host function handlers.
use super::error::*;
use base64::{engine::general_purpose, Engine as _};
use busbar_sf_metadata::{
    DeployOptions, ListMetadataQuery, MetadataClient, Package, PackageTypeMembers, TestLevel,
};
use busbar_sf_wasm_types::*;

/// Deploy a metadata package.
///
/// The zip file's files are at its root (`singlePackage`), and a warning does not stop the
/// deployment (`ignoreWarnings`); the request states the other options.
///
/// A request whose base64 text does not decode, whose test level is not one of the Metadata
/// API's, or that names tests while its test level is not `RunSpecifiedTests` is refused with
/// the code `INVALID_REQUEST`, and nothing is sent.
pub(crate) async fn handle_metadata_deploy(
    client: &MetadataClient,
    request: MetadataDeployRequest,
) -> BridgeResult<MetadataDeployResponse> {
    let zip_bytes = match general_purpose::STANDARD.decode(&request.zip_base64) {
        Ok(b) => b,
        Err(e) => return BridgeResult::err("INVALID_REQUEST", format!("invalid base64: {e}")),
    };

    let options = match deploy_options(request.options) {
        Ok(options) => options,
        Err(message) => return BridgeResult::err("INVALID_REQUEST", message),
    };

    match client.deploy(&zip_bytes, &options).await {
        Ok(started) => BridgeResult::ok(MetadataDeployResponse {
            async_process_id: started.id,
        }),
        Err(e) => {
            let (code, message) = sanitize_metadata_error(&e);
            BridgeResult::err(code, message)
        }
    }
}

/// Check the status of a metadata deployment.
pub(crate) async fn handle_metadata_check_deploy_status(
    client: &MetadataClient,
    request: MetadataCheckDeployStatusRequest,
) -> BridgeResult<MetadataDeployResult> {
    match client
        .check_deploy_status(&request.async_process_id, request.include_details)
        .await
    {
        Ok(result) => BridgeResult::ok(MetadataDeployResult {
            id: result.id,
            done: result.done,
            status: format!("{:?}", result.status),
            success: result.success,
            error_message: result.error_message,
            number_component_errors: result.number_component_errors,
            number_components_deployed: result.number_components_deployed,
            number_components_total: result.number_components_total,
            number_test_errors: result.number_test_errors,
            number_tests_completed: result.number_tests_completed,
            number_tests_total: result.number_tests_total,
        }),
        Err(e) => {
            let (code, message) = sanitize_metadata_error(&e);
            BridgeResult::err(code, message)
        }
    }
}

/// Retrieve metadata as a zip package.
///
/// The org returns the metadata as it is at the request's `api_version`, for a packaged
/// retrieve and for an unpackaged one.
pub(crate) async fn handle_metadata_retrieve(
    client: &MetadataClient,
    request: MetadataRetrieveRequest,
) -> BridgeResult<MetadataRetrieveResponse> {
    let result = if request.is_packaged {
        let package_name = match &request.package_name {
            Some(name) => name.as_str(),
            None => {
                return BridgeResult::err(
                    "INVALID_REQUEST",
                    "package_name is required when is_packaged is true",
                )
            }
        };
        client
            .retrieve_packaged(package_name, &request.api_version)
            .await
    } else {
        let manifest = Package {
            types: request
                .types
                .into_iter()
                .map(|t| PackageTypeMembers {
                    members: t.members,
                    name: t.name,
                })
                .collect(),
            version: request.api_version,
            ..Package::default()
        };
        client.retrieve_unpackaged(&manifest).await
    };

    match result {
        Ok(started) => BridgeResult::ok(MetadataRetrieveResponse {
            async_process_id: started.id,
        }),
        Err(e) => {
            let (code, message) = sanitize_metadata_error(&e);
            BridgeResult::err(code, message)
        }
    }
}

/// Check the status of a metadata retrieve operation.
pub(crate) async fn handle_metadata_check_retrieve_status(
    client: &MetadataClient,
    request: MetadataCheckRetrieveStatusRequest,
) -> BridgeResult<MetadataRetrieveResult> {
    match client
        .check_retrieve_status(&request.async_process_id, request.include_zip)
        .await
    {
        Ok(result) => BridgeResult::ok(MetadataRetrieveResult {
            id: result.id,
            done: result.done,
            status: format!("{:?}", result.status),
            success: result.success,
            // The reply has no zip file until the retrieve is done with success, and none
            // when the zip was not asked for.
            zip_base64: Some(result.zip_file).filter(|zip| !zip.is_empty()),
            error_message: result.error_message,
        }),
        Err(e) => {
            let (code, message) = sanitize_metadata_error(&e);
            BridgeResult::err(code, message)
        }
    }
}

/// List metadata components of a given type.
pub(crate) async fn handle_metadata_list(
    client: &MetadataClient,
    request: MetadataListRequest,
) -> BridgeResult<Vec<MetadataComponentInfo>> {
    let query = ListMetadataQuery {
        r#type: request.metadata_type,
        folder: request.folder,
        ..ListMetadataQuery::default()
    };
    match client.list_metadata(&[query]).await {
        Ok(components) => BridgeResult::ok(
            components
                .into_iter()
                .map(|c| MetadataComponentInfo {
                    full_name: c.full_name,
                    file_name: c.file_name,
                    component_type: c.r#type,
                    id: c.id,
                    namespace_prefix: c.namespace_prefix,
                    last_modified_date: Some(c.last_modified_date.to_string()),
                })
                .collect(),
        ),
        Err(e) => {
            let (code, message) = sanitize_metadata_error(&e);
            BridgeResult::err(code, message)
        }
    }
}

/// Describe available metadata types.
pub(crate) async fn handle_metadata_describe(
    client: &MetadataClient,
) -> BridgeResult<MetadataDescribeResult> {
    match client.describe_metadata().await {
        Ok(result) => BridgeResult::ok(MetadataDescribeResult {
            metadata_objects: result
                .metadata_objects
                .into_iter()
                .map(|m| MetadataTypeInfo {
                    xml_name: m.xml_name,
                    directory_name: m.directory_name,
                    suffix: m.suffix,
                    in_folder: m.in_folder,
                    meta_file: m.meta_file,
                    child_xml_names: m.child_xml_names,
                })
                .collect(),
            organization_namespace: result.organization_namespace,
            partial_save_allowed: result.partial_save_allowed,
            test_required: result.test_required,
        }),
        Err(e) => {
            let (code, message) = sanitize_metadata_error(&e);
            BridgeResult::err(code, message)
        }
    }
}

// =============================================================================
// Utility functions
// =============================================================================

/// Returns the options of the `deploy` call that the options of a request state.
///
/// # Errors
///
/// Returns the message of the refusal when the test level is not one of the Metadata API's,
/// and when tests are named while the test level is not `RunSpecifiedTests`: the Metadata API
/// runs named tests only at that level.
fn deploy_options(options: MetadataDeployOptions) -> Result<DeployOptions, String> {
    let test_level = options
        .test_level
        .as_deref()
        .map(parse_test_level)
        .transpose()?;

    if !options.run_tests.is_empty() && test_level != Some(TestLevel::RunSpecifiedTests) {
        let named = options.run_tests.len();
        return Err(match &options.test_level {
            Some(level) => format!(
                "run_tests names {named} test(s) and test_level is {level}; tests are named \
                 only with the test level RunSpecifiedTests"
            ),
            None => format!(
                "run_tests names {named} test(s) and no test_level is given; tests are named \
                 only with the test level RunSpecifiedTests"
            ),
        });
    }

    Ok(DeployOptions {
        check_only: options.check_only,
        rollback_on_error: options.rollback_on_error,
        test_level,
        run_tests: options.run_tests,
        ignore_warnings: true,
        single_package: true,
        ..Default::default()
    })
}

fn parse_test_level(s: &str) -> Result<TestLevel, String> {
    match s {
        "NoTestRun" => Ok(TestLevel::NoTestRun),
        "RunLocalTests" => Ok(TestLevel::RunLocalTests),
        "RunAllTestsInOrg" => Ok(TestLevel::RunAllTestsInOrg),
        "RunSpecifiedTests" => Ok(TestLevel::RunSpecifiedTests),
        "RunRelevantTests" => Ok(TestLevel::RunRelevantTests),
        _ => Err(format!("invalid test level: {s}")),
    }
}

#[cfg(test)]
mod tests {
    use busbar_sf_rest::SalesforceRestClient;

    use super::*;

    fn options(test_level: Option<&str>, run_tests: &[&str]) -> MetadataDeployOptions {
        MetadataDeployOptions {
            check_only: false,
            test_level: test_level.map(str::to_owned),
            run_tests: run_tests.iter().map(|test| test.to_string()).collect(),
            rollback_on_error: true,
        }
    }

    #[test]
    fn named_tests_are_sent_with_the_test_level_run_specified_tests() {
        let options = deploy_options(options(Some("RunSpecifiedTests"), &["A", "B"])).unwrap();
        assert_eq!(options.test_level, Some(TestLevel::RunSpecifiedTests));
        assert_eq!(options.run_tests, ["A", "B"]);
        assert!(options.rollback_on_error);
        assert!(options.single_package);
        assert!(options.ignore_warnings);
    }

    #[test]
    fn no_named_tests_are_accepted_at_every_test_level_and_at_none() {
        for level in [
            None,
            Some("NoTestRun"),
            Some("RunLocalTests"),
            Some("RunAllTestsInOrg"),
            Some("RunSpecifiedTests"),
            Some("RunRelevantTests"),
        ] {
            let options = deploy_options(options(level, &[])).unwrap();
            assert!(options.run_tests.is_empty(), "{level:?}");
        }
    }

    #[test]
    fn named_tests_at_another_test_level_are_refused() {
        for level in [
            "NoTestRun",
            "RunLocalTests",
            "RunAllTestsInOrg",
            "RunRelevantTests",
        ] {
            let message = deploy_options(options(Some(level), &["A", "B"])).unwrap_err();
            assert_eq!(
                message,
                format!(
                    "run_tests names 2 test(s) and test_level is {level}; tests are named only \
                     with the test level RunSpecifiedTests"
                )
            );
        }

        let message = deploy_options(options(None, &["A"])).unwrap_err();
        assert_eq!(
            message,
            "run_tests names 1 test(s) and no test_level is given; tests are named only with \
             the test level RunSpecifiedTests"
        );
    }

    #[test]
    fn a_test_level_the_metadata_api_does_not_have_is_refused() {
        let message = deploy_options(options(Some("RunSomeTests"), &[])).unwrap_err();
        assert_eq!(message, "invalid test level: RunSomeTests");
    }

    #[tokio::test]
    async fn a_deploy_request_that_names_tests_at_another_test_level_is_an_invalid_request() {
        // Nothing listens on the discard port, and the request is refused before any call.
        let rest = SalesforceRestClient::new("http://127.0.0.1:9", "token").unwrap();
        let client = MetadataClient::from_client(rest.inner().clone());
        let request = MetadataDeployRequest {
            zip_base64: general_purpose::STANDARD.encode(b"zip"),
            options: options(Some("RunLocalTests"), &["A"]),
        };

        match handle_metadata_deploy(&client, request).await {
            BridgeResult::Err(error) => {
                assert_eq!(error.code, "INVALID_REQUEST");
                assert_eq!(
                    error.message,
                    "run_tests names 1 test(s) and test_level is RunLocalTests; tests are \
                     named only with the test level RunSpecifiedTests"
                );
            }
            BridgeResult::Ok(response) => panic!("the request was accepted: {response:?}"),
        }
    }
}

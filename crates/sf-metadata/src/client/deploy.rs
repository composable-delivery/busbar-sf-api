use crate::deploy::{DeployOptions, DeployResult};
use crate::error::{Error, ErrorKind, Result};
use crate::types::TestLevel;
use base64::{engine::general_purpose, Engine as _};
use busbar_sf_client::security::xml;
use std::time::Duration;
use tokio::time::sleep;

impl super::MetadataClient {
    /// Deploy a metadata package.
    ///
    /// The `package_zip` must be a properly structured zip file with metadata
    /// in the correct directory structure (e.g., `classes/MyClass.cls`).
    ///
    /// Returns the async process ID for tracking the deployment.
    ///
    /// With the `typed` feature, `deploy_archive` is the same operation with
    /// the generated options type, which holds every member the API declares.
    pub async fn deploy(&self, package_zip: &[u8], options: DeployOptions) -> Result<String> {
        let encoded_zip = general_purpose::STANDARD.encode(package_zip);

        let test_level_xml = options
            .test_level
            .map(|tl| format!("<testLevel>{}</testLevel>", tl))
            .unwrap_or_default();

        let run_tests_xml = if options.test_level == Some(TestLevel::RunSpecifiedTests) {
            options
                .run_tests
                .iter()
                .map(|t| format!("<runTests>{}</runTests>", xml::escape(t)))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            String::new()
        };

        let body = format!(
            r#"<deploy xmlns="http://soap.sforce.com/2006/04/metadata">
      <ZipFile>{zip_file}</ZipFile>
      <DeployOptions>
        <allowMissingFiles>{allow_missing}</allowMissingFiles>
        <autoUpdatePackage>{auto_update}</autoUpdatePackage>
        <checkOnly>{check_only}</checkOnly>
        <ignoreWarnings>{ignore_warnings}</ignoreWarnings>
        <performRetrieve>{perform_retrieve}</performRetrieve>
        <purgeOnDelete>{purge_on_delete}</purgeOnDelete>
        <rollbackOnError>{rollback_on_error}</rollbackOnError>
        <runAllTests>{run_all_tests}</runAllTests>
        <singlePackage>{single_package}</singlePackage>
        {test_level}
        {run_tests}
      </DeployOptions>
    </deploy>"#,
            zip_file = encoded_zip,
            allow_missing = options.allow_missing_files,
            auto_update = options.auto_update_package,
            check_only = options.check_only,
            ignore_warnings = options.ignore_warnings,
            perform_retrieve = options.perform_retrieve,
            purge_on_delete = options.purge_on_delete,
            rollback_on_error = options.rollback_on_error,
            run_all_tests = options.run_all_tests,
            single_package = options.single_package,
            test_level = test_level_xml,
            run_tests = run_tests_xml,
        );

        let response_text = self.call("deploy", &body).await?;

        self.extract_element(&response_text, "id").ok_or_else(|| {
            Error::new(ErrorKind::InvalidResponse(
                "No async process ID in deploy response".to_string(),
            ))
        })
    }

    /// Check the status of a deploy operation.
    pub async fn check_deploy_status(
        &self,
        async_process_id: &str,
        include_details: bool,
    ) -> Result<DeployResult> {
        let body = format!(
            r#"<checkDeployStatus xmlns="http://soap.sforce.com/2006/04/metadata">
      <asyncProcessId>{process_id}</asyncProcessId>
      <includeDetails>{include_details}</includeDetails>
    </checkDeployStatus>"#,
            process_id = xml::escape(async_process_id),
            include_details = include_details,
        );

        let response_text = self.call("checkDeployStatus", &body).await?;

        self.parse_deploy_result(&response_text)
    }

    /// Poll for deploy completion with timeout.
    pub async fn poll_deploy_status(
        &self,
        async_process_id: &str,
        timeout: Duration,
        poll_interval: Duration,
    ) -> Result<DeployResult> {
        let start = tokio::time::Instant::now();

        loop {
            if start.elapsed() > timeout {
                return Err(Error::new(ErrorKind::Timeout));
            }

            let result = self.check_deploy_status(async_process_id, true).await?;

            if result.done {
                if result.success {
                    return Ok(result);
                } else {
                    return Err(Error::new(ErrorKind::DeploymentFailed {
                        result: Box::new(result),
                    }));
                }
            }

            sleep(poll_interval).await;
        }
    }

    /// Deploy and wait for completion.
    pub async fn deploy_and_wait(
        &self,
        package_zip: &[u8],
        options: DeployOptions,
        timeout: Duration,
        poll_interval: Duration,
    ) -> Result<DeployResult> {
        let async_id = self.deploy(package_zip, options).await?;
        self.poll_deploy_status(&async_id, timeout, poll_interval)
            .await
    }

    /// Cancel an in-progress deployment.
    ///
    /// Requests cancellation of a deployment identified by its async process ID.
    /// Note that cancellation is asynchronous — this method returns immediately,
    /// but you must call `check_deploy_status()` to see when the deployment
    /// actually reaches `Canceled` or `Canceling` status.
    ///
    /// Available since API v30.0.
    pub async fn cancel_deploy(
        &self,
        async_process_id: &str,
    ) -> Result<crate::deploy::CancelDeployResult> {
        let body = format!(
            r#"<cancelDeploy xmlns="http://soap.sforce.com/2006/04/metadata">
      <String>{process_id}</String>
    </cancelDeploy>"#,
            process_id = xml::escape(async_process_id),
        );

        let response_text = self.call("cancelDeploy", &body).await?;

        self.parse_cancel_deploy_result(&response_text)
    }

    /// Quick-deploy a recently validated deployment without re-running Apex tests.
    ///
    /// First deploy with `checkOnly=true` to validate and run tests. If validation
    /// succeeds, call this method with the validation deploy ID to quick-deploy
    /// without re-running tests.
    ///
    /// Available since API v33.0.
    pub async fn deploy_recent_validation(&self, validation_id: &str) -> Result<String> {
        let body = format!(
            r#"<deployRecentValidation xmlns="http://soap.sforce.com/2006/04/metadata">
      <validationId>{validation_id}</validationId>
    </deployRecentValidation>"#,
            validation_id = xml::escape(validation_id),
        );

        let response_text = self.call("deployRecentValidation", &body).await?;

        self.extract_element(&response_text, "id").ok_or_else(|| {
            Error::new(ErrorKind::InvalidResponse(
                "No async process ID in deployRecentValidation response".to_string(),
            ))
        })
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use super::super::tests::{body_text, plain_client};
    use crate::deploy::DeployOptions;

    #[tokio::test]
    async fn test_deploy_element_declares_the_metadata_namespace() {
        let (client, seen) = plain_client(200, "<id>0Af000000000001</id>");
        let id = client
            .deploy(b"zip", DeployOptions::default())
            .await
            .unwrap();
        assert_eq!(id, "0Af000000000001");
        let seen = seen.lock().unwrap();
        assert!(body_text(&seen[0])
            .contains(r#"<deploy xmlns="http://soap.sforce.com/2006/04/metadata">"#));
    }
}

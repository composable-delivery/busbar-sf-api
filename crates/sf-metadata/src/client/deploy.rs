use std::time::Duration;

use busbar_sf_types::metadata::deploy::DeployOptions;
use busbar_sf_types::metadata::metadata_api::{AsyncResult, CancelDeployResult, DeployResult};
use tokio::time::sleep;

use crate::error::{Error, ErrorKind, Result};
use crate::operations::{Base64, CancelDeploy, CheckDeployStatus, Deploy, DeployRecentValidation};

impl super::MetadataClient {
    /// Starts a deployment of the zip file `archive`.
    ///
    /// The archive holds the metadata files in the directories of their types (such as
    /// `classes/MyClass.cls`) and a `package.xml`. Every member of `options` is sent as given;
    /// [`DeployOptions::default`] is every option false and no test level, so an archive
    /// whose files are at its root needs `single_package` set, and a production org needs
    /// `rollback_on_error` set.
    ///
    /// Returns the [`AsyncResult`] of the call; its `id` names the deployment for
    /// [`check_deploy_status`](Self::check_deploy_status).
    ///
    /// # Errors
    ///
    /// Returns the errors of a call: [`ErrorKind::SoapFault`] when the org refuses it,
    /// [`ErrorKind::Client`], [`ErrorKind::Http`] and [`ErrorKind::Parse`].
    pub async fn deploy(&self, archive: &[u8], options: &DeployOptions) -> Result<AsyncResult> {
        let reply = self
            .call(&Deploy {
                zip_file: Base64(archive),
                options,
            })
            .await?;
        Ok(reply.result)
    }

    /// Reads the state of the deployment `async_process_id`.
    ///
    /// With `include_details` the result's `details` hold the component successes and
    /// failures and the test results; without it they are empty.
    ///
    /// # Errors
    ///
    /// Returns the errors of a call; an id the org does not know is an
    /// [`ErrorKind::SoapFault`].
    pub async fn check_deploy_status(
        &self,
        async_process_id: &str,
        include_details: bool,
    ) -> Result<DeployResult> {
        let reply = self
            .call(&CheckDeployStatus {
                async_process_id,
                include_details,
            })
            .await?;
        Ok(reply.result)
    }

    /// Reads the state of the deployment `async_process_id`, with details, every
    /// `poll_interval` until it is done.
    ///
    /// # Errors
    ///
    /// Returns an error of the kind [`ErrorKind::DeploymentFailed`], which holds the result,
    /// when the deployment is done without success; [`ErrorKind::Timeout`] when it is not
    /// done after `timeout`; and the errors of
    /// [`check_deploy_status`](Self::check_deploy_status).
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
                return if result.success {
                    Ok(result)
                } else {
                    Err(Error::new(ErrorKind::DeploymentFailed {
                        result: Box::new(result),
                    }))
                };
            }

            sleep(poll_interval).await;
        }
    }

    /// Starts a deployment of `archive` and waits until it is done.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`deploy`](Self::deploy) and of
    /// [`poll_deploy_status`](Self::poll_deploy_status).
    pub async fn deploy_and_wait(
        &self,
        archive: &[u8],
        options: &DeployOptions,
        timeout: Duration,
        poll_interval: Duration,
    ) -> Result<DeployResult> {
        let started = self.deploy(archive, options).await?;
        self.poll_deploy_status(&started.id, timeout, poll_interval)
            .await
    }

    /// Asks the org to cancel the deployment `async_process_id`.
    ///
    /// The org cancels after the call returns: `done` of the result is false while the
    /// deployment is still being canceled, and
    /// [`check_deploy_status`](Self::check_deploy_status) shows when it is.
    ///
    /// # Errors
    ///
    /// Returns the errors of a call; a deployment that is already finished is an
    /// [`ErrorKind::SoapFault`].
    pub async fn cancel_deploy(&self, async_process_id: &str) -> Result<CancelDeployResult> {
        let reply = self.call(&CancelDeploy { async_process_id }).await?;
        Ok(reply.result)
    }

    /// Deploys what the validation `validation_id` validated, without running its tests
    /// again.
    ///
    /// A validation is a deployment with `check_only` set that succeeded and ran tests.
    /// Returns the id of the new deployment, for
    /// [`check_deploy_status`](Self::check_deploy_status).
    ///
    /// # Errors
    ///
    /// Returns the errors of a call; an id that is not of such a validation is an
    /// [`ErrorKind::SoapFault`].
    pub async fn deploy_recent_validation(&self, validation_id: &str) -> Result<String> {
        let reply = self.call(&DeployRecentValidation { validation_id }).await?;
        Ok(reply.result)
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use std::time::Duration;

    use busbar_sf_types::metadata::deploy::{DeployOptions, TestLevel};
    use busbar_sf_types::metadata::metadata_api::{
        AsyncRequestState, DeployProblemType, DeployResult, DeployStatus,
    };

    use super::super::tests::{operation_text, plain_client, recorded};
    use crate::error::ErrorKind;

    const NAMESPACE: &str = r#"xmlns="http://soap.sforce.com/2006/04/metadata""#;

    /// The result the client reads from the recorded `checkDeployStatus` reply `body`.
    async fn status_of(body: &'static str) -> DeployResult {
        let (client, _) = plain_client(200, body);
        client.check_deploy_status("0Af", true).await.unwrap()
    }

    /// The fault the client reads from the recorded reply `body` to a `checkDeployStatus`.
    async fn fault_of(body: &'static str) -> crate::SoapFault {
        let (client, _) = plain_client(500, body);
        match client
            .check_deploy_status("0Af", true)
            .await
            .unwrap_err()
            .kind
        {
            ErrorKind::SoapFault(fault) => fault,
            other => panic!("expected SoapFault, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn deploy_sends_the_archive_as_base64_and_every_option() {
        let (client, seen) = plain_client(200, recorded!("deploy-check-only"));
        let options = DeployOptions {
            check_only: true,
            rollback_on_error: true,
            single_package: true,
            test_level: Some(TestLevel::RunSpecifiedTests),
            run_tests: vec!["FirstTest".to_string(), "Second&Test".to_string()],
            ..DeployOptions::default()
        };

        let started = client.deploy(b"archive bytes", &options).await.unwrap();

        assert_eq!(started.id, "0Afgw000001GYgOCAW");
        assert!(!started.done);
        assert_eq!(started.state, AsyncRequestState::Queued);
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "deploy");
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<deploy {NAMESPACE}><ZipFile>YXJjaGl2ZSBieXRlcw==</ZipFile><DeployOptions>\
                 <allowMissingFiles>false</allowMissingFiles>\
                 <autoUpdatePackage>false</autoUpdatePackage>\
                 <checkOnly>true</checkOnly>\
                 <ignoreWarnings>false</ignoreWarnings>\
                 <performRetrieve>false</performRetrieve>\
                 <purgeOnDelete>false</purgeOnDelete>\
                 <rollbackOnError>true</rollbackOnError>\
                 <runTests>FirstTest</runTests><runTests>Second&amp;Test</runTests>\
                 <singlePackage>true</singlePackage>\
                 <testLevel>RunSpecifiedTests</testLevel>\
                 </DeployOptions></deploy>"
            )
        );
    }

    #[tokio::test]
    async fn deploy_of_default_options_sends_no_test_level() {
        let (client, seen) = plain_client(200, recorded!("deploy-destructive"));
        client
            .deploy(b"zip", &DeployOptions::default())
            .await
            .unwrap();
        let seen = seen.lock().unwrap();
        assert!(!operation_text(&seen[0]).contains("testLevel"));
    }

    #[tokio::test]
    async fn every_recorded_deploy_reply_is_a_queued_deployment() {
        for (body, id) in [
            (recorded!("deploy-check-only"), "0Afgw000001GYgOCAW"),
            (recorded!("deploy-component-failures"), "0Afgw000001Gf3SCAS"),
            (recorded!("deploy-destructive"), "0Afgw000001GfD9CAK"),
            (
                recorded!("deploy-succeeded-with-tests"),
                "0Afgw000001Gg17CAC",
            ),
            (recorded!("deploy-test-failures"), "0Afgw000001Gg2jCAC"),
        ] {
            let (client, _) = plain_client(200, body);
            let started = client
                .deploy(b"zip", &DeployOptions::default())
                .await
                .unwrap();
            assert_eq!(started.id, id);
            assert_eq!(started.state, AsyncRequestState::Queued);
            assert!(!started.done);
            assert_eq!(started.status_code, None);
        }
    }

    #[tokio::test]
    async fn check_deploy_status_sends_the_id_escaped() {
        let (client, seen) = plain_client(200, recorded!("check-deploy-status-check-only"));
        client.check_deploy_status("a&b<c", true).await.unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "checkDeployStatus");
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<checkDeployStatus {NAMESPACE}><asyncProcessId>a&amp;b&lt;c</asyncProcessId>\
                 <includeDetails>true</includeDetails></checkDeployStatus>"
            )
        );
    }

    #[tokio::test]
    async fn a_deployment_with_a_failing_test_is_read_with_the_deployments_own_id_and_success() {
        let result = status_of(recorded!("check-deploy-status-test-failures")).await;

        assert_eq!(result.id, "0Afgw000001Gg2jCAC");
        assert!(result.done);
        assert!(!result.success);
        assert_eq!(result.status, DeployStatus::Failed);
        assert_eq!(result.number_test_errors, 1);
        assert_eq!(result.number_tests_total, 1);
        assert_eq!(result.number_component_errors, 0);
        assert_eq!(result.number_components_deployed, 3);
        assert_eq!(result.number_files, Some(7));
        assert_eq!(result.zip_size, Some(1104));
        assert!(result.rollback_on_error);
        assert!(result.run_tests_enabled);

        // The components succeeded, each with an id and a success of its own.
        let successes = &result.details.component_successes;
        assert_eq!(successes.len(), 4);
        assert!(successes.iter().all(|component| component.success));
        assert_eq!(successes[0].full_name, "RecordedFailingTest");
        assert_eq!(successes[0].id.as_deref(), Some("01pgw000007gNozAAE"));
        assert!(result.details.component_failures.is_empty());

        let tests = result.details.run_test_result.as_ref().unwrap();
        assert_eq!(tests.num_failures, 1);
        assert_eq!(tests.num_tests_run, 1);
        assert_eq!(tests.failures.len(), 1);
        let failure = &tests.failures[0];
        assert_eq!(failure.name, "RecordedFailingTest");
        assert_eq!(failure.method_name.as_deref(), Some("fails"));
        assert_eq!(
            failure.message,
            "System.AssertException: Assertion Failed: one is <not> two & \"that\" is expected: \
             Expected: 2, Actual: 1"
        );
        assert_eq!(
            failure.stack_trace.as_deref(),
            Some("Class.RecordedFailingTest.fails: line 1, column 1")
        );
        assert_eq!(failure.namespace, None);
        assert_eq!(tests.code_coverage.len(), 1);
        assert_eq!(tests.code_coverage[0].name, "RecordedGood");
        assert_eq!(tests.code_coverage[0].locations_covered.len(), 1);
    }

    #[tokio::test]
    async fn a_deployment_with_a_component_failure_is_read_with_the_failures_place_and_problem() {
        let result = status_of(recorded!("check-deploy-status-component-failures")).await;

        assert_eq!(result.id, "0Afgw000001Gf3SCAS");
        assert!(!result.success);
        assert_eq!(result.status, DeployStatus::Failed);
        assert_eq!(result.number_component_errors, 1);
        assert_eq!(result.number_components_total, 2);

        let failures = &result.details.component_failures;
        assert_eq!(failures.len(), 1);
        let failure = &failures[0];
        assert!(!failure.success);
        assert_eq!(failure.full_name, "RecordedBroken");
        assert_eq!(failure.file_name, "classes/RecordedBroken.cls");
        assert_eq!(failure.component_type.as_deref(), Some("ApexClass"));
        assert_eq!(failure.line_number, Some(1));
        assert_eq!(failure.column_number, Some(68));
        assert_eq!(failure.problem_type, Some(DeployProblemType::Error));
        assert_eq!(
            failure.problem.as_deref(),
            Some("Variable does not exist: missing")
        );
        assert_eq!(failure.id, None);
        assert_eq!(result.details.component_successes.len(), 2);
    }

    #[tokio::test]
    async fn a_validation_is_read_as_check_only_with_its_test_success() {
        let result = status_of(recorded!("check-deploy-status-check-only")).await;

        assert_eq!(result.id, "0Afgw000001GYgOCAW");
        assert!(result.check_only);
        assert!(result.success);
        assert_eq!(result.status, DeployStatus::Succeeded);
        assert_eq!(result.number_tests_completed, 1);
        let tests = result.details.run_test_result.as_ref().unwrap();
        assert_eq!(tests.successes.len(), 1);
        assert_eq!(tests.successes[0].name, "RecordedGoodTest");
        assert_eq!(tests.successes[0].method_name, "passes");
        assert!(tests.failures.is_empty());
    }

    #[tokio::test]
    async fn a_deployment_that_ran_tests_is_read_as_not_check_only() {
        let result = status_of(recorded!("check-deploy-status-succeeded-with-tests")).await;

        assert_eq!(result.id, "0Afgw000001Gg17CAC");
        assert!(!result.check_only);
        assert!(result.success);
        assert_eq!(result.status, DeployStatus::Succeeded);
        assert_eq!(result.number_components_deployed, 2);
        assert_eq!(result.details.component_successes.len(), 3);
        let package = &result.details.component_successes[2];
        assert_eq!(package.file_name, "package.xml");
        assert_eq!(package.component_type.as_deref(), Some(""));
        assert_eq!(package.id, None);
    }

    #[tokio::test]
    async fn a_canceled_deployment_names_who_canceled_it() {
        let result = status_of(recorded!("check-deploy-status-canceled")).await;

        assert_eq!(result.id, "0Afgw000001Gd9iCAC");
        assert_eq!(result.status, DeployStatus::Canceled);
        assert!(result.done);
        assert!(!result.success);
        assert_eq!(result.canceled_by.as_deref(), Some("005gw000003BnjC"));
        assert_eq!(result.canceled_by_name.as_deref(), Some("User User"));
        let tests = result.details.run_test_result.as_ref().unwrap();
        assert_eq!(tests.code_coverage.len(), 11);
        assert_eq!(tests.code_coverage[0].name, "ChangePasswordController");
        assert_eq!(tests.code_coverage[0].locations_not_covered.len(), 6);
        assert_eq!(tests.code_coverage[0].locations_not_covered[1].line, 6);
    }

    #[tokio::test]
    async fn a_destructive_deployment_marks_each_deleted_component() {
        let result = status_of(recorded!("check-deploy-status-destructive")).await;

        assert_eq!(result.id, "0Afgw000001GfD9CAK");
        assert!(result.success);
        let successes = &result.details.component_successes;
        assert_eq!(successes.len(), 3);
        assert!(successes[0].deleted);
        assert_eq!(successes[0].full_name, "RecordedGoodTest");
        assert!(successes[1].deleted);
        assert_eq!(successes[1].full_name, "RecordedGood");
        assert!(!successes[2].deleted);
        assert_eq!(successes[2].full_name, "package.xml");
    }

    #[tokio::test]
    async fn a_deployment_in_progress_is_not_done_and_states_what_it_processes() {
        for (body, id, detail) in [
            (
                recorded!("check-deploy-status-check-only-first"),
                "0Afgw000001GYgOCAW",
                Some("Processing Type: ApexClass"),
            ),
            (
                recorded!("check-deploy-status-component-failures-first"),
                "0Afgw000001Gf3SCAS",
                Some("Processing Type: ApexClass"),
            ),
            (
                recorded!("check-deploy-status-destructive-first"),
                "0Afgw000001GfD9CAK",
                None,
            ),
            (
                recorded!("check-deploy-status-succeeded-with-tests-first"),
                "0Afgw000001Gg17CAC",
                Some("Processing Type: ApexClass"),
            ),
            (
                recorded!("check-deploy-status-test-failures-first"),
                "0Afgw000001Gg2jCAC",
                Some("Processing Type: ApexClass"),
            ),
        ] {
            let result = status_of(body).await;
            assert_eq!(result.id, id);
            assert!(!result.done, "{id}");
            assert!(!result.success, "{id}");
            assert_eq!(result.status, DeployStatus::InProgress, "{id}");
            assert_eq!(result.state_detail.as_deref(), detail, "{id}");
            assert_eq!(result.completed_date, None, "{id}");
        }
    }

    #[tokio::test]
    async fn a_result_without_details_has_the_counts_and_no_components() {
        for (body, id, status, component_errors, test_errors) in [
            (
                recorded!("check-deploy-status-check-only-without-details"),
                "0Afgw000001GYgOCAW",
                DeployStatus::Succeeded,
                0,
                0,
            ),
            (
                recorded!("check-deploy-status-component-failures-without-details"),
                "0Afgw000001Gf3SCAS",
                DeployStatus::Failed,
                1,
                0,
            ),
            (
                recorded!("check-deploy-status-destructive-without-details"),
                "0Afgw000001GfD9CAK",
                DeployStatus::Succeeded,
                0,
                0,
            ),
            (
                recorded!("check-deploy-status-succeeded-with-tests-without-details"),
                "0Afgw000001Gg17CAC",
                DeployStatus::Succeeded,
                0,
                0,
            ),
            (
                recorded!("check-deploy-status-test-failures-without-details"),
                "0Afgw000001Gg2jCAC",
                DeployStatus::Failed,
                0,
                1,
            ),
        ] {
            let result = status_of(body).await;
            assert_eq!(result.id, id);
            assert!(result.done, "{id}");
            assert_eq!(result.status, status, "{id}");
            assert_eq!(result.success, status == DeployStatus::Succeeded, "{id}");
            assert_eq!(result.number_component_errors, component_errors, "{id}");
            assert_eq!(result.number_test_errors, test_errors, "{id}");
            assert!(result.details.component_successes.is_empty(), "{id}");
            assert!(result.details.component_failures.is_empty(), "{id}");
            assert_eq!(result.details.run_test_result, None, "{id}");
        }
    }

    #[tokio::test]
    async fn an_unknown_deployment_id_is_a_fault() {
        let fault = fault_of(recorded!("check-deploy-status-unknown")).await;
        assert_eq!(fault.fault_code, "sf:MALFORMED_ID");
        assert_eq!(
            fault.fault_string,
            "MALFORMED_ID: malformed id 0Af000000000000AAA"
        );
    }

    #[tokio::test]
    async fn polling_a_failed_deployment_is_an_error_that_holds_the_result_and_names_the_failures()
    {
        let (client, _) = plain_client(200, recorded!("check-deploy-status-component-failures"));
        let error = client
            .poll_deploy_status("0Af", Duration::from_secs(5), Duration::from_millis(1))
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "deployment Failed (1/2 component(s) failed) — component failures: \
             [RecordedBroken] Error: Variable does not exist: missing"
        );
        match error.kind {
            ErrorKind::DeploymentFailed { result } => assert_eq!(result.id, "0Afgw000001Gf3SCAS"),
            other => panic!("expected DeploymentFailed, got {other:?}"),
        }

        let (client, _) = plain_client(200, recorded!("check-deploy-status-test-failures"));
        let error = client
            .poll_deploy_status("0Af", Duration::from_secs(5), Duration::from_millis(1))
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "deployment Failed (0/3 component(s) failed, 1 test(s) failed) — test failures: \
             [RecordedFailingTest.fails] System.AssertException: Assertion Failed: one is <not> \
             two & \"that\" is expected: Expected: 2, Actual: 1"
        );
    }

    #[tokio::test]
    async fn polling_a_succeeded_deployment_returns_its_result() {
        let (client, seen) = plain_client(200, recorded!("check-deploy-status-check-only"));
        let result = client
            .poll_deploy_status("0Af", Duration::from_secs(5), Duration::from_millis(1))
            .await
            .unwrap();
        assert!(result.success);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn cancel_deploy_sends_the_id_and_reads_whether_the_cancel_is_done() {
        let (client, seen) = plain_client(200, recorded!("cancel-deploy"));
        let result = client.cancel_deploy("0Afgw000001Gd9iCAC").await.unwrap();
        assert_eq!(result.id, "0Afgw000001Gd9iCAC");
        assert!(!result.done);
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "cancelDeploy");
        assert_eq!(
            operation_text(&seen[0]),
            format!("<cancelDeploy {NAMESPACE}><String>0Afgw000001Gd9iCAC</String></cancelDeploy>")
        );
    }

    #[tokio::test]
    async fn canceling_a_finished_deployment_is_a_fault() {
        let (client, _) = plain_client(500, recorded!("cancel-deploy-finished"));
        let error = client.cancel_deploy("0Af").await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "SOAP Fault: sf:INVALID_ID_FIELD - INVALID_ID_FIELD: Deployment already completed"
        );
    }

    #[tokio::test]
    async fn deploy_recent_validation_sends_the_validation_id_and_reads_the_new_deployments_id() {
        let (client, seen) = plain_client(200, recorded!("deploy-recent-validation"));
        let id = client
            .deploy_recent_validation("0Afgw000001GYgOCAW")
            .await
            .unwrap();
        assert_eq!(id, "0Afgw000001Gg4LCAS");
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "deployRecentValidation");
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<deployRecentValidation {NAMESPACE}><validationID>0Afgw000001GYgOCAW\
                 </validationID></deployRecentValidation>"
            )
        );
    }

    #[tokio::test]
    async fn deploy_recent_validation_of_an_unknown_id_is_a_fault() {
        let (client, _) = plain_client(500, recorded!("deploy-recent-validation-unknown"));
        let error = client.deploy_recent_validation("0Af").await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "SOAP Fault: sf:UNKNOWN_EXCEPTION - UNKNOWN_EXCEPTION: invalid parameter value"
        );
    }
}

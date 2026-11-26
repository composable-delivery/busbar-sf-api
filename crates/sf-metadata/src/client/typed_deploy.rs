use crate::error::Result;
use crate::typed_deploy::{
    check_deploy_status_body, deploy_body, parse_check_deploy_status_response,
    parse_deploy_response, AsyncResult, DeployOptions, DeployResult,
};

impl super::MetadataClient {
    /// Start a deployment of `archive` with the generated
    /// [`typed_deploy::DeployOptions`](DeployOptions).
    ///
    /// [`deploy`](Self::deploy) is the same operation with the hand-written
    /// [`crate::DeployOptions`], available without the `typed` feature.
    ///
    /// Returns the [`AsyncResult`] of the `deploy` call; its `id` names the
    /// deployment for [`deploy_status`](Self::deploy_status).
    pub async fn deploy_archive(
        &self,
        archive: &[u8],
        options: &DeployOptions,
    ) -> Result<AsyncResult> {
        let body = deploy_body(archive, options)?;
        let response = self.call("deploy", &body).await?;
        parse_deploy_response(&response)
    }

    /// Read the state of the deployment `id` as the generated
    /// [`typed_deploy::DeployResult`](DeployResult).
    ///
    /// [`check_deploy_status`](Self::check_deploy_status) is the same operation
    /// read into the hand-written [`crate::DeployResult`], available without
    /// the `typed` feature.
    pub async fn deploy_status(&self, id: &str, include_details: bool) -> Result<DeployResult> {
        let body = check_deploy_status_body(id, include_details);
        let response = self.call("checkDeployStatus", &body).await?;
        parse_check_deploy_status_response(&response)
    }
}

#[cfg(test)]
mod tests {
    use busbar_sf_types::metadata::metadata_api::DeployStatus;

    use super::super::tests::{body_text, plain_client};

    const VALIDATE_FINAL: &str =
        include_str!("../../tests/fixtures/deploy/validate-with-tests-final.xml");
    const VALIDATE_DEPLOY: &str =
        include_str!("../../tests/fixtures/deploy/validate-with-tests-deploy.xml");

    #[tokio::test]
    async fn deploy_status_sends_the_operation_and_parses_the_reply() {
        let (client, seen) = plain_client(200, VALIDATE_FINAL);

        let result = client
            .deploy_status("0Af000000000001AAA", true)
            .await
            .unwrap();

        assert_eq!(result.status, DeployStatus::Succeeded);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(body_text(&seen[0]).contains("<checkDeployStatus"));
        assert_eq!(seen[0].headers()["soapaction"], "checkDeployStatus");
    }

    #[tokio::test]
    async fn deploy_archive_sends_the_operation_and_parses_the_reply() {
        let (client, seen) = plain_client(200, VALIDATE_DEPLOY);

        let result = client
            .deploy_archive(b"archive", &Default::default())
            .await
            .unwrap();

        assert_eq!(result.id, "0Af000000000001AAA");
        let seen = seen.lock().unwrap();
        assert!(body_text(&seen[0]).contains("<deploy "));
        assert_eq!(seen[0].headers()["soapaction"], "deploy");
    }
}

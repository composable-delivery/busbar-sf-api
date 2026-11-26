use busbar_sf_types::traits::MetadataType;

use crate::component_archive::ComponentArchive;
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

    /// Start a deployment of one typed metadata component.
    ///
    /// The same as [`deploy_components`](Self::deploy_components) with one component.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`deploy_components`](Self::deploy_components).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_metadata::typed_deploy::DeployOptions;
    /// use busbar_sf_metadata::MetadataClient;
    /// use busbar_sf_types::metadata::integration::RemoteSiteSetting;
    ///
    /// # async fn example(client: MetadataClient) -> Result<(), busbar_sf_metadata::Error> {
    /// let site = RemoteSiteSetting {
    ///     full_name: Some("Billing".to_string()),
    ///     is_active: true,
    ///     url: "https://billing.example.com".to_string(),
    ///     ..RemoteSiteSetting::default()
    /// };
    ///
    /// let started = client
    ///     .deploy_component(&site, &DeployOptions::default())
    ///     .await?;
    /// let result = client.deploy_status(&started.id, true).await?;
    /// println!("{:?}", result.status);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn deploy_component<T: MetadataType>(
        &self,
        component: &T,
        options: &DeployOptions,
    ) -> Result<AsyncResult> {
        self.deploy_components(std::slice::from_ref(component), options)
            .await
    }

    /// Start a deployment of typed metadata components of one type.
    ///
    /// The components are written to a [`ComponentArchive`] whose manifest states this
    /// client's [`api_version`](Self::api_version), and the archive is sent as
    /// [`deploy_component_archive`](Self::deploy_component_archive) sends it. Components of
    /// several types are added to a [`ComponentArchive`] by the caller.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`ComponentArchive::add`] and [`ComponentArchive::to_zip`]
    /// before anything is sent, so no components, a component without a `fullName` and a type
    /// that is not one XML file are refused without a request. Returns the errors of
    /// [`deploy_archive`](Self::deploy_archive) after that.
    pub async fn deploy_components<T: MetadataType>(
        &self,
        components: &[T],
        options: &DeployOptions,
    ) -> Result<AsyncResult> {
        let mut archive = ComponentArchive::new(self.api_version());
        archive.add_all(components)?;
        self.deploy_component_archive(&archive, options).await
    }

    /// Start a deployment of the typed metadata components of `archive`.
    ///
    /// The files of a [`ComponentArchive`] are at the root of the zip file, so the request is
    /// sent with `singlePackage` true, whatever `options` holds for it. Every other option is
    /// sent as given.
    ///
    /// Returns the [`AsyncResult`] of the `deploy` call; its `id` names the deployment for
    /// [`deploy_status`](Self::deploy_status).
    ///
    /// # Errors
    ///
    /// Returns the errors of [`ComponentArchive::to_zip`] before anything is sent, and the
    /// errors of [`deploy_archive`](Self::deploy_archive) after that.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_metadata::typed_deploy::DeployOptions;
    /// use busbar_sf_metadata::{ComponentArchive, MetadataClient};
    /// use busbar_sf_types::metadata::custommetadata::{CustomLabel, CustomLabels};
    /// use busbar_sf_types::metadata::integration::RemoteSiteSetting;
    ///
    /// # async fn example(client: MetadataClient) -> Result<(), busbar_sf_metadata::Error> {
    /// let labels = CustomLabels {
    ///     labels: vec![CustomLabel {
    ///         full_name: Some("Greeting".to_string()),
    ///         language: "en_US".to_string(),
    ///         short_description: "Greeting".to_string(),
    ///         value: "Hello".to_string(),
    ///         ..CustomLabel::default()
    ///     }],
    ///     ..CustomLabels::default()
    /// };
    /// let site = RemoteSiteSetting {
    ///     full_name: Some("Billing".to_string()),
    ///     is_active: true,
    ///     url: "https://billing.example.com".to_string(),
    ///     ..RemoteSiteSetting::default()
    /// };
    ///
    /// let mut archive = ComponentArchive::new(client.api_version());
    /// archive.add(&labels)?.add(&site)?;
    /// let options = DeployOptions {
    ///     check_only: true,
    ///     ..DeployOptions::default()
    /// };
    /// let started = client.deploy_component_archive(&archive, &options).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn deploy_component_archive(
        &self,
        archive: &ComponentArchive,
        options: &DeployOptions,
    ) -> Result<AsyncResult> {
        let zip = archive.to_zip()?;
        let options = DeployOptions {
            single_package: true,
            ..options.clone()
        };
        self.deploy_archive(&zip, &options).await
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
    use base64::{engine::general_purpose, Engine as _};
    use busbar_sf_types::metadata::apex::ApexClass;
    use busbar_sf_types::metadata::integration::RemoteSiteSetting;
    use busbar_sf_types::metadata::metadata_api::DeployStatus;

    use super::super::tests::{body_text, plain_client};
    use super::*;
    use crate::error::{ErrorKind, UnsupportedComponent};

    const VALIDATE_FINAL: &str =
        include_str!("../../tests/fixtures/deploy/validate-with-tests-final.xml");
    const VALIDATE_DEPLOY: &str =
        include_str!("../../tests/fixtures/deploy/validate-with-tests-deploy.xml");

    fn site(name: &str) -> RemoteSiteSetting {
        RemoteSiteSetting {
            full_name: Some(name.to_string()),
            is_active: true,
            url: "https://example.com".to_string(),
            ..RemoteSiteSetting::default()
        }
    }

    /// The bytes the `ZipFile` element of the `deploy` request `body` holds.
    fn sent_archive(body: &str) -> Vec<u8> {
        let (_, rest) = body.split_once("<ZipFile>").unwrap();
        let (encoded, _) = rest.split_once("</ZipFile>").unwrap();
        general_purpose::STANDARD.decode(encoded).unwrap()
    }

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

    #[tokio::test]
    async fn deploy_components_sends_the_archive_of_the_components_as_a_single_package() {
        let (client, seen) = plain_client(200, VALIDATE_DEPLOY);
        let components = [site("Alpha"), site("Beta")];
        let options = DeployOptions {
            check_only: true,
            ..DeployOptions::default()
        };
        assert!(!options.single_package);

        let result = client
            .deploy_components(&components, &options)
            .await
            .unwrap();

        assert_eq!(result.id, "0Af000000000001AAA");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        let body = body_text(&seen[0]);
        assert!(body.contains("<singlePackage>true</singlePackage>"));
        assert!(body.contains("<checkOnly>true</checkOnly>"));
        let mut expected = ComponentArchive::new(client.api_version());
        expected.add_all(&components).unwrap();
        assert_eq!(sent_archive(body), expected.to_zip().unwrap());
    }

    #[tokio::test]
    async fn deploy_component_sends_the_archive_of_the_one_component() {
        let (client, seen) = plain_client(200, VALIDATE_DEPLOY);

        client
            .deploy_component(&site("Alpha"), &DeployOptions::default())
            .await
            .unwrap();

        let seen = seen.lock().unwrap();
        let mut expected = ComponentArchive::new(client.api_version());
        expected.add(&site("Alpha")).unwrap();
        assert_eq!(
            sent_archive(body_text(&seen[0])),
            expected.to_zip().unwrap()
        );
    }

    #[tokio::test]
    async fn a_refused_deployment_sends_no_request() {
        let (client, seen) = plain_client(200, VALIDATE_DEPLOY);
        let options = DeployOptions::default();

        let none: [RemoteSiteSetting; 0] = [];
        let error = client.deploy_components(&none, &options).await.unwrap_err();
        assert!(matches!(error.kind, ErrorKind::NoComponents), "{error:?}");

        let class = ApexClass {
            full_name: Some("Billing".to_string()),
            ..ApexClass::default()
        };
        let error = client.deploy_component(&class, &options).await.unwrap_err();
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

        assert!(seen.lock().unwrap().is_empty());
    }
}

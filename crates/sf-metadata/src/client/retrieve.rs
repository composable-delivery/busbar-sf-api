use busbar_sf_client::security::xml;
use std::time::Duration;
use tokio::time::sleep;

use crate::error::{Error, ErrorKind, Result};
use crate::retrieve::{PackageManifest, RetrieveResult};

impl super::MetadataClient {
    /// Start a retrieve operation for unpackaged metadata.
    ///
    /// Use a `PackageManifest` to safely specify what to retrieve.
    /// All values are properly XML-escaped to prevent injection attacks.
    ///
    /// The org returns the metadata as it is at the manifest's `version`, which may be any
    /// version the org supports. The request itself is sent to the endpoint of
    /// [`API_VERSION`](crate::API_VERSION).
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use busbar_sf_metadata::{API_VERSION, MetadataClient, PackageManifest};
    ///
    /// let manifest = PackageManifest::new(API_VERSION)
    ///     .add_type("ApexClass", vec!["*".to_string()])
    ///     .add_type("ApexTrigger", vec!["*".to_string()]);
    ///
    /// let async_id = client.retrieve_unpackaged(&manifest).await?;
    /// ```
    pub async fn retrieve_unpackaged(&self, manifest: &PackageManifest) -> Result<String> {
        let package_xml = manifest.to_xml();

        let body = format!(
            r#"<retrieve xmlns="http://soap.sforce.com/2006/04/metadata">
      <retrieveRequest>
        <apiVersion>{api_version}</apiVersion>
        <unpackaged>
          {package_xml}
        </unpackaged>
      </retrieveRequest>
    </retrieve>"#,
            api_version = xml::escape(&manifest.version),
            package_xml = package_xml,
        );

        let response_text = self.call("retrieve", &body).await?;

        self.extract_element(&response_text, "id").ok_or_else(|| {
            Error::new(ErrorKind::InvalidResponse(
                "No async process ID in retrieve response".to_string(),
            ))
        })
    }

    /// Start a retrieve operation for the components of a package the org holds, named by
    /// `package_name`.
    ///
    /// The package is any package of that name in the org: a managed package, or an unmanaged
    /// package created in the org or by a deployment whose `package.xml` states the name in
    /// its `fullName` element.
    pub async fn retrieve_packaged(&self, package_name: &str) -> Result<String> {
        let body = format!(
            r#"<retrieve xmlns="http://soap.sforce.com/2006/04/metadata">
      <retrieveRequest>
        <apiVersion>{api_version}</apiVersion>
        <packageNames>{package_name}</packageNames>
      </retrieveRequest>
    </retrieve>"#,
            api_version = self.api_version(),
            package_name = xml::escape(package_name),
        );

        let response_text = self.call("retrieve", &body).await?;

        self.extract_element(&response_text, "id").ok_or_else(|| {
            Error::new(ErrorKind::InvalidResponse(
                "No async process ID in retrieve response".to_string(),
            ))
        })
    }

    /// Check the status of a retrieve operation.
    pub async fn check_retrieve_status(
        &self,
        async_process_id: &str,
        include_zip: bool,
    ) -> Result<RetrieveResult> {
        let body = format!(
            r#"<checkRetrieveStatus xmlns="http://soap.sforce.com/2006/04/metadata">
      <asyncProcessId>{process_id}</asyncProcessId>
      <includeZip>{include_zip}</includeZip>
    </checkRetrieveStatus>"#,
            process_id = xml::escape(async_process_id),
            include_zip = include_zip,
        );

        let response_text = self.call("checkRetrieveStatus", &body).await?;

        self.parse_retrieve_result(&response_text)
    }

    /// Poll for retrieve completion with timeout.
    pub async fn poll_retrieve_status(
        &self,
        async_process_id: &str,
        timeout: Duration,
        poll_interval: Duration,
    ) -> Result<RetrieveResult> {
        let start = tokio::time::Instant::now();

        loop {
            if start.elapsed() > timeout {
                return Err(Error::new(ErrorKind::Timeout));
            }

            let result = self.check_retrieve_status(async_process_id, true).await?;

            if result.done {
                if result.success {
                    return Ok(result);
                } else {
                    return Err(Error::new(ErrorKind::RetrieveFailed(
                        result
                            .error_message
                            .unwrap_or_else(|| "Unknown error".to_string()),
                    )));
                }
            }

            sleep(poll_interval).await;
        }
    }

    /// Retrieve and wait for completion.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use busbar_sf_metadata::{API_VERSION, MetadataClient, PackageManifest};
    /// use std::time::Duration;
    ///
    /// let manifest = PackageManifest::new(API_VERSION)
    ///     .add_type("ApexClass", vec!["*".to_string()]);
    ///
    /// let result = client.retrieve_unpackaged_and_wait(
    ///     &manifest,
    ///     Duration::from_secs(600),
    ///     Duration::from_secs(5),
    /// ).await?;
    /// ```
    pub async fn retrieve_unpackaged_and_wait(
        &self,
        manifest: &PackageManifest,
        timeout: Duration,
        poll_interval: Duration,
    ) -> Result<RetrieveResult> {
        let async_id = self.retrieve_unpackaged(manifest).await?;
        self.poll_retrieve_status(&async_id, timeout, poll_interval)
            .await
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use super::super::tests::{body_text, plain_client};

    #[tokio::test]
    async fn test_retrieve_element_declares_the_metadata_namespace() {
        let (client, seen) = plain_client(200, "<id>09S000000000001</id>");
        let id = client.retrieve_packaged("MyPackage").await.unwrap();
        assert_eq!(id, "09S000000000001");
        let seen = seen.lock().unwrap();
        assert!(body_text(&seen[0])
            .contains(r#"<retrieve xmlns="http://soap.sforce.com/2006/04/metadata">"#));
    }

    #[tokio::test]
    async fn an_unpackaged_retrieve_asks_for_metadata_of_the_manifests_version() {
        let (client, seen) = plain_client(200, "<id>09S000000000001</id>");
        let manifest = crate::PackageManifest::new("60.0");
        client.retrieve_unpackaged(&manifest).await.unwrap();
        let seen = seen.lock().unwrap();
        let body = body_text(&seen[0]);
        assert!(body.contains("<apiVersion>60.0</apiVersion>"), "{body}");
        let uri = seen[0].uri().to_string();
        assert!(
            uri.ends_with(&format!("/services/Soap/m/{}", crate::API_VERSION)),
            "{uri}"
        );
    }
}

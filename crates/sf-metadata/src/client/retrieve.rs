use std::time::Duration;

use busbar_sf_types::metadata::metadata_api::{AsyncResult, RetrieveRequest, RetrieveResult};
use busbar_sf_types::packaging::packages::Package;
use busbar_sf_types::Decimal;

use super::poll;
use crate::error::{Error, ErrorKind, Result};
use crate::operations::{CheckRetrieveStatus, Retrieve};

impl super::MetadataClient {
    /// Starts the retrieve `request` describes.
    ///
    /// The org returns the metadata as it is at the request's `api_version`, which may be any
    /// version the org supports. The request itself is sent to the endpoint of
    /// [`API_VERSION`](crate::API_VERSION).
    ///
    /// Returns the [`AsyncResult`] of the call; its `id` names the retrieve for
    /// [`check_retrieve_status`](Self::check_retrieve_status).
    ///
    /// The request is sent once.
    ///
    /// # Errors
    ///
    /// Returns the errors of a call: [`ErrorKind::SoapFault`] when the org refuses it,
    /// [`ErrorKind::Client`], [`ErrorKind::Http`] and [`ErrorKind::Parse`].
    pub async fn retrieve(&self, request: &RetrieveRequest) -> Result<AsyncResult> {
        let reply = self.call(&Retrieve { request }).await?;
        Ok(reply.result)
    }

    /// Starts a retrieve of the components `manifest` lists, which are in no package.
    ///
    /// The org returns the metadata as it is at the manifest's `version`, which may be any
    /// version the org supports. The request itself is sent to the endpoint of
    /// [`API_VERSION`](crate::API_VERSION).
    ///
    /// The request is sent once.
    ///
    /// # Errors
    ///
    /// Returns an error of the kind [`ErrorKind::InvalidApiVersion`] when the manifest's
    /// `version` is not a number, before anything is sent, and the errors of
    /// [`retrieve`](Self::retrieve) after that.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_metadata::{MetadataClient, Package, PackageTypeMembers, API_VERSION};
    ///
    /// # async fn example(client: MetadataClient) -> Result<(), busbar_sf_metadata::Error> {
    /// let manifest = Package {
    ///     types: vec![PackageTypeMembers {
    ///         members: vec!["*".to_string()],
    ///         name: "ApexClass".to_string(),
    ///     }],
    ///     version: API_VERSION.to_string(),
    ///     ..Package::default()
    /// };
    /// let started = client.retrieve_unpackaged(&manifest).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn retrieve_unpackaged(&self, manifest: &Package) -> Result<AsyncResult> {
        let request = RetrieveRequest {
            api_version: api_version(&manifest.version)?,
            unpackaged: Some(manifest.clone()),
            ..RetrieveRequest::default()
        };
        self.retrieve(&request).await
    }

    /// Starts a retrieve of the components of a package the org holds, named by
    /// `package_name`.
    ///
    /// The package is any package of that name in the org: a managed package, or an unmanaged
    /// package created in the org or by a deployment whose `package.xml` states the name in
    /// its `fullName` element.
    ///
    /// The org returns the metadata as it is at `api_version`, such as `62.0`, which may be
    /// any version the org supports. The request itself is sent to the endpoint of
    /// [`API_VERSION`](crate::API_VERSION).
    ///
    /// A name the org holds no package for is not refused here: the retrieve starts, and its
    /// [`RetrieveResult`] is done without success.
    ///
    /// The request is sent once.
    ///
    /// # Errors
    ///
    /// Returns an error of the kind [`ErrorKind::InvalidApiVersion`] when `api_version` is
    /// not a number, before anything is sent, and the errors of [`retrieve`](Self::retrieve)
    /// after that.
    pub async fn retrieve_packaged(
        &self,
        package_name: &str,
        api_version: &str,
    ) -> Result<AsyncResult> {
        let request = RetrieveRequest {
            api_version: self::api_version(api_version)?,
            package_names: vec![package_name.to_owned()],
            ..RetrieveRequest::default()
        };
        self.retrieve(&request).await
    }

    /// Reads the state of the retrieve `async_process_id`.
    ///
    /// With `include_zip`, the `zip_file` of a retrieve that is done with success holds the
    /// zip file as base64 text.
    ///
    /// The request is sent once.
    ///
    /// # Errors
    ///
    /// Returns the errors of a call; an id the org does not know is an
    /// [`ErrorKind::SoapFault`].
    pub async fn check_retrieve_status(
        &self,
        async_process_id: &str,
        include_zip: bool,
    ) -> Result<RetrieveResult> {
        let reply = self
            .call(&CheckRetrieveStatus {
                async_process_id,
                include_zip,
            })
            .await?;
        Ok(reply.result)
    }

    /// Reads the state of the retrieve `async_process_id`, with its zip file, every
    /// `poll_interval` until it is done.
    ///
    /// A read that fails in the transport, by a connection failure or a request timeout, does
    /// not end the wait: the state is read again after `poll_interval`.
    ///
    /// Each read of the state is sent once.
    ///
    /// # Errors
    ///
    /// Returns an error of the kind
    ///
    /// - [`ErrorKind::RetrieveFailed`], which holds the result, when the retrieve is done
    ///   without success,
    /// - [`ErrorKind::Timeout`], which names `async_process_id`, when the retrieve is not
    ///   done after `timeout`; its source is the error of the last read when that read failed
    ///   in the transport,
    /// - any other error of [`check_retrieve_status`](Self::check_retrieve_status), such as
    ///   [`ErrorKind::SoapFault`], at the first read that returns it.
    pub async fn poll_retrieve_status(
        &self,
        async_process_id: &str,
        timeout: Duration,
        poll_interval: Duration,
    ) -> Result<RetrieveResult> {
        let result = poll::until_done(
            async_process_id,
            timeout,
            poll_interval,
            || self.check_retrieve_status(async_process_id, true),
            |result: &RetrieveResult| result.done,
        )
        .await?;
        if result.success {
            Ok(result)
        } else {
            Err(Error::new(ErrorKind::RetrieveFailed {
                result: Box::new(result),
            }))
        }
    }

    /// Starts a retrieve of the components `manifest` lists and waits until it is done.
    ///
    /// The request that starts the retrieve is sent once, and so is each read of the state.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`retrieve_unpackaged`](Self::retrieve_unpackaged) when the
    /// retrieve does not start.
    ///
    /// Once it has started, every error names the retrieve: [`Error::async_process_id`]
    /// returns its id. The error is of the kind [`ErrorKind::RetrieveFailed`] or
    /// [`ErrorKind::Timeout`] as [`poll_retrieve_status`](Self::poll_retrieve_status) returns
    /// them, or [`ErrorKind::StatusNotRead`], whose source is any other error of
    /// [`poll_retrieve_status`](Self::poll_retrieve_status).
    pub async fn retrieve_unpackaged_and_wait(
        &self,
        manifest: &Package,
        timeout: Duration,
        poll_interval: Duration,
    ) -> Result<RetrieveResult> {
        let started = self.retrieve_unpackaged(manifest).await?;
        self.poll_retrieve_status(&started.id, timeout, poll_interval)
            .await
            .map_err(|error| error.of_process(&started.id))
    }
}

/// Reads `text`, such as `62.0`, as the `apiVersion` of a retrieve request.
fn api_version(text: &str) -> Result<Decimal> {
    text.parse()
        .map_err(|_| Error::new(ErrorKind::InvalidApiVersion(text.to_owned())))
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use std::time::Duration;

    use busbar_sf_types::metadata::metadata_api::{
        AsyncRequestState, ManageableState, RetrieveStatus, StatusCode,
    };
    use busbar_sf_types::packaging::packages::{Package, PackageTypeMembers};

    use super::super::tests::{operation_text, plain_client, recorded, scripted_client, Answer};
    use crate::error::{Error, ErrorKind};
    use crate::API_VERSION;

    const NAMESPACE: &str = r#"xmlns="http://soap.sforce.com/2006/04/metadata""#;

    fn manifest(version: &str) -> Package {
        Package {
            types: vec![
                PackageTypeMembers {
                    members: vec!["standard__Sales".to_string()],
                    name: "CustomApplication".to_string(),
                },
                PackageTypeMembers {
                    members: vec!["*".to_string(), "A&B".to_string()],
                    name: "Role".to_string(),
                },
            ],
            version: version.to_string(),
            ..Package::default()
        }
    }

    #[tokio::test]
    async fn an_unpackaged_retrieve_asks_for_metadata_of_the_manifests_version() {
        let (client, seen) = plain_client(200, recorded!("retrieve-unpackaged"));

        let started = client.retrieve_unpackaged(&manifest("60.0")).await.unwrap();

        assert_eq!(started.id, "09Sgw000000oB3WEAU");
        assert_eq!(started.state, AsyncRequestState::Queued);
        assert!(!started.done);
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "retrieve");
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<retrieve {NAMESPACE}><retrieveRequest><apiVersion>60.0</apiVersion>\
                 <singlePackage>false</singlePackage><unpackaged>\
                 <types><members>standard__Sales</members><name>CustomApplication</name></types>\
                 <types><members>*</members><members>A&amp;B</members><name>Role</name></types>\
                 <version>60.0</version></unpackaged></retrieveRequest></retrieve>"
            )
        );
        let uri = seen[0].uri().to_string();
        assert!(
            uri.ends_with(&format!("/services/Soap/m/{API_VERSION}")),
            "{uri}"
        );
    }

    #[tokio::test]
    async fn a_packaged_retrieve_names_the_package_and_asks_for_the_given_version() {
        let (client, seen) = plain_client(200, recorded!("retrieve-packaged-unknown"));

        let started = client
            .retrieve_packaged("My <Package>", "59.0")
            .await
            .unwrap();

        // The org starts the retrieve of a package it does not hold.
        assert_eq!(started.id, "09Sgw000000oAnPEAU");
        assert_eq!(started.state, AsyncRequestState::Queued);
        let seen = seen.lock().unwrap();
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<retrieve {NAMESPACE}><retrieveRequest><apiVersion>59.0</apiVersion>\
                 <packageNames>My &lt;Package&gt;</packageNames>\
                 <singlePackage>false</singlePackage></retrieveRequest></retrieve>"
            )
        );
        let uri = seen[0].uri().to_string();
        assert!(
            uri.ends_with(&format!("/services/Soap/m/{API_VERSION}")),
            "{uri}"
        );
    }

    #[tokio::test]
    async fn a_version_that_is_not_a_number_is_refused_before_anything_is_sent() {
        let (client, seen) = plain_client(200, recorded!("retrieve-unpackaged"));

        let error = client
            .retrieve_unpackaged(&manifest("latest"))
            .await
            .unwrap_err();
        assert!(
            matches!(&error.kind, ErrorKind::InvalidApiVersion(version) if version == "latest"),
            "{error:?}"
        );
        let error = client.retrieve_packaged("P", "").await.unwrap_err();
        assert!(
            matches!(error.kind, ErrorKind::InvalidApiVersion(_)),
            "{error:?}"
        );

        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_retrieve_with_a_missing_member_starts() {
        let (client, _) = plain_client(200, recorded!("retrieve-unpackaged-with-missing-member"));
        let started = client.retrieve_unpackaged(&manifest("68.0")).await.unwrap();
        assert_eq!(started.id, "09Sgw000000oEUPEA2");
    }

    #[tokio::test]
    async fn check_retrieve_status_sends_the_id_and_reads_the_files_and_the_zip() {
        for body in [
            recorded!("check-retrieve-status-unpackaged"),
            recorded!("check-retrieve-status-unpackaged-first"),
        ] {
            let (client, seen) = plain_client(200, body);

            let result = client
                .check_retrieve_status("09Sgw000000oB3WEAU", true)
                .await
                .unwrap();

            assert_eq!(result.id, "09Sgw000000oB3WEAU");
            assert!(result.done);
            assert!(result.success);
            assert_eq!(result.status, RetrieveStatus::Succeeded);
            assert_eq!(result.error_message, None);
            assert!(result.messages.is_empty());
            // The base64 text of a zip file starts with the letters of its `PK` signature.
            assert!(result.zip_file.starts_with("UEsDBBQACAgIAGgkg10"));

            let files = &result.file_properties;
            assert_eq!(files.len(), 3);
            assert_eq!(
                files[0].file_name,
                "unpackaged/roles/SVP_Customer_Experience.role"
            );
            assert_eq!(files[0].full_name, "SVP_Customer_Experience");
            assert_eq!(files[0].r#type, "Role");
            assert_eq!(files[0].id, "00Egw000001jvq3EAA");
            assert_eq!(files[0].created_by_id, "");
            assert_eq!(files[0].manageable_state, None);
            assert_eq!(files[1].r#type, "CustomApplication");
            assert_eq!(files[1].manageable_state, Some(ManageableState::Unmanaged));
            assert_eq!(files[1].created_by_name, "User User");
            assert_eq!(files[2].file_name, "unpackaged/package.xml");
            assert_eq!(files[2].id, "");

            let seen = seen.lock().unwrap();
            assert_eq!(seen[0].headers()["soapaction"], "checkRetrieveStatus");
            assert_eq!(
                operation_text(&seen[0]),
                format!(
                    "<checkRetrieveStatus {NAMESPACE}>\
                     <asyncProcessId>09Sgw000000oB3WEAU</asyncProcessId>\
                     <includeZip>true</includeZip></checkRetrieveStatus>"
                )
            );
        }
    }

    #[tokio::test]
    async fn a_missing_member_is_a_message_of_a_retrieve_that_succeeded() {
        for body in [
            recorded!("check-retrieve-status-unpackaged-with-missing-member"),
            recorded!("check-retrieve-status-unpackaged-with-missing-member-first"),
        ] {
            let (client, _) = plain_client(200, body);
            let result = client.check_retrieve_status("09S", true).await.unwrap();

            assert_eq!(result.id, "09Sgw000000oEUPEA2");
            assert!(result.success);
            assert_eq!(result.status, RetrieveStatus::Succeeded);
            assert_eq!(result.file_properties.len(), 2);
            assert_eq!(result.messages.len(), 1);
            assert_eq!(result.messages[0].file_name, "unpackaged/package.xml");
            assert_eq!(
                result.messages[0].problem,
                "Entity of type 'ApexClass' named 'RecordedNoSuchClass' cannot be found"
            );
        }
    }

    #[tokio::test]
    async fn a_retrieve_of_an_unknown_package_is_done_without_success_and_without_a_zip() {
        for body in [
            recorded!("check-retrieve-status-packaged-unknown"),
            recorded!("check-retrieve-status-packaged-unknown-first"),
        ] {
            let (client, _) = plain_client(200, body);
            let result = client.check_retrieve_status("09S", true).await.unwrap();

            assert_eq!(result.id, "09Sgw000000oAnPEAU");
            assert!(result.done);
            assert!(!result.success);
            assert_eq!(result.status, RetrieveStatus::Failed);
            assert_eq!(result.error_status_code, Some(StatusCode::UNKNOWNEXCEPTION));
            assert_eq!(
                result.error_message.as_deref(),
                Some("INVALID_CROSS_REFERENCE_KEY: No package named 'RecordedNoSuchPackage' found")
            );
            assert_eq!(result.zip_file, "");
            assert!(result.file_properties.is_empty());
        }
    }

    #[tokio::test]
    async fn polling_a_failed_retrieve_is_an_error_that_holds_the_result() {
        let (client, _) = plain_client(200, recorded!("check-retrieve-status-packaged-unknown"));
        let error = client
            .poll_retrieve_status("09S", Duration::from_secs(5), Duration::from_millis(1))
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "retrieve Failed: UNKNOWN_EXCEPTION: INVALID_CROSS_REFERENCE_KEY: No package named \
             'RecordedNoSuchPackage' found"
        );
        match error.kind {
            ErrorKind::RetrieveFailed { result } => assert_eq!(result.id, "09Sgw000000oAnPEAU"),
            other => panic!("expected RetrieveFailed, got {other:?}"),
        }
    }

    const SHORT: Duration = Duration::from_millis(40);
    const OFTEN: Duration = Duration::from_millis(1);
    const STARTED: Answer = Answer::Reply(200, recorded!("retrieve-unpackaged"));
    const STARTED_ID: &str = "09Sgw000000oB3WEAU";
    const SUCCEEDED: Answer = Answer::Reply(200, recorded!("check-retrieve-status-unpackaged"));
    const UNKNOWN_ID: Answer = Answer::Reply(500, recorded!("check-retrieve-status-unknown"));

    /// The error that is the source of `error`.
    fn source_of(error: &Error) -> &Error {
        std::error::Error::source(error)
            .expect("the error has a source")
            .downcast_ref()
            .expect("the source is an error of this crate")
    }

    #[tokio::test]
    async fn a_read_that_fails_in_the_transport_does_not_end_the_poll() {
        let (client, seen) = scripted_client(&[
            Answer::ConnectionFailure,
            Answer::ConnectionFailure,
            SUCCEEDED,
        ]);
        let result = client
            .poll_retrieve_status("09S", Duration::from_secs(5), OFTEN)
            .await
            .unwrap();
        assert!(result.success);
        assert_eq!(seen.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn a_poll_whose_reads_fail_in_the_transport_times_out_naming_the_retrieve() {
        let (client, seen) = scripted_client(&[Answer::ConnectionFailure]);
        let error = client
            .poll_retrieve_status("09S000000000001", SHORT, OFTEN)
            .await
            .unwrap_err();

        assert!(
            matches!(
                &error.kind,
                ErrorKind::Timeout { async_process_id, timeout }
                    if async_process_id == "09S000000000001" && *timeout == SHORT
            ),
            "{error:?}"
        );
        assert_eq!(error.async_process_id(), Some("09S000000000001"));
        let source = source_of(&error);
        assert!(matches!(source.kind, ErrorKind::Client(_)), "{source:?}");
        assert!(seen.lock().unwrap().len() > 1);
    }

    #[tokio::test]
    async fn a_fault_ends_the_poll_at_once() {
        let (client, seen) = scripted_client(&[Answer::ConnectionFailure, UNKNOWN_ID, SUCCEEDED]);
        let error = client
            .poll_retrieve_status("09S", Duration::from_secs(5), OFTEN)
            .await
            .unwrap_err();
        assert!(matches!(error.kind, ErrorKind::SoapFault(_)), "{error:?}");
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn retrieve_and_wait_names_the_started_retrieve_in_a_timeout() {
        let (client, _) = scripted_client(&[STARTED, Answer::ConnectionFailure]);
        let error = client
            .retrieve_unpackaged_and_wait(&manifest("68.0"), SHORT, OFTEN)
            .await
            .unwrap_err();
        assert!(matches!(error.kind, ErrorKind::Timeout { .. }), "{error:?}");
        assert_eq!(error.async_process_id(), Some(STARTED_ID));
        assert_eq!(
            error.to_string(),
            "the asynchronous process 09Sgw000000oB3WEAU was not done after 40ms"
        );
    }

    #[tokio::test]
    async fn retrieve_and_wait_names_the_started_retrieve_when_its_status_is_not_read() {
        let (client, _) = scripted_client(&[STARTED, UNKNOWN_ID]);
        let error = client
            .retrieve_unpackaged_and_wait(&manifest("68.0"), Duration::from_secs(5), OFTEN)
            .await
            .unwrap_err();

        assert!(
            matches!(
                &error.kind,
                ErrorKind::StatusNotRead { async_process_id, .. } if async_process_id == STARTED_ID
            ),
            "{error:?}"
        );
        assert_eq!(error.async_process_id(), Some(STARTED_ID));
        assert_eq!(
            error.to_string(),
            "the status of the asynchronous process 09Sgw000000oB3WEAU was not read: SOAP Fault: \
             sf:UNKNOWN_EXCEPTION - UNKNOWN_EXCEPTION: invalid parameter value"
        );
        let source = source_of(&error);
        assert!(matches!(source.kind, ErrorKind::SoapFault(_)), "{source:?}");
    }

    #[tokio::test]
    async fn retrieve_and_wait_returns_a_failed_retrieve_as_the_error_that_holds_its_result() {
        let (client, _) = scripted_client(&[
            STARTED,
            Answer::Reply(200, recorded!("check-retrieve-status-packaged-unknown")),
        ]);
        let error = client
            .retrieve_unpackaged_and_wait(&manifest("68.0"), Duration::from_secs(5), OFTEN)
            .await
            .unwrap_err();
        assert!(
            matches!(error.kind, ErrorKind::RetrieveFailed { .. }),
            "{error:?}"
        );
        assert_eq!(error.async_process_id(), Some("09Sgw000000oAnPEAU"));
    }

    #[tokio::test]
    async fn an_unknown_retrieve_id_is_a_fault() {
        let (client, _) = plain_client(500, recorded!("check-retrieve-status-unknown"));
        let error = client.check_retrieve_status("09S", true).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "SOAP Fault: sf:UNKNOWN_EXCEPTION - UNKNOWN_EXCEPTION: invalid parameter value"
        );
    }
}

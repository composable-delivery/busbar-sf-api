use busbar_sf_types::metadata::metadata_api::{DeleteResult, SaveResult, UpsertResult};
use busbar_sf_types::traits::MetadataType;

use crate::error::{Error, ErrorKind, Result, MAX_COMPONENTS_PER_CALL};
use crate::operations::{
    Component, CreateMetadata, DeleteMetadata, ReadMetadata, RenameMetadata, UpdateMetadata,
    UpsertMetadata,
};

impl super::MetadataClient {
    /// Creates `components` in the org, in one call that takes effect at once.
    ///
    /// Each component is sent as its type `T` serializes, with the type's name in `xsi:type`.
    /// The results are in the order of `components`; a component the org refuses has
    /// `success` false and the org's `errors`, and does not stop the others. No components is
    /// no call and no results.
    ///
    /// The request is sent once.
    ///
    /// # Errors
    ///
    /// Returns an error of the kind [`ErrorKind::TooManyComponents`] for more than ten
    /// components, and [`ErrorKind::RequestNotSerialized`] when a component does not
    /// serialize, both before anything is sent. Returns the errors of a call after that:
    /// [`ErrorKind::SoapFault`], [`ErrorKind::Client`], [`ErrorKind::Http`] and
    /// [`ErrorKind::Parse`].
    ///
    /// # Examples
    ///
    /// ```no_run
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
    /// for result in client.create_metadata(&[site]).await? {
    ///     println!("{}: {}", result.full_name, result.success);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn create_metadata<T: MetadataType>(
        &self,
        components: &[T],
    ) -> Result<Vec<SaveResult>> {
        if components.is_empty() {
            return Ok(Vec::new());
        }
        let metadata = in_one_call(components)?;
        Ok(self.call(&CreateMetadata { metadata }).await?.result)
    }

    /// Reads the components of the type `T` named by `full_names`.
    ///
    /// The result has one item for each `records` element of the reply, in the reply's order.
    /// The org sends one element for each name, in the order of `full_names`, and the element
    /// of a name it holds no component of the type for is empty with `xsi:nil`: that item is
    /// `None`, and every other item is the component.
    ///
    /// The result is as long as the reply's `records`, whatever the length of `full_names`.
    /// When the org sends fewer elements than names, the result is that much shorter, and
    /// nothing in it says which names have no element, so an item is the component of the
    /// name at its index only when the lengths are equal; the `full_name` of a component
    /// states its own name.
    ///
    /// No names is no call and no items.
    ///
    /// The request is sent again, as the client's [`RetryConfig`](busbar_sf_client::RetryConfig)
    /// allows, after HTTP 429, 502, 503 and 504 and when no answer came. It is not sent again after
    /// a SOAP fault. When no answer came, [`Error::sends`](crate::Error::sends) is the number of times
    /// it was sent.
    ///
    /// # Errors
    ///
    /// Returns an error of the kind [`ErrorKind::TooManyComponents`] for more than ten names,
    /// before anything is sent. Returns the errors of a call after that:
    /// [`ErrorKind::SoapFault`], [`ErrorKind::Client`], [`ErrorKind::Http`], and
    /// [`ErrorKind::Parse`] when a `records` element states another type than `T`'s in its
    /// `xsi:type` attribute, states none, or holds content that is not valid for `T`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_metadata::MetadataClient;
    /// use busbar_sf_types::metadata::integration::RemoteSiteSetting;
    ///
    /// # async fn example(client: MetadataClient) -> Result<(), busbar_sf_metadata::Error> {
    /// let sites: Vec<Option<RemoteSiteSetting>> = client.read_metadata(&["Billing"]).await?;
    /// if let Some(site) = &sites[0] {
    ///     println!("{}", site.url);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn read_metadata<T: MetadataType>(
        &self,
        full_names: &[&str],
    ) -> Result<Vec<Option<T>>> {
        if full_names.is_empty() {
            return Ok(Vec::new());
        }
        at_most_one_call(full_names.len())?;
        let reply = self.call(&ReadMetadata::<T>::new(full_names)).await?;
        Ok(reply.result.records)
    }

    /// Updates `components`, which the org holds already, in one call that takes effect at
    /// once.
    ///
    /// The results are in the order of `components`, as those of
    /// [`create_metadata`](Self::create_metadata) are; a component the org does not hold has
    /// `success` false.
    ///
    /// The request is sent once.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`create_metadata`](Self::create_metadata).
    pub async fn update_metadata<T: MetadataType>(
        &self,
        components: &[T],
    ) -> Result<Vec<SaveResult>> {
        if components.is_empty() {
            return Ok(Vec::new());
        }
        let metadata = in_one_call(components)?;
        Ok(self.call(&UpdateMetadata { metadata }).await?.result)
    }

    /// Creates each of `components` the org does not hold and updates each it does, in one
    /// call that takes effect at once.
    ///
    /// The results are in the order of `components`; `created` of each says which was done.
    ///
    /// The request is sent once.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`create_metadata`](Self::create_metadata).
    pub async fn upsert_metadata<T: MetadataType>(
        &self,
        components: &[T],
    ) -> Result<Vec<UpsertResult>> {
        if components.is_empty() {
            return Ok(Vec::new());
        }
        let metadata = in_one_call(components)?;
        Ok(self.call(&UpsertMetadata { metadata }).await?.result)
    }

    /// Deletes the components of the type `metadata_type` named by `full_names`, in one call
    /// that takes effect at once.
    ///
    /// The results are in the order of `full_names`; a name the org holds no component for
    /// has `success` false. No names is no call and no results.
    ///
    /// The request is sent once.
    ///
    /// # Errors
    ///
    /// Returns an error of the kind [`ErrorKind::TooManyComponents`] for more than ten names,
    /// before anything is sent, and the errors of a call after that.
    pub async fn delete_metadata(
        &self,
        metadata_type: &str,
        full_names: &[&str],
    ) -> Result<Vec<DeleteResult>> {
        if full_names.is_empty() {
            return Ok(Vec::new());
        }
        at_most_one_call(full_names.len())?;
        let reply = self
            .call(&DeleteMetadata {
                metadata_type,
                full_names,
            })
            .await?;
        Ok(reply.result)
    }

    /// Renames the component `old_full_name` of the type `metadata_type` to `new_full_name`.
    ///
    /// The request is sent once.
    ///
    /// # Errors
    ///
    /// Returns the errors of a call; a name the org holds no component for is an
    /// [`ErrorKind::SoapFault`].
    pub async fn rename_metadata(
        &self,
        metadata_type: &str,
        old_full_name: &str,
        new_full_name: &str,
    ) -> Result<SaveResult> {
        let reply = self
            .call(&RenameMetadata {
                metadata_type,
                old_full_name,
                new_full_name,
            })
            .await?;
        Ok(reply.result)
    }
}

/// Returns `components` as the `metadata` elements of one call.
fn in_one_call<T>(components: &[T]) -> Result<Vec<Component<'_, T>>> {
    at_most_one_call(components.len())?;
    Ok(components.iter().map(Component).collect())
}

/// Refuses more components than one call takes.
fn at_most_one_call(given: usize) -> Result<()> {
    if given > MAX_COMPONENTS_PER_CALL {
        return Err(Error::new(ErrorKind::TooManyComponents { given }));
    }
    Ok(())
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use busbar_sf_types::metadata::integration::RemoteSiteSetting;
    use busbar_sf_types::metadata::metadata_api::StatusCode;
    use busbar_sf_types::metadata::objects::{CustomObject, SharingModel};

    use super::super::tests::{operation_text, plain_client, recorded};
    use crate::error::ErrorKind;

    const NAMESPACE: &str = r#"xmlns="http://soap.sforce.com/2006/04/metadata""#;

    fn site(name: &str, description: &str, url: &str) -> RemoteSiteSetting {
        RemoteSiteSetting {
            full_name: Some(name.to_string()),
            description: Some(description.to_string()),
            is_active: true,
            url: url.to_string(),
            ..RemoteSiteSetting::default()
        }
    }

    /// The `metadata` element the client sends for [`site`] of the same arguments, with the
    /// description as it is escaped.
    fn site_element(name: &str, escaped_description: &str, url: &str) -> String {
        format!(
            "<metadata xsi:type=\"RemoteSiteSetting\"><fullName>{name}</fullName>\
             <description>{escaped_description}</description>\
             <disableProtocolSecurity>false</disableProtocolSecurity>\
             <isActive>true</isActive><url>{url}</url></metadata>"
        )
    }

    #[tokio::test]
    async fn create_sends_each_component_with_its_type_and_reads_a_result_for_each() {
        let (client, seen) = plain_client(200, recorded!("create-metadata"));
        let sites = [
            site("RecordedSiteA", "recorded", "https://a.example.com"),
            site("RecordedSiteB", "recorded", "https://b.example.com"),
        ];

        let results = client.create_metadata(&sites).await.unwrap();

        assert_eq!(results.len(), 2);
        assert_eq!(results[0].full_name, "RecordedSiteA");
        assert!(results[0].success);
        assert!(results[0].errors.is_empty());
        assert_eq!(results[1].full_name, "RecordedSiteB");
        assert!(results[1].success);

        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "createMetadata");
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<createMetadata {NAMESPACE}>{}{}</createMetadata>",
                site_element("RecordedSiteA", "recorded", "https://a.example.com"),
                site_element("RecordedSiteB", "recorded", "https://b.example.com"),
            )
        );
    }

    #[tokio::test]
    async fn a_component_the_org_refuses_has_the_orgs_errors() {
        let (client, _) = plain_client(200, recorded!("create-metadata-duplicate-and-invalid"));
        let sites = [
            site("RecordedSiteA", "recorded", "https://a.example.com"),
            site("Recorded Site Invalid", "recorded", "not a url"),
        ];

        let results = client.create_metadata(&sites).await.unwrap();

        assert_eq!(results.len(), 2);
        let duplicate = &results[0];
        assert_eq!(duplicate.full_name, "RecordedSiteA");
        assert!(!duplicate.success);
        assert_eq!(duplicate.errors.len(), 1);
        assert_eq!(
            duplicate.errors[0].status_code,
            StatusCode::DUPLICATEDEVELOPERNAME
        );
        assert_eq!(duplicate.errors[0].fields, ["SiteName"]);
        assert_eq!(
            duplicate.errors[0].message,
            "This Remote Site Name already exists or has been previously used.  Please choose a \
             different name."
        );
        let invalid = &results[1];
        assert_eq!(invalid.full_name, "Recorded Site Invalid");
        assert!(!invalid.success);
        assert_eq!(
            invalid.errors[0].status_code,
            StatusCode::FIELDINTEGRITYEXCEPTION
        );
        assert!(invalid.errors[0]
            .message
            .starts_with("Remote Site Name: The Remote Site Setting API Name can only contain"));
    }

    #[tokio::test]
    async fn update_escapes_the_text_of_a_component() {
        let (client, seen) = plain_client(200, recorded!("update-metadata"));
        let changed = site(
            "RecordedSiteA",
            "A <changed> & \"quoted\" description",
            "https://a.example.com",
        );

        let results = client.update_metadata(&[changed]).await.unwrap();

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].full_name, "RecordedSiteA");
        assert!(results[0].success);
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "updateMetadata");
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<updateMetadata {NAMESPACE}>{}</updateMetadata>",
                site_element(
                    "RecordedSiteA",
                    "A &lt;changed&gt; &amp; \"quoted\" description",
                    "https://a.example.com"
                ),
            )
        );
    }

    #[tokio::test]
    async fn updating_a_component_the_org_does_not_hold_is_a_result_without_success() {
        let (client, _) = plain_client(200, recorded!("update-metadata-missing"));
        let missing = site("RecordedNoSuchSite", "recorded", "https://n.example.com");

        let results = client.update_metadata(&[missing]).await.unwrap();

        assert_eq!(results.len(), 1);
        assert!(!results[0].success);
        assert_eq!(results[0].full_name, "RecordedNoSuchSite");
        assert_eq!(
            results[0].errors[0].status_code,
            StatusCode::INVALIDCROSSREFERENCEKEY
        );
        assert_eq!(
            results[0].errors[0].message,
            "In field: fullName - no RemoteSiteSetting named RecordedNoSuchSite found"
        );
        assert!(results[0].errors[0].fields.is_empty());
    }

    #[tokio::test]
    async fn upsert_says_which_components_were_created() {
        let (client, seen) = plain_client(200, recorded!("upsert-metadata"));
        let sites = [
            site("RecordedSiteA", "recorded", "https://a.example.com"),
            site("RecordedSiteC", "recorded", "https://c.example.com"),
        ];

        let results = client.upsert_metadata(&sites).await.unwrap();

        assert_eq!(results.len(), 2);
        assert_eq!(results[0].full_name, "RecordedSiteA");
        assert!(results[0].success);
        assert!(!results[0].created);
        assert_eq!(results[1].full_name, "RecordedSiteC");
        assert!(results[1].success);
        assert!(results[1].created);
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "upsertMetadata");
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<upsertMetadata {NAMESPACE}>{}{}</upsertMetadata>",
                site_element("RecordedSiteA", "recorded", "https://a.example.com"),
                site_element("RecordedSiteC", "recorded", "https://c.example.com"),
            )
        );
    }

    #[tokio::test]
    async fn read_names_the_type_and_reads_each_component_as_the_type() {
        let (client, seen) = plain_client(200, recorded!("read-metadata"));

        let sites: Vec<Option<RemoteSiteSetting>> = client
            .read_metadata(&["RecordedSiteA", "RecordedSiteB"])
            .await
            .unwrap();

        assert_eq!(
            sites,
            [
                Some(RemoteSiteSetting {
                    disable_protocol_security: false,
                    ..site("RecordedSiteA", "recorded", "https://a.example.com")
                }),
                Some(site("RecordedSiteB", "recorded", "https://b.example.com")),
            ]
        );
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "readMetadata");
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<readMetadata {NAMESPACE}><type>RemoteSiteSetting</type>\
                 <fullNames>RecordedSiteA</fullNames><fullNames>RecordedSiteB</fullNames>\
                 </readMetadata>"
            )
        );
    }

    #[tokio::test]
    async fn read_unescapes_the_text_of_a_component() {
        let (client, _) = plain_client(200, recorded!("read-metadata-escaped-text"));
        let sites: Vec<Option<RemoteSiteSetting>> =
            client.read_metadata(&["RecordedSiteA"]).await.unwrap();
        assert_eq!(
            sites[0].as_ref().unwrap().description.as_deref(),
            Some("A <changed> & \"quoted\" description")
        );
    }

    #[tokio::test]
    async fn a_name_the_org_holds_no_component_for_is_read_as_none() {
        let (client, _) = plain_client(200, recorded!("read-metadata-missing"));
        let sites: Vec<Option<RemoteSiteSetting>> =
            client.read_metadata(&["RecordedNoSuchSite"]).await.unwrap();
        assert_eq!(sites, [None]);
    }

    /// A `readMetadata` reply whose `result` holds `$records`.
    macro_rules! read_reply {
        ($records:literal) => {
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?><soapenv:Envelope "#,
                r#"xmlns:soapenv="http://schemas.xmlsoap.org/soap/envelope/" "#,
                r#"xmlns="http://soap.sforce.com/2006/04/metadata" "#,
                r#"xmlns:tns="http://soap.sforce.com/2006/04/metadata" "#,
                r#"xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><soapenv:Body>"#,
                "<readMetadataResponse><result>",
                $records,
                "</result></readMetadataResponse></soapenv:Body></soapenv:Envelope>"
            )
        };
    }

    /// The message of the parse error of reading `reply` as remote site settings.
    async fn read_refusal(reply: &'static str) -> String {
        let (client, _) = plain_client(200, reply);
        let error = client
            .read_metadata::<RemoteSiteSetting>(&["RecordedSiteA"])
            .await
            .unwrap_err();
        match error.kind {
            ErrorKind::Parse(message) => message,
            other => panic!("expected Parse, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_record_of_another_type_is_refused_with_both_types_named() {
        // Every element of this object is absent from or optional in a remote site setting,
        // so nothing but the type the element states tells the two apart.
        let message = read_refusal(read_reply!(
            r#"<records xsi:type="CustomObject"><fullName>Account</fullName><description>an object</description><url>https://a.example.com</url></records>"#
        ))
        .await;
        assert!(
            message.contains(
                "a record of readMetadata is of the type CustomObject, not RemoteSiteSetting"
            ),
            "{message}"
        );

        let message = read_refusal(read_reply!(
            r#"<records xsi:type="tns:CustomObject"><fullName>Account</fullName></records>"#
        ))
        .await;
        assert!(
            message.contains(
                "a record of readMetadata is of the type tns:CustomObject, not RemoteSiteSetting"
            ),
            "{message}"
        );
    }

    #[tokio::test]
    async fn a_record_that_states_no_type_is_refused() {
        let message = read_refusal(read_reply!(
            "<records><fullName>RecordedSiteA</fullName><isActive>true</isActive><url>https://a.example.com</url></records>"
        ))
        .await;
        assert!(
            message.contains(
                "a record of readMetadata states no type in xsi:type, and RemoteSiteSetting was \
                 asked for"
            ),
            "{message}"
        );
    }

    #[tokio::test]
    async fn a_record_whose_type_has_a_prefix_is_read_by_the_name_after_the_prefix() {
        let (client, _) = plain_client(
            200,
            read_reply!(
                r#"<records xsi:type="tns:RemoteSiteSetting"><fullName>RecordedSiteA</fullName><description>recorded</description><disableProtocolSecurity>false</disableProtocolSecurity><isActive>true</isActive><url>https://a.example.com</url></records>"#
            ),
        );
        let sites: Vec<Option<RemoteSiteSetting>> =
            client.read_metadata(&["RecordedSiteA"]).await.unwrap();
        assert_eq!(
            sites,
            [Some(site(
                "RecordedSiteA",
                "recorded",
                "https://a.example.com"
            ))]
        );
    }

    #[tokio::test]
    async fn nil_records_and_components_are_read_in_the_order_of_the_reply() {
        let (client, _) = plain_client(
            200,
            read_reply!(
                r#"<records xsi:nil="true"/><records xsi:type="RemoteSiteSetting"><fullName>RecordedSiteA</fullName><description>recorded</description><disableProtocolSecurity>false</disableProtocolSecurity><isActive>true</isActive><url>https://a.example.com</url></records><records xsi:nil="true"/><records xsi:nil="true"/><records xsi:type="RemoteSiteSetting"><fullName>RecordedSiteB</fullName><description>recorded</description><disableProtocolSecurity>false</disableProtocolSecurity><isActive>true</isActive><url>https://b.example.com</url></records>"#
            ),
        );
        let sites: Vec<Option<RemoteSiteSetting>> = client
            .read_metadata(&["None1", "RecordedSiteA", "None2", "None3", "RecordedSiteB"])
            .await
            .unwrap();
        assert_eq!(
            sites,
            [
                None,
                Some(site("RecordedSiteA", "recorded", "https://a.example.com")),
                None,
                None,
                Some(site("RecordedSiteB", "recorded", "https://b.example.com")),
            ]
        );
    }

    #[tokio::test]
    async fn a_reply_of_fewer_records_than_names_is_a_result_of_that_many_items() {
        let (client, _) = plain_client(200, recorded!("read-metadata-missing"));
        let sites: Vec<Option<RemoteSiteSetting>> = client
            .read_metadata(&["RecordedNoSuchSite", "RecordedSiteA"])
            .await
            .unwrap();
        assert_eq!(sites, [None]);
    }

    #[tokio::test]
    async fn read_of_a_component_with_nested_lists_reads_every_item() {
        let (client, seen) = plain_client(200, recorded!("read-metadata-custom-object"));

        let objects: Vec<Option<CustomObject>> = client.read_metadata(&["Account"]).await.unwrap();

        assert_eq!(objects.len(), 1);
        let account = objects[0].as_ref().unwrap();
        assert_eq!(account.full_name.as_deref(), Some("Account"));
        assert_eq!(account.label.as_deref(), Some("Account"));
        assert_eq!(account.enable_feeds, Some(true));
        assert_eq!(account.sharing_model, Some(SharingModel::ReadWrite));
        assert_eq!(account.external_sharing_model, Some(SharingModel::Private));
        assert_eq!(account.action_overrides.len(), 54);
        assert_eq!(
            account.action_overrides[0].action_name.as_deref(),
            Some("CallHighlightAction")
        );
        assert_eq!(account.fields.len(), 39);
        assert_eq!(
            account.fields[0].full_name.as_deref(),
            Some("AccountNumber")
        );
        assert_eq!(account.fields[0].track_feed_history, Some(false));
        let seen = seen.lock().unwrap();
        assert!(operation_text(&seen[0]).contains("<type>CustomObject</type>"));
    }

    #[tokio::test]
    async fn delete_names_the_type_and_reads_a_result_for_each_name() {
        let (client, seen) = plain_client(200, recorded!("delete-metadata"));
        let names = [
            "RecordedSiteA",
            "RecordedSiteB",
            "RecordedSiteD",
            "RecordedNoSuchSite",
        ];

        let results = client
            .delete_metadata("RemoteSiteSetting", &names)
            .await
            .unwrap();

        assert_eq!(results.len(), 4);
        for (result, name) in results.iter().zip(names) {
            assert_eq!(result.full_name, name);
        }
        assert!(results[..3].iter().all(|result| result.success));
        let missing = &results[3];
        assert!(!missing.success);
        assert_eq!(
            missing.errors[0].status_code,
            StatusCode::INVALIDCROSSREFERENCEKEY
        );
        assert_eq!(
            missing.errors[0].message,
            "In field: members - no RemoteSiteSetting named RecordedNoSuchSite found"
        );
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "deleteMetadata");
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<deleteMetadata {NAMESPACE}><type>RemoteSiteSetting</type>\
                 <fullNames>RecordedSiteA</fullNames><fullNames>RecordedSiteB</fullNames>\
                 <fullNames>RecordedSiteD</fullNames><fullNames>RecordedNoSuchSite</fullNames>\
                 </deleteMetadata>"
            )
        );
    }

    #[tokio::test]
    async fn rename_sends_both_names_and_reads_the_result() {
        let (client, seen) = plain_client(200, recorded!("rename-metadata"));

        let result = client
            .rename_metadata("RemoteSiteSetting", "RecordedSiteC", "RecordedSiteD")
            .await
            .unwrap();

        assert!(result.success);
        assert_eq!(result.full_name, "RecordedSiteC");
        assert!(result.errors.is_empty());
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "renameMetadata");
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<renameMetadata {NAMESPACE}><type>RemoteSiteSetting</type>\
                 <oldFullName>RecordedSiteC</oldFullName><newFullName>RecordedSiteD</newFullName>\
                 </renameMetadata>"
            )
        );
    }

    #[tokio::test]
    async fn renaming_a_component_the_org_does_not_hold_is_a_fault() {
        let (client, _) = plain_client(500, recorded!("rename-metadata-missing"));
        let error = client
            .rename_metadata("RemoteSiteSetting", "RecordedNoSuchSite", "RecordedSiteE")
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "SOAP Fault: sf:INVALID_CROSS_REFERENCE_KEY - INVALID_CROSS_REFERENCE_KEY: In field: \
             fullName - no RemoteSiteSetting named RecordedNoSuchSite found"
        );
    }

    #[tokio::test]
    async fn no_components_and_no_names_send_nothing() {
        let (client, seen) = plain_client(200, recorded!("create-metadata"));
        let none: [RemoteSiteSetting; 0] = [];

        assert!(client.create_metadata(&none).await.unwrap().is_empty());
        assert!(client.update_metadata(&none).await.unwrap().is_empty());
        assert!(client.upsert_metadata(&none).await.unwrap().is_empty());
        let read: Vec<Option<RemoteSiteSetting>> = client.read_metadata(&[]).await.unwrap();
        assert!(read.is_empty());
        assert!(client
            .delete_metadata("RemoteSiteSetting", &[])
            .await
            .unwrap()
            .is_empty());

        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn more_than_ten_components_are_refused_before_anything_is_sent() {
        let (client, seen) = plain_client(200, recorded!("create-metadata"));
        let sites: Vec<RemoteSiteSetting> = (0..11)
            .map(|_| site("Site", "recorded", "https://a.example.com"))
            .collect();
        let names = ["Site"; 11];

        let errors = [
            client.create_metadata(&sites).await.unwrap_err(),
            client.update_metadata(&sites).await.unwrap_err(),
            client.upsert_metadata(&sites).await.unwrap_err(),
            client
                .read_metadata::<RemoteSiteSetting>(&names)
                .await
                .unwrap_err(),
            client
                .delete_metadata("RemoteSiteSetting", &names)
                .await
                .unwrap_err(),
        ];

        for error in errors {
            assert!(
                matches!(error.kind, ErrorKind::TooManyComponents { given: 11 }),
                "{error:?}"
            );
            assert_eq!(
                error.to_string(),
                "11 components were given and one call takes at most 10"
            );
        }
        assert!(seen.lock().unwrap().is_empty());
    }
}

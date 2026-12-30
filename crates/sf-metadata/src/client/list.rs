use busbar_sf_types::metadata::metadata_api::{FileProperties, ListMetadataQuery};

use crate::error::Result;
use crate::operations::ListMetadata;

impl super::MetadataClient {
    /// Lists the components each of `queries` asks for, as of
    /// [`API_VERSION`](crate::API_VERSION).
    ///
    /// A query names a metadata type in `type` and, for a type whose components are in
    /// folders, the folder in `folder`. The org takes up to three queries in one call and
    /// returns the components of all of them in one list; a type with no components adds
    /// nothing to it.
    ///
    /// The request is sent once.
    ///
    /// # Errors
    ///
    /// Returns the errors of a call: [`ErrorKind::SoapFault`](crate::ErrorKind::SoapFault)
    /// when the org refuses it, as it does a type it does not know,
    /// [`ErrorKind::Client`](crate::ErrorKind::Client),
    /// [`ErrorKind::Http`](crate::ErrorKind::Http) and
    /// [`ErrorKind::Parse`](crate::ErrorKind::Parse).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_metadata::{ListMetadataQuery, MetadataClient};
    ///
    /// # async fn example(client: MetadataClient) -> Result<(), busbar_sf_metadata::Error> {
    /// let classes = ListMetadataQuery {
    ///     r#type: "ApexClass".to_string(),
    ///     ..ListMetadataQuery::default()
    /// };
    /// for class in client.list_metadata(&[classes]).await? {
    ///     println!("{}", class.full_name);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn list_metadata(
        &self,
        queries: &[ListMetadataQuery],
    ) -> Result<Vec<FileProperties>> {
        let reply = self
            .call(&ListMetadata {
                queries,
                as_of_version: self.api_version(),
            })
            .await?;
        Ok(reply.result)
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use busbar_sf_types::metadata::metadata_api::{ListMetadataQuery, ManageableState};

    use super::super::tests::{operation_text, plain_client, recorded};
    use crate::API_VERSION;

    const NAMESPACE: &str = r#"xmlns="http://soap.sforce.com/2006/04/metadata""#;

    fn query(metadata_type: &str) -> ListMetadataQuery {
        ListMetadataQuery {
            r#type: metadata_type.to_string(),
            ..ListMetadataQuery::default()
        }
    }

    #[tokio::test]
    async fn one_query_lists_the_components_of_its_type() {
        let (client, seen) = plain_client(200, recorded!("list-metadata-one-type"));

        let components = client.list_metadata(&[query("Profile")]).await.unwrap();

        assert_eq!(components.len(), 32);
        assert!(components.iter().all(|c| c.r#type == "Profile"));
        let first = &components[0];
        assert_eq!(first.full_name, "Partner Community User");
        assert_eq!(first.file_name, "profiles/Partner Community User.profile");
        assert_eq!(first.id, "00egw000001XcItAAK");
        assert_eq!(first.created_by_name, "Salesforce, Inc.");
        assert_eq!(first.last_modified_by_name, "Automated Process");
        assert_eq!(first.created_date.to_string(), "2026-12-01T17:46:15.000Z");
        assert_eq!(first.manageable_state, None);
        assert_eq!(first.namespace_prefix, None);

        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "listMetadata");
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<listMetadata {NAMESPACE}><queries><type>Profile</type></queries>\
                 <asOfVersion>{API_VERSION}</asOfVersion></listMetadata>"
            )
        );
    }

    #[tokio::test]
    async fn a_query_of_a_folder_names_the_folder() {
        let (client, seen) = plain_client(200, recorded!("list-metadata-in-folder"));
        let in_folder = ListMetadataQuery {
            folder: Some("unfiled$public".to_string()),
            ..query("EmailTemplate")
        };

        let components = client.list_metadata(&[in_folder]).await.unwrap();

        assert_eq!(components.len(), 30);
        assert_eq!(
            components[0].full_name,
            "unfiled$public/SchedulerUnauthenticatedUserEngagementChannelEmailTemplateForAmazonChime"
        );
        assert!(components.iter().all(|component| {
            component.r#type == "EmailTemplate"
                && component.manageable_state == Some(ManageableState::Unmanaged)
                && component.full_name.starts_with("unfiled$public/")
        }));
        let seen = seen.lock().unwrap();
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<listMetadata {NAMESPACE}><queries><folder>unfiled$public</folder>\
                 <type>EmailTemplate</type></queries>\
                 <asOfVersion>{API_VERSION}</asOfVersion></listMetadata>"
            )
        );
    }

    #[tokio::test]
    async fn three_queries_list_the_components_of_all_three_types_in_one_list() {
        let (client, seen) = plain_client(200, recorded!("list-metadata-three-types"));
        let queries = [
            query("Role"),
            query("ReportFolder"),
            query("CustomApplication"),
        ];

        let components = client.list_metadata(&queries).await.unwrap();

        let count = |name: &str| components.iter().filter(|c| c.r#type == name).count();
        assert_eq!(components.len(), 59);
        assert_eq!(count("CustomApplication"), 53);
        assert_eq!(count("ReportFolder"), 5);
        assert_eq!(count("Role"), 1);
        assert_eq!(components[0].full_name, "standard__QueueManagement");
        assert_eq!(components[0].namespace_prefix.as_deref(), Some("standard"));
        let role = components.iter().find(|c| c.r#type == "Role").unwrap();
        assert_eq!(role.full_name, "SVP_Customer_Experience");
        assert_eq!(role.manageable_state, None);
        let unfiled = components
            .iter()
            .find(|c| c.full_name == "unfiled$public")
            .unwrap();
        assert_eq!(unfiled.id, "");

        let seen = seen.lock().unwrap();
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<listMetadata {NAMESPACE}><queries><type>Role</type></queries>\
                 <queries><type>ReportFolder</type></queries>\
                 <queries><type>CustomApplication</type></queries>\
                 <asOfVersion>{API_VERSION}</asOfVersion></listMetadata>"
            )
        );
    }

    #[tokio::test]
    async fn a_type_with_no_components_is_an_empty_list() {
        let (client, _) = plain_client(200, recorded!("list-metadata-none"));
        let components = client.list_metadata(&[query("ApexTrigger")]).await.unwrap();
        assert!(components.is_empty());
    }

    #[tokio::test]
    async fn an_unknown_type_is_a_fault() {
        let (client, _) = plain_client(500, recorded!("list-metadata-unknown-type"));
        let error = client
            .list_metadata(&[query("NoSuchType")])
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "SOAP Fault: sf:INVALID_TYPE - INVALID_TYPE: Unknown type:NoSuchType"
        );
    }
}

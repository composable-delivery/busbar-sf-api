use busbar_sf_client::security::xml;

use crate::error::Result;
use crate::list::MetadataComponent;

impl super::MetadataClient {
    /// List metadata components of a specific type.
    pub async fn list_metadata(
        &self,
        metadata_type: &str,
        folder: Option<&str>,
    ) -> Result<Vec<MetadataComponent>> {
        let folder_xml = folder
            .map(|f| format!("\n      <folder>{}</folder>", xml::escape(f)))
            .unwrap_or_default();

        let body = format!(
            r#"<listMetadata xmlns="http://soap.sforce.com/2006/04/metadata">
      <queries>
        <type>{metadata_type}</type>{folder}
      </queries>
      <asOfVersion>{api_version}</asOfVersion>
    </listMetadata>"#,
            metadata_type = xml::escape(metadata_type),
            folder = folder_xml,
            api_version = self.api_version(),
        );

        let response_text = self.call("listMetadata", &body).await?;

        self.parse_list_metadata_result(&response_text, metadata_type)
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use super::super::tests::{body_text, plain_client};

    #[tokio::test]
    async fn test_list_metadata_element_declares_the_metadata_namespace() {
        let (client, seen) = plain_client(200, "<listMetadataResponse/>");
        let _ = client.list_metadata("ApexClass", None).await;
        let seen = seen.lock().unwrap();
        assert!(body_text(&seen[0])
            .contains(r#"<listMetadata xmlns="http://soap.sforce.com/2006/04/metadata">"#));
    }
}

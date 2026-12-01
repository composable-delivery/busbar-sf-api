use crate::describe::DescribeMetadataResult;
use crate::error::Result;
use busbar_sf_client::security::xml;

impl super::MetadataClient {
    /// Describe all available metadata types.
    pub async fn describe_metadata(&self) -> Result<DescribeMetadataResult> {
        let body = format!(
            r#"<describeMetadata xmlns="http://soap.sforce.com/2006/04/metadata">
      <asOfVersion>{api_version}</asOfVersion>
    </describeMetadata>"#,
            api_version = self.api_version(),
        );

        let response_text = self.call("describeMetadata", &body).await?;

        self.parse_describe_metadata_result(&response_text)
    }

    /// Get a list of all metadata type names.
    pub async fn list_metadata_types(&self) -> Result<Vec<String>> {
        let result = self.describe_metadata().await?;
        let mut types: Vec<String> = result
            .metadata_objects
            .into_iter()
            .flat_map(|obj| {
                let mut names = vec![obj.xml_name];
                names.extend(obj.child_xml_names);
                names
            })
            .collect();
        types.sort();
        types.dedup();
        Ok(types)
    }

    /// Describe the fields and structure of a specific metadata value type.
    ///
    /// The `type_name` parameter must be a fully namespace-qualified type name
    /// in the format `{http://soap.sforce.com/2006/04/metadata}TypeName`.
    ///
    /// Available since API v30.0.
    pub async fn describe_value_type(
        &self,
        type_name: &str,
    ) -> Result<crate::describe::DescribeValueTypeResult> {
        let body = format!(
            r#"<met:describeValueType xmlns:met="http://soap.sforce.com/2006/04/metadata">
      <met:type>{type_name}</met:type>
    </met:describeValueType>"#,
            type_name = xml::escape(type_name),
        );

        let response_text = self.call("describeValueType", &body).await?;

        self.parse_describe_value_type_result(&response_text)
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use super::super::tests::{body_text, plain_client};

    #[tokio::test]
    async fn test_describe_elements_declare_the_metadata_namespace() {
        let (client, seen) = plain_client(200, "<describeMetadataResponse/>");
        let _ = client.describe_metadata().await;
        let _ = client
            .describe_value_type("{http://soap.sforce.com/2006/04/metadata}CustomObject")
            .await;
        let seen = seen.lock().unwrap();
        assert!(body_text(&seen[0])
            .contains(r#"<describeMetadata xmlns="http://soap.sforce.com/2006/04/metadata">"#));
        assert!(body_text(&seen[1]).contains(
            r#"<met:describeValueType xmlns:met="http://soap.sforce.com/2006/04/metadata">"#
        ));
    }
}

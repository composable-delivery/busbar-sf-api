use busbar_sf_types::metadata::metadata_api::{DescribeMetadataResult, DescribeValueTypeResult};

use crate::error::Result;
use crate::operations::{DescribeMetadata, DescribeValueType};

impl super::MetadataClient {
    /// Describes the metadata types of the org as of [`API_VERSION`](crate::API_VERSION).
    ///
    /// The request is sent once.
    ///
    /// # Errors
    ///
    /// Returns the errors of a call: [`ErrorKind::SoapFault`](crate::ErrorKind::SoapFault)
    /// when the org refuses it, [`ErrorKind::Client`](crate::ErrorKind::Client),
    /// [`ErrorKind::Http`](crate::ErrorKind::Http) and
    /// [`ErrorKind::Parse`](crate::ErrorKind::Parse).
    pub async fn describe_metadata(&self) -> Result<DescribeMetadataResult> {
        let reply = self
            .call(&DescribeMetadata {
                as_of_version: self.api_version(),
            })
            .await?;
        Ok(reply.result)
    }

    /// Returns the name of every metadata type of the org and of every child type, sorted,
    /// each once.
    ///
    /// The request is sent once.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`describe_metadata`](Self::describe_metadata).
    pub async fn list_metadata_types(&self) -> Result<Vec<String>> {
        let result = self.describe_metadata().await?;
        let mut types: Vec<String> = result
            .metadata_objects
            .into_iter()
            .flat_map(|object| std::iter::once(object.xml_name).chain(object.child_xml_names))
            .collect();
        types.sort();
        types.dedup();
        Ok(types)
    }

    /// Describes the fields of a metadata type.
    ///
    /// `type_name` is the type's name with its namespace in braces before it, such as
    /// `{http://soap.sforce.com/2006/04/metadata}CustomObject`.
    ///
    /// A name the org does not know is not refused: the result has no fields and every one of
    /// its `api_*` members is false.
    ///
    /// The request is sent once.
    ///
    /// # Errors
    ///
    /// Returns the errors of a call, as [`describe_metadata`](Self::describe_metadata) does.
    pub async fn describe_value_type(&self, type_name: &str) -> Result<DescribeValueTypeResult> {
        let reply = self.call(&DescribeValueType { type_name }).await?;
        Ok(reply.result)
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use busbar_sf_types::metadata::metadata_api::{DescribeValueTypeResult, ValueTypeField};

    use super::super::tests::{operation_text, plain_client, recorded};
    use crate::error::ErrorKind;
    use crate::API_VERSION;

    const NAMESPACE: &str = r#"xmlns="http://soap.sforce.com/2006/04/metadata""#;

    async fn value_type(body: &'static str) -> DescribeValueTypeResult {
        let (client, _) = plain_client(200, body);
        client.describe_value_type("{ns}Type").await.unwrap()
    }

    fn field<'a>(fields: &'a [ValueTypeField], name: &str) -> &'a ValueTypeField {
        fields
            .iter()
            .find(|field| field.name == name)
            .unwrap_or_else(|| panic!("no field {name}"))
    }

    #[tokio::test]
    async fn describe_metadata_asks_as_of_the_api_version_and_reads_each_type() {
        let (client, seen) = plain_client(200, recorded!("describe-metadata"));

        let result = client.describe_metadata().await.unwrap();

        assert_eq!(result.organization_namespace, "");
        assert!(result.partial_save_allowed);
        assert!(!result.test_required);
        assert_eq!(result.metadata_objects.len(), 429);

        let object = result
            .metadata_objects
            .iter()
            .find(|object| object.xml_name == "CustomObject")
            .unwrap();
        assert_eq!(object.directory_name, "objects");
        assert_eq!(object.suffix.as_deref(), Some("object"));
        assert!(!object.in_folder);
        assert!(!object.meta_file);
        assert_eq!(
            object.child_xml_names,
            [
                "CustomField",
                "Index",
                "BusinessProcess",
                "RecordType",
                "CompactLayout",
                "WebLink",
                "ValidationRule",
                "SharingReason",
                "ListView",
                "FieldSet"
            ]
        );
        let template = result
            .metadata_objects
            .iter()
            .find(|object| object.xml_name == "EmailTemplate")
            .unwrap();
        assert!(template.in_folder);
        assert!(template.meta_file);
        assert!(template.child_xml_names.is_empty());

        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "describeMetadata");
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<describeMetadata {NAMESPACE}><asOfVersion>{API_VERSION}</asOfVersion>\
                 </describeMetadata>"
            )
        );
    }

    #[tokio::test]
    async fn list_metadata_types_is_each_type_and_child_type_once_and_sorted() {
        let (client, _) = plain_client(200, recorded!("describe-metadata"));
        let types = client.list_metadata_types().await.unwrap();
        assert!(types.is_sorted());
        for name in ["ApexClass", "CustomField", "CustomObject", "EmailTemplate"] {
            assert_eq!(types.iter().filter(|t| *t == name).count(), 1, "{name}");
        }
    }

    #[tokio::test]
    async fn an_invalid_session_is_a_fault() {
        let (client, _) = plain_client(500, recorded!("fault-invalid-session"));
        let error = client.describe_metadata().await.unwrap_err();
        match &error.kind {
            ErrorKind::SoapFault(fault) => {
                assert_eq!(fault.fault_code, "sf:INVALID_SESSION_ID");
                assert_eq!(
                    fault.fault_string,
                    "INVALID_SESSION_ID: Invalid Session ID found in SessionHeader: Illegal Session"
                );
            }
            other => panic!("expected SoapFault, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn describe_value_type_sends_the_qualified_type_name() {
        let (client, seen) = plain_client(200, recorded!("describe-value-type-RemoteSiteSetting"));
        client
            .describe_value_type("{http://soap.sforce.com/2006/04/metadata}RemoteSiteSetting")
            .await
            .unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].headers()["soapaction"], "describeValueType");
        assert_eq!(
            operation_text(&seen[0]),
            format!(
                "<describeValueType {NAMESPACE}>\
                 <type>{{http://soap.sforce.com/2006/04/metadata}}RemoteSiteSetting</type>\
                 </describeValueType>"
            )
        );
    }

    #[tokio::test]
    async fn a_field_of_a_nested_type_has_its_own_name_and_type_and_the_nested_fields() {
        let result = value_type(recorded!("describe-value-type-Profile")).await;

        assert!(result.api_creatable);
        assert!(result.api_deletable);
        assert!(result.api_readable);
        assert!(result.api_updatable);
        assert_eq!(result.parent_field, None);
        assert_eq!(result.value_type_fields.len(), 26);

        let login_flows = field(&result.value_type_fields, "loginFlows");
        assert_eq!(login_flows.soap_type, "LoginFlow");
        assert!(!login_flows.is_foreign_key);
        assert!(login_flows.foreign_key_domain.is_empty());
        assert_eq!(login_flows.min_occurs, 0);
        assert!(login_flows.value_required);
        let names: Vec<&str> = login_flows
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "flow",
                "friendlyName",
                "useLightningRuntime",
                "vfFlowPage",
                "vfFlowPageTitle"
            ]
        );

        let flow = field(&login_flows.fields, "flow");
        assert_eq!(flow.soap_type, "string");
        assert!(flow.is_foreign_key);
        assert_eq!(flow.foreign_key_domain, ["FlowDefinition"]);
        assert!(flow.fields.is_empty());
        assert_eq!(field(&login_flows.fields, "friendlyName").min_occurs, 1);
        assert_eq!(
            field(&login_flows.fields, "vfFlowPage").foreign_key_domain,
            ["ApexPage"]
        );
    }

    #[tokio::test]
    async fn a_type_of_plain_fields_has_each_field_and_which_is_the_name() {
        let result = value_type(recorded!("describe-value-type-RemoteSiteSetting")).await;

        let names: Vec<&str> = result
            .value_type_fields
            .iter()
            .map(|field| field.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "description",
                "disableProtocolSecurity",
                "fullName",
                "isActive",
                "url"
            ]
        );
        let full_name = field(&result.value_type_fields, "fullName");
        assert!(full_name.is_name_field);
        assert_eq!(full_name.soap_type, "string");
        let description = field(&result.value_type_fields, "description");
        assert!(!description.value_required);
        assert_eq!(description.min_occurs, 0);
        assert_eq!(field(&result.value_type_fields, "url").min_occurs, 1);
    }

    #[tokio::test]
    async fn a_child_type_has_a_parent_field_with_its_picklist_values() {
        let result = value_type(recorded!("describe-value-type-CustomField")).await;

        assert_eq!(result.value_type_fields.len(), 55);
        let parent = result.parent_field.as_ref().unwrap();
        assert!(parent.is_foreign_key);
        assert_eq!(parent.foreign_key_domain, ["CustomObject"]);
        assert_eq!(parent.min_occurs, 1);
        assert_eq!(parent.picklist_values.len(), 2902);
        let first = &parent.picklist_values[0];
        assert!(first.active);
        assert!(!first.default_value);
        assert_eq!(first.value, "AbnExperimentationCohortSummaryDmo");
    }

    #[tokio::test]
    async fn a_component_type_of_many_fields_is_read() {
        let result = value_type(recorded!("describe-value-type-CustomObject")).await;
        assert_eq!(result.value_type_fields.len(), 48);
        assert_eq!(result.parent_field, None);
        assert!(field(&result.value_type_fields, "fullName").is_name_field);
        assert!(result
            .value_type_fields
            .iter()
            .any(|field| field.name == "actionOverrides"));
    }

    #[tokio::test]
    async fn an_unknown_type_is_a_result_of_no_fields() {
        let result = value_type(recorded!("describe-value-type-unknown")).await;
        assert!(!result.api_creatable);
        assert!(!result.api_deletable);
        assert!(!result.api_readable);
        assert!(!result.api_updatable);
        assert!(result.value_type_fields.is_empty());
        assert_eq!(result.parent_field, None);
    }
}

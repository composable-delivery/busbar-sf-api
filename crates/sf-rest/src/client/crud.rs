use serde::{de::DeserializeOwned, Serialize};
use tracing::{info_span, Instrument};

use busbar_sf_client::security::{soql, url as url_security};

use crate::error::{Error, ErrorKind, Result};
use crate::sobject::{CreateResult, UpsertResult};

impl super::SalesforceRestClient {
    /// Create a new record.
    ///
    /// Returns the ID of the created record.
    pub async fn create<T: Serialize>(&self, sobject: &str, record: &T) -> Result<String> {
        let span = self.client.config().span(|| info_span!("create", sobject));
        async move {
            if !soql::is_safe_sobject_name(sobject) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_SOBJECT".to_string(),
                    message: "Invalid SObject name".to_string(),
                }));
            }
            let path = format!("sobjects/{}", sobject);
            let result: CreateResult = self.client.rest_post(&path, record).await?;

            if result.success {
                Ok(result.id)
            } else {
                let errors: Vec<String> = result.errors.iter().map(|e| e.message.clone()).collect();
                Err(Error::new(ErrorKind::Salesforce {
                    error_code: "CREATE_FAILED".to_string(),
                    message: errors.join("; "),
                }))
            }
        }
        .instrument(span)
        .await
    }

    /// Get a record by ID.
    ///
    /// Optionally specify which fields to retrieve.
    pub async fn get<T: DeserializeOwned>(
        &self,
        sobject: &str,
        id: &str,
        fields: Option<&[&str]>,
    ) -> Result<T> {
        let span = self.client.config().span(|| info_span!("get", sobject, id));
        async move {
            if !soql::is_safe_sobject_name(sobject) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_SOBJECT".to_string(),
                    message: "Invalid SObject name".to_string(),
                }));
            }
            if !url_security::is_valid_salesforce_id(id) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_ID".to_string(),
                    message: "Invalid Salesforce ID format".to_string(),
                }));
            }
            let path = if let Some(fields) = fields {
                // Validate and filter field names for safety
                let safe_fields: Vec<&str> =
                    soql::filter_safe_fields(fields.iter().copied()).collect();
                if safe_fields.is_empty() {
                    return Err(Error::new(ErrorKind::Salesforce {
                        error_code: "INVALID_FIELDS".to_string(),
                        message: "No valid field names provided".to_string(),
                    }));
                }
                format!(
                    "sobjects/{}/{}?fields={}",
                    sobject,
                    id,
                    safe_fields.join(",")
                )
            } else {
                format!("sobjects/{}/{}", sobject, id)
            };
            self.client.rest_get(&path).await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Update a record.
    pub async fn update<T: Serialize>(&self, sobject: &str, id: &str, record: &T) -> Result<()> {
        let span = self
            .client
            .config()
            .span(|| info_span!("update", sobject, id));
        async move {
            if !soql::is_safe_sobject_name(sobject) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_SOBJECT".to_string(),
                    message: "Invalid SObject name".to_string(),
                }));
            }
            if !url_security::is_valid_salesforce_id(id) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_ID".to_string(),
                    message: "Invalid Salesforce ID format".to_string(),
                }));
            }
            let path = format!("sobjects/{}/{}", sobject, id);
            self.client.rest_patch(&path, record).await?;
            Ok(())
        }
        .instrument(span)
        .await
    }

    /// Delete a record.
    pub async fn delete(&self, sobject: &str, id: &str) -> Result<()> {
        let span = self
            .client
            .config()
            .span(|| info_span!("delete", sobject, id));
        async move {
            if !soql::is_safe_sobject_name(sobject) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_SOBJECT".to_string(),
                    message: "Invalid SObject name".to_string(),
                }));
            }
            if !url_security::is_valid_salesforce_id(id) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_ID".to_string(),
                    message: "Invalid Salesforce ID format".to_string(),
                }));
            }
            let path = format!("sobjects/{}/{}", sobject, id);
            self.client.rest_delete(&path).await?;
            Ok(())
        }
        .instrument(span)
        .await
    }

    /// Upsert a record using an external ID field.
    ///
    /// Creates the record if it doesn't exist, updates it if it does.
    pub async fn upsert<T: Serialize>(
        &self,
        sobject: &str,
        external_id_field: &str,
        external_id_value: &str,
        record: &T,
    ) -> Result<UpsertResult> {
        let span = self
            .client
            .config()
            .span(|| info_span!("upsert", sobject, external_id_field, external_id_value));
        async move {
            if !soql::is_safe_sobject_name(sobject) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_SOBJECT".to_string(),
                    message: "Invalid SObject name".to_string(),
                }));
            }
            if !soql::is_safe_field_name(external_id_field) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_FIELD".to_string(),
                    message: "Invalid external ID field name".to_string(),
                }));
            }
            // URL-encode the external ID value to handle special characters
            let encoded_value = url_security::encode_param(external_id_value);
            let path = format!(
                "sobjects/{}/{}/{}",
                sobject, external_id_field, encoded_value
            );
            let url = self.client.rest_url(&path);
            let request = self.client.patch(&url).json(record)?;
            let response = self.client.execute(request).await?;

            // Upsert returns 201 Created, 200 OK (updated), or 204 No Content (updated, older APIs)
            let status = response.status();
            if status == 201 || status == 200 {
                // 201 Created or 200 Updated - response body has the result
                let result: UpsertResult = response.json().await?;
                Ok(result)
            } else if status == 204 {
                // Updated - no response body
                Ok(UpsertResult {
                    id: external_id_value.to_string(),
                    success: true,
                    created: false,
                    errors: vec![],
                })
            } else {
                Err(Error::new(ErrorKind::Salesforce {
                    error_code: "UPSERT_FAILED".to_string(),
                    message: format!("Unexpected status: {}", status),
                }))
            }
        }
        .instrument(span)
        .await
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use super::super::SalesforceRestClient;

    #[tokio::test]
    async fn test_upsert_created_201_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        let body = serde_json::json!({
            "id": "001xx000003DgAAAS",
            "success": true,
            "created": true,
            "errors": []
        });

        Mock::given(method("PATCH"))
            .and(path_regex(".*/sobjects/Account/ExtId__c/.*"))
            .respond_with(ResponseTemplate::new(201).set_body_json(&body))
            .mount(&mock_server)
            .await;

        let client = SalesforceRestClient::new(mock_server.uri(), "test-token").unwrap();
        let result = client
            .upsert(
                "Account",
                "ExtId__c",
                "ext-123",
                &serde_json::json!({"Name": "Test"}),
            )
            .await
            .expect("Upsert 201 should succeed");
        assert!(result.created);
        assert_eq!(result.id, "001xx000003DgAAAS");
    }

    #[tokio::test]
    async fn test_upsert_updated_200_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        let body = serde_json::json!({
            "id": "001xx000003DgAAAS",
            "success": true,
            "created": false,
            "errors": []
        });

        Mock::given(method("PATCH"))
            .and(path_regex(".*/sobjects/Account/ExtId__c/.*"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&body))
            .mount(&mock_server)
            .await;

        let client = SalesforceRestClient::new(mock_server.uri(), "test-token").unwrap();
        let result = client
            .upsert(
                "Account",
                "ExtId__c",
                "ext-123",
                &serde_json::json!({"Name": "Updated"}),
            )
            .await
            .expect("Upsert 200 should succeed");
        assert!(!result.created);
        assert_eq!(result.id, "001xx000003DgAAAS");
    }

    #[tokio::test]
    async fn test_upsert_updated_204_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        Mock::given(method("PATCH"))
            .and(path_regex(".*/sobjects/Account/ExtId__c/.*"))
            .respond_with(ResponseTemplate::new(204))
            .mount(&mock_server)
            .await;

        let client = SalesforceRestClient::new(mock_server.uri(), "test-token").unwrap();
        let result = client
            .upsert(
                "Account",
                "ExtId__c",
                "ext-123",
                &serde_json::json!({"Name": "Updated"}),
            )
            .await
            .expect("Upsert 204 should succeed");
        assert!(!result.created);
    }

    #[tokio::test]
    async fn test_upsert_invalid_sobject() {
        let client = SalesforceRestClient::new("https://test.salesforce.com", "token").unwrap();
        let result = client
            .upsert("Bad'; DROP--", "ExtId__c", "123", &serde_json::json!({}))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("INVALID_SOBJECT"));
    }

    #[tokio::test]
    async fn test_upsert_invalid_field() {
        let client = SalesforceRestClient::new("https://test.salesforce.com", "token").unwrap();
        let result = client
            .upsert("Account", "Bad'; DROP--", "123", &serde_json::json!({}))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("INVALID_FIELD"));
    }
}

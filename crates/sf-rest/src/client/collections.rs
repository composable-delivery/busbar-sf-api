use serde::{de::DeserializeOwned, Serialize};
use tracing::{info_span, Instrument};

use busbar_sf_client::security::{soql, url as url_security};

use crate::collections::{CollectionRequest, CollectionResult};
use crate::error::{Error, ErrorKind, Result};

impl super::SalesforceRestClient {
    /// Create multiple records in a single request (up to 200).
    pub async fn create_multiple<T: Serialize>(
        &self,
        sobject: &str,
        records: &[T],
        all_or_none: bool,
    ) -> Result<Vec<CollectionResult>> {
        let span = self
            .client
            .config()
            .span(|| info_span!("create_multiple", sobject, all_or_none));
        async move {
            if !soql::is_safe_sobject_name(sobject) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_SOBJECT".to_string(),
                    message: "Invalid SObject name".to_string(),
                }));
            }
            let request = CollectionRequest {
                all_or_none,
                records: records
                    .iter()
                    .map(|r| {
                        let mut value = serde_json::to_value(r).unwrap_or(serde_json::Value::Null);
                        if let serde_json::Value::Object(ref mut map) = value {
                            map.insert(
                                "attributes".to_string(),
                                serde_json::json!({"type": sobject}),
                            );
                        }
                        value
                    })
                    .collect(),
            };
            self.client
                .rest_post("composite/sobjects", &request)
                .await
                .map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Update multiple records in a single request (up to 200).
    pub async fn update_multiple<T: Serialize>(
        &self,
        sobject: &str,
        records: &[(String, T)], // (id, record)
        all_or_none: bool,
    ) -> Result<Vec<CollectionResult>> {
        let span = self
            .client
            .config()
            .span(|| info_span!("update_multiple", sobject, all_or_none));
        async move {
            if !soql::is_safe_sobject_name(sobject) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_SOBJECT".to_string(),
                    message: "Invalid SObject name".to_string(),
                }));
            }
            // Validate all IDs
            for (id, _) in records {
                if !url_security::is_valid_salesforce_id(id) {
                    return Err(Error::new(ErrorKind::Salesforce {
                        error_code: "INVALID_ID".to_string(),
                        message: "Invalid Salesforce ID format".to_string(),
                    }));
                }
            }
            let request = CollectionRequest {
                all_or_none,
                records: records
                    .iter()
                    .map(|(id, r)| {
                        let mut value = serde_json::to_value(r).unwrap_or(serde_json::Value::Null);
                        if let serde_json::Value::Object(ref mut map) = value {
                            map.insert(
                                "attributes".to_string(),
                                serde_json::json!({"type": sobject}),
                            );
                            map.insert("Id".to_string(), serde_json::json!(id));
                        }
                        value
                    })
                    .collect(),
            };

            let url = self.client.rest_url("composite/sobjects");
            let request_builder = self.client.patch(&url).json(&request)?;
            let response = self.client.execute(request_builder).await?;
            response.json().await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Delete multiple records in a single request (up to 200).
    pub async fn delete_multiple(
        &self,
        ids: &[&str],
        all_or_none: bool,
    ) -> Result<Vec<CollectionResult>> {
        let span = self.client.config().span(|| info_span!("delete_multiple"));
        async move {
            // Validate all IDs before proceeding
            for id in ids {
                if !url_security::is_valid_salesforce_id(id) {
                    return Err(Error::new(ErrorKind::Salesforce {
                        error_code: "INVALID_ID".to_string(),
                        message: "Invalid Salesforce ID format".to_string(),
                    }));
                }
            }
            let ids_param = ids.join(",");
            let url = format!(
                "{}/services/data/v{}/composite/sobjects?ids={}&allOrNone={}",
                self.client.instance_url(),
                self.client.api_version(),
                ids_param,
                all_or_none
            );
            let request = self.client.delete(&url);
            let response = self.client.execute(request).await?;
            response.json().await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Get multiple records by ID in a single request (up to 2000).
    pub async fn get_multiple<T: DeserializeOwned>(
        &self,
        sobject: &str,
        ids: &[&str],
        fields: &[&str],
    ) -> Result<Vec<T>> {
        let span = self
            .client
            .config()
            .span(|| info_span!("get_multiple", sobject));
        async move {
            if !soql::is_safe_sobject_name(sobject) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_SOBJECT".to_string(),
                    message: "Invalid SObject name".to_string(),
                }));
            }
            // Validate all IDs
            for id in ids {
                if !url_security::is_valid_salesforce_id(id) {
                    return Err(Error::new(ErrorKind::Salesforce {
                        error_code: "INVALID_ID".to_string(),
                        message: "Invalid Salesforce ID format".to_string(),
                    }));
                }
            }
            // Validate and filter field names
            let safe_fields: Vec<&str> = soql::filter_safe_fields(fields.iter().copied()).collect();
            if safe_fields.is_empty() {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_FIELDS".to_string(),
                    message: "No valid field names provided".to_string(),
                }));
            }
            let ids_param = ids.join(",");
            let fields_param = safe_fields.join(",");
            let url = format!(
                "{}/services/data/v{}/composite/sobjects/{}?ids={}&fields={}",
                self.client.instance_url(),
                self.client.api_version(),
                sobject,
                ids_param,
                fields_param
            );
            // The SObject Collections GET response is a JSON array that may contain
            // null entries for records that could not be retrieved (deleted, no access, etc.).
            // Deserialize as Vec<Option<T>> and filter out the nulls.
            let results: Vec<Option<T>> = self.client.get_json(&url).await.map_err(Error::from)?;
            Ok(results.into_iter().flatten().collect())
        }
        .instrument(span)
        .await
    }
}

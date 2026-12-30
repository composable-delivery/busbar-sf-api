use tracing::{info_span, Instrument};

use busbar_sf_client::security::soql;

use crate::error::{Error, ErrorKind, Result};
use crate::invocable_actions::{
    InvocableActionCollection, InvocableActionDescribe, InvocableActionRequest,
    InvocableActionResult, InvocableActionTypeMap,
};

impl super::SalesforceRestClient {
    /// List all standard invocable actions.
    ///
    /// Returns a collection of all standard actions available in the org.
    pub async fn list_standard_actions(&self) -> Result<InvocableActionCollection> {
        let span = self
            .client
            .config()
            .span(|| info_span!("list_standard_actions"));
        async move {
            self.client
                .rest_get("actions/standard")
                .await
                .map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// List custom invocable action type categories.
    ///
    /// Returns a map of category names (e.g., "apex", "flow") to their
    /// sub-resource URLs. Use `list_custom_actions()` to get actual actions
    /// within a category.
    pub async fn list_custom_action_types(&self) -> Result<InvocableActionTypeMap> {
        let span = self
            .client
            .config()
            .span(|| info_span!("list_custom_action_types"));
        async move {
            self.client
                .rest_get("actions/custom")
                .await
                .map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// List custom invocable actions of a specific type.
    ///
    /// # Arguments
    /// * `action_type` - The action type category (e.g., "apex", "flow")
    pub async fn list_custom_actions(
        &self,
        action_type: &str,
    ) -> Result<InvocableActionCollection> {
        let span = self
            .client
            .config()
            .span(|| info_span!("list_custom_actions", action_type));
        async move {
            if !soql::is_safe_field_name(action_type) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_ACTION_TYPE".to_string(),
                    message: "Invalid action type name".to_string(),
                }));
            }
            let path = format!("actions/custom/{}", action_type);
            self.client.rest_get(&path).await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Describe a standard invocable action.
    pub async fn describe_standard_action(
        &self,
        action_name: &str,
    ) -> Result<InvocableActionDescribe> {
        let span = self
            .client
            .config()
            .span(|| info_span!("describe_standard_action", action_name));
        async move {
            if !soql::is_safe_field_name(action_name) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_ACTION".to_string(),
                    message: "Invalid action name".to_string(),
                }));
            }
            let path = format!("actions/standard/{}", action_name);
            self.client.rest_get(&path).await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Describe a custom invocable action.
    ///
    /// Custom actions are organized by type (e.g., "apex", "flow"). Both the
    /// action type and action name are required.
    pub async fn describe_custom_action(
        &self,
        action_type: &str,
        action_name: &str,
    ) -> Result<InvocableActionDescribe> {
        let span = self
            .client
            .config()
            .span(|| info_span!("describe_custom_action", action_type, action_name));
        async move {
            if !soql::is_safe_field_name(action_type) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_ACTION_TYPE".to_string(),
                    message: "Invalid action type name".to_string(),
                }));
            }
            if !soql::is_safe_field_name(action_name) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_ACTION".to_string(),
                    message: "Invalid action name".to_string(),
                }));
            }
            let path = format!("actions/custom/{}/{}", action_type, action_name);
            self.client.rest_get(&path).await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Invoke a standard action.
    ///
    /// Returns a vector of results (one per input).
    pub async fn invoke_standard_action(
        &self,
        action_name: &str,
        request: &InvocableActionRequest,
    ) -> Result<Vec<InvocableActionResult>> {
        let span = self
            .client
            .config()
            .span(|| info_span!("invoke_standard_action", action_name));
        async move {
            if !soql::is_safe_field_name(action_name) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_ACTION".to_string(),
                    message: "Invalid action name".to_string(),
                }));
            }
            let path = format!("actions/standard/{}", action_name);
            self.client
                .rest_post(&path, request)
                .await
                .map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Invoke a custom action.
    ///
    /// Custom actions are organized by type. Both the action type and action
    /// name are required.
    ///
    /// Returns a vector of results (one per input).
    pub async fn invoke_custom_action(
        &self,
        action_type: &str,
        action_name: &str,
        request: &InvocableActionRequest,
    ) -> Result<Vec<InvocableActionResult>> {
        let span = self
            .client
            .config()
            .span(|| info_span!("invoke_custom_action", action_type, action_name));
        async move {
            if !soql::is_safe_field_name(action_type) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_ACTION_TYPE".to_string(),
                    message: "Invalid action type name".to_string(),
                }));
            }
            if !soql::is_safe_field_name(action_name) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_ACTION".to_string(),
                    message: "Invalid action name".to_string(),
                }));
            }
            let path = format!("actions/custom/{}/{}", action_type, action_name);
            self.client
                .rest_post(&path, request)
                .await
                .map_err(Into::into)
        }
        .instrument(span)
        .await
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use super::super::SalesforceRestClient;

    #[tokio::test]
    async fn test_describe_standard_action_invalid_name() {
        let client = SalesforceRestClient::new("https://test.salesforce.com", "token").unwrap();
        let result = client.describe_standard_action("Bad'; DROP--").await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("INVALID_ACTION"));
    }

    #[tokio::test]
    async fn test_describe_custom_action_invalid_type() {
        let client = SalesforceRestClient::new("https://test.salesforce.com", "token").unwrap();
        let result = client
            .describe_custom_action("Bad'; DROP--", "myAction")
            .await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("INVALID_ACTION_TYPE"));
    }

    #[tokio::test]
    async fn test_describe_custom_action_invalid_name() {
        let client = SalesforceRestClient::new("https://test.salesforce.com", "token").unwrap();
        let result = client.describe_custom_action("apex", "Bad'; DROP--").await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("INVALID_ACTION"));
    }

    #[tokio::test]
    async fn test_invoke_standard_action_invalid_name() {
        let client = SalesforceRestClient::new("https://test.salesforce.com", "token").unwrap();
        let request = crate::invocable_actions::InvocableActionRequest {
            inputs: vec![serde_json::json!({"text": "hello"})],
        };
        let result = client
            .invoke_standard_action("Bad'; DROP--", &request)
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("INVALID_ACTION"));
    }

    #[tokio::test]
    async fn test_invoke_custom_action_invalid_type() {
        let client = SalesforceRestClient::new("https://test.salesforce.com", "token").unwrap();
        let request = crate::invocable_actions::InvocableActionRequest {
            inputs: vec![serde_json::json!({"text": "hello"})],
        };
        let result = client
            .invoke_custom_action("Bad'; DROP--", "myAction", &request)
            .await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("INVALID_ACTION_TYPE"));
    }

    #[tokio::test]
    async fn test_list_standard_actions_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        let body = serde_json::json!({
            "actions": [
                {"name": "chatterPost", "label": "Post to Chatter", "type": "CHATTERPOST"},
                {"name": "emailSimple", "label": "Send Email", "type": "EMAILSIMPLE"}
            ]
        });

        Mock::given(method("GET"))
            .and(path_regex(".*/actions/standard$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&body))
            .mount(&mock_server)
            .await;

        let client = SalesforceRestClient::new(mock_server.uri(), "test-token").unwrap();
        let result = client
            .list_standard_actions()
            .await
            .expect("list_standard_actions should succeed");
        assert_eq!(result.actions.len(), 2);
        assert_eq!(result.actions[0].name, "chatterPost");
    }

    #[tokio::test]
    async fn test_list_custom_action_types_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        let body = serde_json::json!({
            "apex": "/services/data/v68.0/actions/custom/apex",
            "flow": "/services/data/v68.0/actions/custom/flow"
        });

        Mock::given(method("GET"))
            .and(path_regex(".*/actions/custom$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&body))
            .mount(&mock_server)
            .await;

        let client = SalesforceRestClient::new(mock_server.uri(), "test-token").unwrap();
        let result = client
            .list_custom_action_types()
            .await
            .expect("list_custom_action_types should succeed");
        assert_eq!(result.len(), 2);
        assert!(result.contains_key("flow"));
    }

    #[tokio::test]
    async fn test_list_custom_actions_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        let body = serde_json::json!({
            "actions": [{
                "name": "myCustomAction",
                "label": "My Custom Action",
                "type": "APEX"
            }]
        });

        Mock::given(method("GET"))
            .and(path_regex(".*/actions/custom/apex$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&body))
            .mount(&mock_server)
            .await;

        let client = SalesforceRestClient::new(mock_server.uri(), "test-token").unwrap();
        let result = client
            .list_custom_actions("apex")
            .await
            .expect("list_custom_actions should succeed");
        assert_eq!(result.actions.len(), 1);
    }

    #[tokio::test]
    async fn test_list_custom_actions_invalid_type() {
        let client = SalesforceRestClient::new("https://test.salesforce.com", "token").unwrap();
        let result = client.list_custom_actions("Bad'; DROP--").await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("INVALID_ACTION_TYPE"));
    }

    #[tokio::test]
    async fn test_describe_standard_action_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        let body = serde_json::json!({
            "name": "chatterPost",
            "label": "Post to Chatter",
            "type": "APEX",
            "inputs": [{
                "name": "text",
                "label": "Post Text",
                "type": "STRING",
                "required": true,
                "description": "The text to post"
            }],
            "outputs": []
        });

        Mock::given(method("GET"))
            .and(path_regex(".*/actions/standard/chatterPost$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&body))
            .mount(&mock_server)
            .await;

        let client = SalesforceRestClient::new(mock_server.uri(), "test-token").unwrap();
        let result = client
            .describe_standard_action("chatterPost")
            .await
            .expect("describe_standard_action should succeed");
        assert_eq!(result.name, "chatterPost");
        assert_eq!(result.inputs.len(), 1);
    }

    #[tokio::test]
    async fn test_describe_custom_action_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        let body = serde_json::json!({
            "name": "myCustomAction",
            "label": "My Custom Action",
            "type": "APEX",
            "inputs": [],
            "outputs": []
        });

        Mock::given(method("GET"))
            .and(path_regex(".*/actions/custom/apex/myCustomAction$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&body))
            .mount(&mock_server)
            .await;

        let client = SalesforceRestClient::new(mock_server.uri(), "test-token").unwrap();
        let result = client
            .describe_custom_action("apex", "myCustomAction")
            .await
            .expect("describe_custom_action should succeed");
        assert_eq!(result.name, "myCustomAction");
    }

    #[tokio::test]
    async fn test_invoke_standard_action_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        let body = serde_json::json!([{
            "actionName": "chatterPost",
            "errors": [],
            "isSuccess": true,
            "outputValues": {"feedItemId": "0D5xx0000000001"}
        }]);

        Mock::given(method("POST"))
            .and(path_regex(".*/actions/standard/chatterPost$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&body))
            .mount(&mock_server)
            .await;

        let client = SalesforceRestClient::new(mock_server.uri(), "test-token").unwrap();
        let request = crate::invocable_actions::InvocableActionRequest {
            inputs: vec![serde_json::json!({"text": "Hello World"})],
        };
        let result = client
            .invoke_standard_action("chatterPost", &request)
            .await
            .expect("invoke_standard_action should succeed");
        assert_eq!(result.len(), 1);
        assert!(result[0].is_success);
    }

    #[tokio::test]
    async fn test_invoke_custom_action_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        let body = serde_json::json!([{
            "actionName": "myAction",
            "errors": [],
            "isSuccess": true,
            "outputValues": null
        }]);

        Mock::given(method("POST"))
            .and(path_regex(".*/actions/custom/apex/myAction$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&body))
            .mount(&mock_server)
            .await;

        let client = SalesforceRestClient::new(mock_server.uri(), "test-token").unwrap();
        let request = crate::invocable_actions::InvocableActionRequest {
            inputs: vec![serde_json::json!({"param": "value"})],
        };
        let result = client
            .invoke_custom_action("apex", "myAction", &request)
            .await
            .expect("invoke_custom_action should succeed");
        assert_eq!(result.len(), 1);
        assert!(result[0].is_success);
    }
}

use tracing::{info_span, Instrument};

use busbar_sf_client::security::soql;

use crate::error::{Error, ErrorKind, Result};
use crate::knowledge::{
    DataCategory, DataCategoryGroupsResponse, KnowledgeArticlesResponse, KnowledgeSettings,
};

/// The only SObject the org accepts for the `sObjectName` parameter of the
/// data category resources.
const DATA_CATEGORY_SOBJECT: &str = "KnowledgeArticleVersion";

fn invalid_name(error_code: &str, message: &str) -> Error {
    Error::new(ErrorKind::Salesforce {
        error_code: error_code.to_string(),
        message: message.to_string(),
    })
}

impl super::SalesforceRestClient {
    /// Get knowledge management settings.
    pub async fn knowledge_settings(&self) -> Result<KnowledgeSettings> {
        let span = self
            .client
            .config()
            .span(|| info_span!("knowledge_settings"));
        async move {
            self.client
                .rest_get("knowledgeManagement/settings")
                .await
                .map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// List knowledge articles, optionally filtering by query string and channel.
    ///
    /// `language` is sent as the `Accept-Language` header, which the resource
    /// requires (for example `en-US`).
    ///
    /// # Errors
    ///
    /// Returns the org's error when the request is refused.
    pub async fn knowledge_articles(
        &self,
        language: &str,
        query: Option<&str>,
        channel: Option<&str>,
    ) -> Result<KnowledgeArticlesResponse> {
        let span = self
            .client
            .config()
            .span(|| info_span!("knowledge_articles", language));
        async move {
            let url = self.client.rest_url("support/knowledgeArticles");
            let mut request = self
                .client
                .get(&url)
                .header("Accept", "application/json")
                .header("Accept-Language", language);
            if let Some(q) = query {
                request = request.query("q", q);
            }
            if let Some(ch) = channel {
                request = request.query("channel", ch);
            }
            let response = self.client.execute(request).await?;
            response.json().await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Get the data category groups used by Knowledge articles.
    ///
    /// With `top_categories_only` true, each top category's `child_categories`
    /// is `None`; with false it holds the child categories.
    ///
    /// # Errors
    ///
    /// Returns the org's error when the request is refused.
    pub async fn data_category_groups(
        &self,
        top_categories_only: bool,
    ) -> Result<DataCategoryGroupsResponse> {
        let span = self
            .client
            .config()
            .span(|| info_span!("data_category_groups"));
        async move {
            let url = self.client.rest_url("support/dataCategoryGroups");
            let request = self
                .client
                .get(&url)
                .header("Accept", "application/json")
                .query("sObjectName", DATA_CATEGORY_SOBJECT)
                .query("topCategoriesOnly", top_categories_only.to_string());
            let response = self.client.execute(request).await?;
            response.json().await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Get one data category of a group, with its child categories.
    ///
    /// # Errors
    ///
    /// Returns an error when `group` or `category` is not a safe name, or the
    /// org's error when the request is refused.
    pub async fn data_category(&self, group: &str, category: &str) -> Result<DataCategory> {
        let span = self
            .client
            .config()
            .span(|| info_span!("data_category", group, category));
        async move {
            if !soql::is_safe_field_name(group) {
                return Err(invalid_name(
                    "INVALID_GROUP",
                    "Invalid data category group name",
                ));
            }
            if !soql::is_safe_field_name(category) {
                return Err(invalid_name(
                    "INVALID_CATEGORY",
                    "Invalid data category name",
                ));
            }
            let url = self.client.rest_url(&format!(
                "support/dataCategoryGroups/{group}/dataCategories/{category}"
            ));
            let request = self
                .client
                .get(&url)
                .header("Accept", "application/json")
                .query("sObjectName", DATA_CATEGORY_SOBJECT);
            let response = self.client.execute(request).await?;
            response.json().await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use super::super::SalesforceRestClient;
    use wiremock::matchers::{header, method, path_regex, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn fixture_response(body: &str) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_raw(body.to_string(), "application/json")
    }

    #[tokio::test]
    async fn data_category_rejects_unsafe_group() {
        let client = SalesforceRestClient::new("https://test.salesforce.com", "token").unwrap();
        let result = client.data_category("Bad'; DROP--", "Category").await;
        assert!(result.unwrap_err().to_string().contains("INVALID_GROUP"));
    }

    #[tokio::test]
    async fn data_category_rejects_unsafe_category() {
        let client = SalesforceRestClient::new("https://test.salesforce.com", "token").unwrap();
        let result = client.data_category("Group", "Bad'; DROP--").await;
        assert!(result.unwrap_err().to_string().contains("INVALID_CATEGORY"));
    }

    #[tokio::test]
    async fn knowledge_settings_sends_get() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path_regex(".*/knowledgeManagement/settings$"))
            .respond_with(fixture_response(include_str!(
                "../../tests/fixtures/knowledge-settings.json"
            )))
            .mount(&server)
            .await;

        let client = SalesforceRestClient::new(server.uri(), "test-token").unwrap();
        let settings = client.knowledge_settings().await.unwrap();
        assert!(settings.knowledge_enabled);
    }

    #[tokio::test]
    async fn knowledge_articles_sends_language_header_and_query() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path_regex(".*/support/knowledgeArticles$"))
            .and(header("Accept-Language", "en-US"))
            .and(query_param("q", "test"))
            .and(query_param("channel", "App"))
            .respond_with(fixture_response(include_str!(
                "../../tests/fixtures/knowledge-articles-query.json"
            )))
            .expect(1)
            .mount(&server)
            .await;

        let client = SalesforceRestClient::new(server.uri(), "test-token").unwrap();
        let page = client
            .knowledge_articles("en-US", Some("test"), Some("App"))
            .await
            .unwrap();
        assert!(page.articles.is_empty());
    }

    #[tokio::test]
    async fn data_category_groups_sends_sobject_name_and_top_only() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path_regex(".*/support/dataCategoryGroups$"))
            .and(query_param("sObjectName", "KnowledgeArticleVersion"))
            .and(query_param("topCategoriesOnly", "false"))
            .respond_with(fixture_response(include_str!(
                "../../tests/fixtures/data-category-groups-top-only-false.json"
            )))
            .expect(1)
            .mount(&server)
            .await;

        let client = SalesforceRestClient::new(server.uri(), "test-token").unwrap();
        let groups = client.data_category_groups(false).await.unwrap();
        assert_eq!(groups.category_groups[0].name, "BusbarIntTest_Categories");
    }

    #[tokio::test]
    async fn data_category_requests_one_category() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path_regex(
                ".*/support/dataCategoryGroups/BusbarIntTest_Categories/dataCategories/TestCategory$",
            ))
            .and(query_param("sObjectName", "KnowledgeArticleVersion"))
            .respond_with(fixture_response(include_str!(
                "../../tests/fixtures/data-category-detail.json"
            )))
            .expect(1)
            .mount(&server)
            .await;

        let client = SalesforceRestClient::new(server.uri(), "test-token").unwrap();
        let category = client
            .data_category("BusbarIntTest_Categories", "TestCategory")
            .await
            .unwrap();
        assert_eq!(category.name, "TestCategory");
    }
}

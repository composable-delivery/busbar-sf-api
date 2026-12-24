//! Knowledge Management types for the Salesforce REST API.

use serde::{Deserialize, Deserializer, Serialize};

/// Deserialize `null` as the default value for the type (e.g., empty Vec).
fn null_as_default<'de, D, T>(deserializer: D) -> std::result::Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

/// Knowledge management settings.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct KnowledgeSettings {
    #[serde(rename = "defaultLanguage", default)]
    pub default_language: Option<String>,
    #[serde(rename = "knowledgeEnabled", default)]
    pub knowledge_enabled: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub languages: Vec<KnowledgeLanguage>,
}

/// A language the org's Knowledge base supports.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct KnowledgeLanguage {
    pub active: bool,
    /// The user translations are assigned to, when one is set.
    #[serde(rename = "assigneeId")]
    pub assignee_id: Option<String>,
    /// The language code, such as `en_US`.
    pub name: String,
}

/// Response from knowledge articles endpoint.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct KnowledgeArticlesResponse {
    pub articles: Vec<KnowledgeArticle>,
    #[serde(rename = "currentPageUrl")]
    pub current_page_url: String,
    #[serde(rename = "nextPageUrl")]
    pub next_page_url: Option<String>,
    #[serde(rename = "pageNumber")]
    pub page_number: u32,
}

/// A knowledge article.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct KnowledgeArticle {
    pub id: String,
    #[serde(rename = "articleNumber")]
    pub article_number: String,
    pub title: String,
    #[serde(rename = "urlName")]
    pub url_name: String,
    pub summary: Option<String>,
    pub url: String,
    /// The data categories the article is classified under, as the org sends them.
    #[serde(rename = "categoryGroups")]
    pub category_groups: Vec<serde_json::Value>,
    #[serde(rename = "lastPublishedDate")]
    pub last_published_date: String,
    #[serde(rename = "nextReviewDate")]
    pub next_review_date: Option<String>,
    #[serde(rename = "upVoteCount")]
    pub up_vote_count: u64,
    #[serde(rename = "downVoteCount")]
    pub down_vote_count: u64,
    #[serde(rename = "viewCount")]
    pub view_count: u64,
    #[serde(rename = "viewScore")]
    pub view_score: f64,
}

/// Response from data category groups endpoint.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DataCategoryGroupsResponse {
    #[serde(rename = "categoryGroups")]
    pub category_groups: Vec<DataCategoryGroup>,
}

/// A data category group and its top-level categories.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DataCategoryGroup {
    pub id: String,
    pub name: String,
    pub label: String,
    #[serde(rename = "objectUsage")]
    pub object_usage: String,
    #[serde(rename = "topCategories")]
    pub top_categories: Vec<DataCategory>,
}

/// A data category.
///
/// `child_categories` is `None` when the reply lists only top categories
/// (`topCategoriesOnly=true`), and an array, possibly empty, otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct DataCategory {
    pub id: String,
    pub name: String,
    pub label: String,
    pub url: String,
    #[serde(rename = "childCategories")]
    pub child_categories: Option<Vec<DataCategory>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knowledge_settings_real_reply() {
        let settings: KnowledgeSettings =
            serde_json::from_str(include_str!("../tests/fixtures/knowledge-settings.json"))
                .unwrap();
        assert!(settings.knowledge_enabled);
        assert_eq!(settings.default_language.as_deref(), Some("en_US"));
        assert_eq!(settings.languages.len(), 1);
        assert_eq!(settings.languages[0].name, "en_US");
        assert!(settings.languages[0].active);
        assert_eq!(settings.languages[0].assignee_id, None);
    }

    #[test]
    fn knowledge_articles_real_reply() {
        let page: KnowledgeArticlesResponse =
            serde_json::from_str(include_str!("../tests/fixtures/knowledge-articles.json"))
                .unwrap();
        assert!(page.articles.is_empty());
        assert_eq!(page.page_number, 1);
        assert_eq!(page.next_page_url, None);
        assert!(page
            .current_page_url
            .ends_with("/support/knowledgeArticles"));
    }

    #[test]
    fn knowledge_articles_published_real_reply() {
        let page: KnowledgeArticlesResponse = serde_json::from_str(include_str!(
            "../tests/fixtures/knowledge-articles-published.json"
        ))
        .unwrap();
        let article = &page.articles[0];
        assert_eq!(article.url_name, "busbar-integration-test-article");
        assert_eq!(article.title, "Busbar Integration Test Article");
        assert_eq!(article.summary, None);
        assert_eq!(article.next_review_date, None);
        assert!(article.category_groups.is_empty());
    }

    #[test]
    fn knowledge_articles_query_real_reply() {
        let page: KnowledgeArticlesResponse = serde_json::from_str(include_str!(
            "../tests/fixtures/knowledge-articles-query.json"
        ))
        .unwrap();
        assert!(page.current_page_url.contains("q=test"));
    }

    #[test]
    fn data_category_groups_real_reply() {
        let response: DataCategoryGroupsResponse =
            serde_json::from_str(include_str!("../tests/fixtures/data-category-groups.json"))
                .unwrap();
        let group = &response.category_groups[0];
        assert_eq!(group.name, "BusbarIntTest_Categories");
        assert_eq!(group.object_usage, "KnowledgeArticleVersion");
        assert_eq!(group.top_categories[0].name, "TestCategory");
        assert_eq!(group.top_categories[0].child_categories, None);
    }

    #[test]
    fn data_category_groups_real_reply_with_children() {
        let response: DataCategoryGroupsResponse = serde_json::from_str(include_str!(
            "../tests/fixtures/data-category-groups-top-only-false.json"
        ))
        .unwrap();
        let top = &response.category_groups[0].top_categories[0];
        assert_eq!(top.child_categories.as_deref().map(<[_]>::len), Some(0));
    }

    #[test]
    fn data_category_real_reply() {
        let category: DataCategory =
            serde_json::from_str(include_str!("../tests/fixtures/data-category-detail.json"))
                .unwrap();
        assert_eq!(category.id, "02ndh000002waA1");
        assert_eq!(category.label, "Test Category");
        assert!(category.child_categories.is_some_and(|c| c.is_empty()));
    }
}

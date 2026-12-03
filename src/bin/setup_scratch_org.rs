//! One-time scratch org setup for integration tests.
//!
//! Run this after creating a new scratch org to deploy test metadata
//! and create test data. Idempotent — safe to re-run.
//!
//! ```sh
//! export SF_AUTH_URL='force://PlatformCLI::...'
//! cargo run --bin setup-scratch-org
//! ```

use busbar_sf_auth::{Credentials, SalesforceCredentials};
use busbar_sf_metadata::{DeployOptions, MetadataClient, API_VERSION};
use busbar_sf_rest::SalesforceRestClient;
use busbar_sf_tooling::ToolingClient;
use std::io::Write;
use std::time::Duration;

const TEST_ACCOUNT_NAMES: &[&str] = &[
    "BusbarIntTest_Alpha Corp",
    "BusbarIntTest_Beta Industries",
    "BusbarIntTest_Gamma Solutions",
];

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt::init();

    println!("Setting up scratch org for integration tests...\n");

    let auth_url = std::env::var("SF_AUTH_URL").unwrap_or_else(|_| {
        eprintln!("Error: SF_AUTH_URL environment variable is not set.");
        eprintln!();
        eprintln!("  1. Authenticate: sf org login web -d");
        eprintln!("  2. Get auth URL: sf org display --verbose");
        eprintln!("  3. Export:       export SF_AUTH_URL='force://...'");
        std::process::exit(1);
    });

    let creds = SalesforceCredentials::from_sfdx_auth_url(&auth_url)
        .await
        .unwrap_or_else(|e| {
            eprintln!("Error: Failed to authenticate: {e}");
            std::process::exit(1);
        });

    println!("  Authenticated to {}\n", creds.instance_url());

    // 1. Create test accounts
    print!("  Creating test accounts... ");
    let count = ensure_test_accounts(&creds).await;
    println!("{count} accounts ready");

    // 2. Deploy test metadata (list view, external ID, workflow rule, approval process)
    print!("  Deploying test metadata... ");
    deploy_test_metadata(&creds).await;
    println!("done");

    // 3. Deploy data category group (separate deploy — different metadata type)
    print!("  Deploying data category group... ");
    deploy_data_category_group(&creds).await;
    println!("done");

    // 4. Create the invocable Apex action
    print!("  Creating invocable Apex action... ");
    ensure_invocable_apex_class(&creds).await;
    println!("done");

    // 5. Publish a Knowledge article
    print!("  Publishing Knowledge article... ");
    ensure_published_article(&creds).await;
    println!("done");

    println!("\nScratch org setup complete.");
}

const ECHO_CLASS_NAME: &str = "BusbarIntTestEcho";

/// Apex class with one invocable method that returns the list it receives.
const ECHO_CLASS_BODY: &str = "public class BusbarIntTestEcho {
    @InvocableMethod(label='Busbar Integration Test Echo' description='Returns the values it receives')
    public static List<String> echo(List<String> values) {
        return values;
    }
}";

const ARTICLE_TITLE: &str = "Busbar Integration Test Article";
const ARTICLE_URL_NAME: &str = "busbar-integration-test-article";

/// Create the Apex class `BusbarIntTestEcho` through the Tooling API unless it exists.
async fn ensure_invocable_apex_class(creds: &SalesforceCredentials) {
    let client = ToolingClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create Tooling client");

    let existing = client
        .get_apex_class_by_name(ECHO_CLASS_NAME)
        .await
        .expect("Query for the Apex class failed");
    if existing.is_some() {
        return;
    }

    client
        .create(
            "ApexClass",
            &serde_json::json!({"Name": ECHO_CLASS_NAME, "Body": ECHO_CLASS_BODY}),
        )
        .await
        .unwrap_or_else(|e| panic!("Failed to create Apex class {ECHO_CLASS_NAME}: {e}"));
}

/// Make the running user a Knowledge user, then create and publish the test article unless an
/// Online article with its URL name exists.
async fn ensure_published_article(creds: &SalesforceCredentials) {
    let client = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");

    let user_id = running_user_id(&client).await;
    ensure_knowledge_user(&client, &user_id).await;

    let online: Vec<serde_json::Value> = client
        .query_all(&format!(
            "SELECT Id FROM Knowledge__kav WHERE PublishStatus = 'Online' \
             AND UrlName = '{ARTICLE_URL_NAME}'"
        ))
        .await
        .expect("Query for the published article failed");
    if !online.is_empty() {
        return;
    }

    let drafts: Vec<serde_json::Value> = client
        .query_all(&format!(
            "SELECT Id FROM Knowledge__kav WHERE PublishStatus = 'Draft' \
             AND UrlName = '{ARTICLE_URL_NAME}'"
        ))
        .await
        .expect("Query for the draft article failed");
    let version_id = match drafts.first().and_then(|d| d["Id"].as_str()) {
        Some(id) => id.to_string(),
        None => client
            .create(
                "Knowledge__kav",
                &serde_json::json!({"Title": ARTICLE_TITLE, "UrlName": ARTICLE_URL_NAME}),
            )
            .await
            .unwrap_or_else(|e| panic!("Failed to create the Knowledge article: {e}")),
    };

    let request = busbar_sf_rest::InvocableActionRequest {
        inputs: vec![serde_json::json!({
            "articleVersionIdList": [version_id],
            "pubAction": "PUBLISH_ARTICLE",
        })],
    };
    let results = client
        .invoke_standard_action("publishKnowledgeArticles", &request)
        .await
        .unwrap_or_else(|e| panic!("publishKnowledgeArticles failed: {e}"));
    for result in &results {
        assert!(
            result.is_success,
            "publishKnowledgeArticles reported errors: {:?}",
            result.errors
        );
    }
}

/// The Id of the user the credentials belong to.
async fn running_user_id(client: &SalesforceRestClient) -> String {
    let info: serde_json::Value = client
        .inner()
        .get_json("/services/oauth2/userinfo")
        .await
        .expect("Failed to read the running user's identity");
    info["user_id"]
        .as_str()
        .expect("The userinfo reply has no user_id")
        .to_string()
}

/// Set `UserPermissionsKnowledgeUser` on the user when it is not set.
async fn ensure_knowledge_user(client: &SalesforceRestClient, user_id: &str) {
    let users: Vec<serde_json::Value> = client
        .query_all(&format!(
            "SELECT UserPermissionsKnowledgeUser FROM User WHERE Id = '{user_id}'"
        ))
        .await
        .expect("Query for the running user failed");
    let already = users
        .first()
        .and_then(|u| u["UserPermissionsKnowledgeUser"].as_bool())
        .expect("The running user was not returned");
    if already {
        return;
    }
    client
        .update(
            "User",
            user_id,
            &serde_json::json!({"UserPermissionsKnowledgeUser": true}),
        )
        .await
        .unwrap_or_else(|e| panic!("Failed to make the running user a Knowledge user: {e}"));
}

async fn ensure_test_accounts(creds: &SalesforceCredentials) -> usize {
    let client = SalesforceRestClient::new(creds.instance_url(), creds.access_token())
        .expect("Failed to create REST client");

    let existing: Vec<serde_json::Value> = client
        .query_all("SELECT Id, Name FROM Account WHERE Name LIKE 'BusbarIntTest_%' LIMIT 10")
        .await
        .expect("Query for test accounts failed");

    if existing.len() >= TEST_ACCOUNT_NAMES.len() {
        return existing.len();
    }

    let existing_names: Vec<String> = existing
        .iter()
        .filter_map(|r| r.get("Name").and_then(|v| v.as_str()).map(String::from))
        .collect();

    let mut total = existing.len();
    for name in TEST_ACCOUNT_NAMES {
        if !existing_names.iter().any(|n| n == name) {
            client
                .create("Account", &serde_json::json!({"Name": name}))
                .await
                .unwrap_or_else(|e| panic!("Failed to create account '{name}': {e}"));
            total += 1;
        }
    }
    total
}

/// Deploy test metadata: list view, AccountNumber external ID, workflow rule, approval process.
async fn deploy_test_metadata(creds: &SalesforceCredentials) {
    let client = MetadataClient::new(creds).expect("Failed to create Metadata client");

    let mut buf = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        zip.start_file("package.xml", options).unwrap();
        zip.write_all(
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<Package xmlns="http://soap.sforce.com/2006/04/metadata">
    <types>
        <members>Account</members>
        <name>CustomObject</name>
    </types>
    <types>
        <members>Account</members>
        <name>Workflow</name>
    </types>
    <types>
        <members>Account.BusbarIntTest_Approval</members>
        <name>ApprovalProcess</name>
    </types>
    <types>
        <members>Admin</members>
        <name>Profile</name>
    </types>
    <version>{API_VERSION}</version>
</Package>"#
            )
            .as_bytes(),
        )
        .unwrap();

        // Account object: list view + AccountNumber as external ID
        zip.start_file("objects/Account.object", options).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<CustomObject xmlns="http://soap.sforce.com/2006/04/metadata">
    <fields>
        <fullName>BusbarIntTestExtId__c</fullName>
        <externalId>true</externalId>
        <label>BusbarIntTest External ID</label>
        <type>Text</type>
        <length>255</length>
        <unique>true</unique>
    </fields>
    <listViews>
        <fullName>BusbarIntTest_AllAccounts</fullName>
        <filterScope>Everything</filterScope>
        <label>BusbarIntTest All Accounts</label>
    </listViews>
</CustomObject>"#,
        )
        .unwrap();

        // Workflow rule on Account (for process rules tests)
        zip.start_file("workflows/Account.workflow", options)
            .unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Workflow xmlns="http://soap.sforce.com/2006/04/metadata">
    <rules>
        <fullName>BusbarIntTest_AccountRule</fullName>
        <active>true</active>
        <criteriaItems>
            <field>Account.Name</field>
            <operation>startsWith</operation>
            <value>BusbarIntTest_ProcessRule</value>
        </criteriaItems>
        <description>Integration test workflow rule for process rules API tests</description>
        <triggerType>onCreateOrTriggeringUpdate</triggerType>
    </rules>
</Workflow>"#,
        )
        .unwrap();

        // Approval process on Account (for approval submit test)
        zip.start_file(
            "approvalProcesses/Account.BusbarIntTest_Approval.approvalProcess",
            options,
        )
        .unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<ApprovalProcess xmlns="http://soap.sforce.com/2006/04/metadata">
    <active>true</active>
    <allowRecall>true</allowRecall>
    <allowedSubmitters>
        <type>allInternalUsers</type>
    </allowedSubmitters>
    <approvalPageFields>
        <field>Name</field>
        <field>Owner</field>
    </approvalPageFields>
    <approvalStep>
        <allowDelegate>false</allowDelegate>
        <assignedApprover>
            <approver>
                <name>Owner</name>
                <type>relatedUserField</type>
            </approver>
            <whenMultipleApprovers>FirstResponse</whenMultipleApprovers>
        </assignedApprover>
        <label>Step 1</label>
        <name>Step_1</name>
    </approvalStep>
    <description>Integration test approval process</description>
    <label>BusbarIntTest Approval</label>
    <recordEditability>AdminOnly</recordEditability>
    <showApprovalHistory>true</showApprovalHistory>
</ApprovalProcess>"#,
        )
        .unwrap();

        // Admin profile: grant FLS for custom external ID field
        zip.start_file("profiles/Admin.profile", options).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Profile xmlns="http://soap.sforce.com/2006/04/metadata">
    <fieldPermissions>
        <editable>true</editable>
        <field>Account.BusbarIntTestExtId__c</field>
        <readable>true</readable>
    </fieldPermissions>
</Profile>"#,
        )
        .unwrap();

        zip.finish().unwrap();
    }

    let opts = DeployOptions {
        single_package: true,
        rollback_on_error: true,
        ignore_warnings: true,
        ..Default::default()
    };

    let result = client
        .deploy_and_wait(
            &buf,
            &opts,
            Duration::from_secs(120),
            Duration::from_secs(3),
        )
        .await
        .expect("Test metadata deploy failed");

    if !result.success {
        eprintln!(
            "\nTest metadata deploy failed. Status: {:?}, Errors: {:?}",
            result.status, result.details.component_failures
        );
        std::process::exit(1);
    }
}

/// Deploy a data category group (for Knowledge/data category API tests).
async fn deploy_data_category_group(creds: &SalesforceCredentials) {
    let client = MetadataClient::new(creds).expect("Failed to create Metadata client");

    let mut buf = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        zip.start_file("package.xml", options).unwrap();
        zip.write_all(
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<Package xmlns="http://soap.sforce.com/2006/04/metadata">
    <types>
        <members>BusbarIntTest_Categories</members>
        <name>DataCategoryGroup</name>
    </types>
    <version>{API_VERSION}</version>
</Package>"#
            )
            .as_bytes(),
        )
        .unwrap();

        zip.start_file(
            "datacategorygroups/BusbarIntTest_Categories.datacategorygroup",
            options,
        )
        .unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<DataCategoryGroup xmlns="http://soap.sforce.com/2006/04/metadata">
    <active>true</active>
    <dataCategory>
        <name>TestCategory</name>
        <label>Test Category</label>
    </dataCategory>
    <description>Integration test data categories</description>
    <label>BusbarIntTest Categories</label>
</DataCategoryGroup>"#,
        )
        .unwrap();

        zip.finish().unwrap();
    }

    let opts = DeployOptions {
        single_package: true,
        rollback_on_error: true,
        ignore_warnings: true,
        ..Default::default()
    };

    let result = client
        .deploy_and_wait(
            &buf,
            &opts,
            Duration::from_secs(120),
            Duration::from_secs(3),
        )
        .await
        .expect("DataCategoryGroup deploy failed");

    if !result.success {
        eprintln!(
            "\nDataCategoryGroup deploy failed. Status: {:?}, Errors: {:?}",
            result.status, result.details.component_failures
        );
        std::process::exit(1);
    }
}

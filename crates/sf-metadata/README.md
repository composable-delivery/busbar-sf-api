# busbar-sf-metadata

Salesforce Metadata API client (deploy/retrieve and related operations).

This crate is part of the **busbar-sf-api** workspace.

- Prefer the facade crate for most usage: https://crates.io/crates/busbar-sf-api
- Docs: https://docs.rs/busbar-sf-metadata
- Repo: https://github.com/composable-delivery/busbar-sf-api

## When to use this crate directly

Use `busbar-sf-metadata` if you only need metadata deploy/retrieve without pulling in the other APIs.

## Typed requests and replies

Every request and every reply is a typed value, written and read by `quick-xml`'s serde support inside a typed SOAP envelope. The messages of the API (`DeployOptions`, `DeployResult`, `RetrieveRequest`, `RetrieveResult`, `FileProperties`, `DescribeMetadataResult`, `DescribeValueTypeResult`, `SaveResult`, `Package` and the others) are the types `busbar-sf-types` generates from the API's declarations, re-exported at the root of this crate.

| Call | Takes | Returns |
|---|---|---|
| `deploy` | zip bytes, `&DeployOptions` | `AsyncResult` |
| `check_deploy_status`, `poll_deploy_status`, `deploy_and_wait` | the deployment's id | `DeployResult` |
| `cancel_deploy` | the deployment's id | `CancelDeployResult` |
| `deploy_recent_validation` | the validation's id | the new deployment's id |
| `retrieve`, `retrieve_unpackaged`, `retrieve_packaged` | `&RetrieveRequest`, a `&Package` manifest, or a package name and an API version | `AsyncResult` |
| `check_retrieve_status`, `poll_retrieve_status`, `retrieve_unpackaged_and_wait` | the retrieve's id | `RetrieveResult` |
| `describe_metadata`, `describe_value_type` | | `DescribeMetadataResult`, `DescribeValueTypeResult` |
| `list_metadata` | `&[ListMetadataQuery]` | `Vec<FileProperties>` |
| `create_metadata`, `update_metadata` | `&[T]` | `Vec<SaveResult>` |
| `upsert_metadata` | `&[T]` | `Vec<UpsertResult>` |
| `read_metadata` | full names | `Vec<Option<T>>`, `None` for a name the org holds no component for |
| `delete_metadata`, `rename_metadata` | a type name and full names | `Vec<DeleteResult>`, `SaveResult` |

`DeployOptions::default()` is every option false and no test level. An archive whose files are at its root needs `single_package`, and a production org needs `rollback_on_error`.

This crate enables no metadata component type. `T` is any type that implements `busbar_sf_types::traits::MetadataType`, so the component types that exist are the ones whose features you enable on the types crate:

```toml
[dependencies]
busbar-sf-metadata = "0.0.4"
busbar-sf-types = { version = "0.0.2", default-features = false, features = ["integration"] }
```

```rust
use busbar_sf_types::metadata::integration::RemoteSiteSetting;

let site = RemoteSiteSetting {
    full_name: Some("Billing".to_string()),
    is_active: true,
    url: "https://billing.example.com".to_string(),
    ..RemoteSiteSetting::default()
};
let results = client.create_metadata(&[site]).await?;
let read: Vec<Option<RemoteSiteSetting>> = client.read_metadata(&["Billing"]).await?;
```

## Optional Features

### `typed` - Deploy archives of typed components

The `typed` feature builds a deploy archive from values of the metadata types `busbar-sf-types` generates, and deploys it. Add the types crate too, with the feature of each type you deploy:

```toml
[dependencies]
busbar-sf-metadata = { version = "0.0.4", features = ["typed"] }
busbar-sf-types = { version = "0.0.2", features = ["objects", "integration"] }
```

Deploy one component, or several of one type:

```rust
use busbar_sf_metadata::DeployOptions;
use busbar_sf_types::metadata::objects::{
    CustomField, CustomObject, DeploymentStatus, FieldType, SharingModel,
};

// The elements an org requires of a new custom object.
let object = CustomObject {
    full_name: Some("Invoice__c".to_string()),
    label: Some("Invoice".to_string()),
    plural_label: Some("Invoices".to_string()),
    deployment_status: Some(DeploymentStatus::Deployed),
    sharing_model: Some(SharingModel::ReadWrite),
    name_field: Some(CustomField {
        label: Some("Invoice Name".to_string()),
        r#type: Some(FieldType::Text),
        ..CustomField::default()
    }),
    ..CustomObject::default()
};

// `check_only` validates the deployment and keeps nothing in the org.
let options = DeployOptions {
    check_only: true,
    rollback_on_error: true,
    single_package: true,
    ..DeployOptions::default()
};
let started = client.deploy_component(&object, &options).await?;
let result = client.check_deploy_status(&started.id, true).await?;
```

Components of several types go into one `ComponentArchive`, which is built without a client:

```rust
use busbar_sf_metadata::ComponentArchive;

let mut archive = ComponentArchive::new(client.api_version());
archive.add(&object)?.add(&remote_site_setting)?;

let zip: Vec<u8> = archive.to_zip()?; // package.xml and one file per component
let started = client.deploy_component_archive(&archive, &options).await?;
```

Each component is written as Metadata API XML by the types crate's writer, at the path its registry of metadata types gives (`objects/Invoice__c.object`), and `package.xml` is the generated `Package` type. The `fullName` is written as given, in the file name and in the manifest. The files are at the root of the zip file, so these methods send `singlePackage` true, and bytes from `to_zip` sent any other way need that option.

A type of org settings, such as `SecuritySettings`, has one component, named by its type: it is written to `settings/Security.settings` and listed in the manifest as the member `Security` of the type `Settings`. Its `fullName` is absent or is `Security`; another one is refused with `ErrorKind::UnexpectedFullName`, as is a `CustomLabels` component not named `CustomLabels`.

Only a type whose component is one XML file is deployed this way. The others are refused with `ErrorKind::UnsupportedComponent` before anything is sent:

| `UnsupportedReason` | Refused types | Examples |
|---|---|---|
| `Unregistered` | types whose descriptor names no type of the registry | |
| `ContentFile` | types with content files beside the metadata file | `ApexClass`, `StaticResource`, `LightningComponentBundle` |
| `Child` | types written inside their parent's file | `CustomField`, `CustomLabel` |
| `InSubdirectory` | types whose files are in subdirectories of the type's directory | `Report`, `Dashboard`, `Territory2Model` |
| `Folder` | folder types | `ReportFolder` |
| `OtherFileLayout` | types the registry gives a file layout this crate does not know: the adapters `computeApp`, `d360` and `enrichment` | `ComputeApp`, `DataStream`, `DataModelObject` |

Deploy those from a zip file you build, with `MetadataClient::deploy`.

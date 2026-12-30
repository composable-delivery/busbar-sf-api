//! The Metadata API's operations: the content of each operation's request element, and the
//! type its reply deserializes into.
//!
//! | Operation | Request | Reply |
//! |---|---|---|
//! | `deploy` | [`Deploy`] | [`AsyncResult`] |
//! | `checkDeployStatus` | [`CheckDeployStatus`] | [`DeployResult`] |
//! | `cancelDeploy` | [`CancelDeploy`] | [`CancelDeployResult`] |
//! | `deployRecentValidation` | [`DeployRecentValidation`] | the new deployment's id |
//! | `retrieve` | [`Retrieve`] | [`AsyncResult`] |
//! | `checkRetrieveStatus` | [`CheckRetrieveStatus`] | [`RetrieveResult`] |
//! | `listMetadata` | [`ListMetadata`] | each [`FileProperties`] |
//! | `describeMetadata` | [`DescribeMetadata`] | [`DescribeMetadataResult`] |
//! | `describeValueType` | [`DescribeValueType`] | [`DescribeValueTypeResult`] |
//! | `createMetadata`, `updateMetadata` | [`CreateMetadata`], [`UpdateMetadata`] | each [`SaveResult`] |
//! | `upsertMetadata` | [`UpsertMetadata`] | each [`UpsertResult`] |
//! | `readMetadata` | [`ReadMetadata`] | [`Records`] |
//! | `deleteMetadata` | [`DeleteMetadata`] | each [`DeleteResult`] |
//! | `renameMetadata` | [`RenameMetadata`] | [`SaveResult`] |

use std::fmt;
use std::marker::PhantomData;

use base64::display::Base64Display;
use base64::engine::general_purpose::STANDARD;
use busbar_sf_client::RetryCondition;
use busbar_sf_types::metadata::deploy::DeployOptions;
use busbar_sf_types::metadata::metadata_api::{
    AsyncResult, CancelDeployResult, DeleteResult, DeployResult, DescribeMetadataResult,
    DescribeValueTypeResult, FileProperties, ListMetadataQuery, RetrieveRequest, RetrieveResult,
    SaveResult, UpsertResult,
};
use busbar_sf_types::traits::MetadataType;
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::attributes::WithAttributes;
use crate::envelope::{Each, Operation, Single};
use crate::record::Record;

/// Bytes written as base64 text.
pub(crate) struct Base64<'a>(pub(crate) &'a [u8]);

impl Serialize for Base64<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&Base64Display::new(self.0, &STANDARD))
    }
}

/// A component inside a request: its own elements, and its type's name in `xsi:type`.
pub(crate) struct Component<'a, T>(pub(crate) &'a T);

impl<T: MetadataType> Serialize for Component<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        WithAttributes {
            attributes: &[("@xsi:type", T::METADATA_TYPE_NAME)],
            value: self.0,
        }
        .serialize(serializer)
    }
}

/// The `result` of `readMetadata`: its `records` elements, in the order the reply holds
/// them, which is the order of the names asked for.
///
/// An element with `xsi:nil`, which the org sends for a name it holds no component for, is
/// read as `None`. Every other element is read as a [`Record`], so one that states another
/// type than `T` in `xsi:type` is a deserialization error.
#[derive(Debug)]
pub(crate) struct Records<T> {
    pub(crate) records: Vec<Option<T>>,
}

/// The name of the element of one component in the `result` of `readMetadata`.
const RECORDS_ELEMENT: &str = "records";

impl<'de, T: MetadataType> Deserialize<'de> for Records<T> {
    /// Reads each `records` element as the value of a field of its own, which is where the
    /// deserializer reads an element with `xsi:nil` as `None`; as an item of a list field it
    /// would be read as a component with no elements.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RecordsVisitor<T>(PhantomData<fn() -> T>);

        impl<'de, T: MetadataType> Visitor<'de> for RecordsVisitor<T> {
            type Value = Records<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("the result of readMetadata")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut records = Vec::new();
                while let Some(element) = map.next_key::<String>()? {
                    if element == RECORDS_ELEMENT {
                        let record = map.next_value::<Option<Record<T>>>()?;
                        records.push(record.map(|Record(component)| component));
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(Records { records })
            }
        }

        deserializer.deserialize_map(RecordsVisitor(PhantomData))
    }
}

#[derive(Serialize)]
pub(crate) struct Deploy<'a> {
    #[serde(rename = "ZipFile")]
    pub(crate) zip_file: Base64<'a>,
    #[serde(rename = "DeployOptions")]
    pub(crate) options: &'a DeployOptions,
}

impl Operation for Deploy<'_> {
    const NAME: &'static str = "deploy";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Single<AsyncResult>;
}

#[derive(Serialize)]
pub(crate) struct CheckDeployStatus<'a> {
    #[serde(rename = "asyncProcessId")]
    pub(crate) async_process_id: &'a str,
    #[serde(rename = "includeDetails")]
    pub(crate) include_details: bool,
}

impl Operation for CheckDeployStatus<'_> {
    const NAME: &'static str = "checkDeployStatus";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Single<DeployResult>;
}

#[derive(Serialize)]
pub(crate) struct CancelDeploy<'a> {
    #[serde(rename = "String")]
    pub(crate) async_process_id: &'a str,
}

impl Operation for CancelDeploy<'_> {
    const NAME: &'static str = "cancelDeploy";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Single<CancelDeployResult>;
}

#[derive(Serialize)]
pub(crate) struct DeployRecentValidation<'a> {
    #[serde(rename = "validationID")]
    pub(crate) validation_id: &'a str,
}

impl Operation for DeployRecentValidation<'_> {
    const NAME: &'static str = "deployRecentValidation";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Single<String>;
}

#[derive(Serialize)]
pub(crate) struct Retrieve<'a> {
    #[serde(rename = "retrieveRequest")]
    pub(crate) request: &'a RetrieveRequest,
}

impl Operation for Retrieve<'_> {
    const NAME: &'static str = "retrieve";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Single<AsyncResult>;
}

#[derive(Serialize)]
pub(crate) struct CheckRetrieveStatus<'a> {
    #[serde(rename = "asyncProcessId")]
    pub(crate) async_process_id: &'a str,
    #[serde(rename = "includeZip")]
    pub(crate) include_zip: bool,
}

impl Operation for CheckRetrieveStatus<'_> {
    const NAME: &'static str = "checkRetrieveStatus";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Single<RetrieveResult>;
}

#[derive(Serialize)]
pub(crate) struct ListMetadata<'a> {
    pub(crate) queries: &'a [ListMetadataQuery],
    #[serde(rename = "asOfVersion")]
    pub(crate) as_of_version: &'a str,
}

impl Operation for ListMetadata<'_> {
    const NAME: &'static str = "listMetadata";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Each<FileProperties>;
}

#[derive(Serialize)]
pub(crate) struct DescribeMetadata<'a> {
    #[serde(rename = "asOfVersion")]
    pub(crate) as_of_version: &'a str,
}

impl Operation for DescribeMetadata<'_> {
    const NAME: &'static str = "describeMetadata";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Single<DescribeMetadataResult>;
}

#[derive(Serialize)]
pub(crate) struct DescribeValueType<'a> {
    #[serde(rename = "type")]
    pub(crate) type_name: &'a str,
}

impl Operation for DescribeValueType<'_> {
    const NAME: &'static str = "describeValueType";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Single<DescribeValueTypeResult>;
}

#[derive(Serialize)]
#[serde(bound = "T: MetadataType")]
pub(crate) struct CreateMetadata<'a, T> {
    pub(crate) metadata: Vec<Component<'a, T>>,
}

impl<T: MetadataType> Operation for CreateMetadata<'_, T> {
    const NAME: &'static str = "createMetadata";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Each<SaveResult>;
}

#[derive(Serialize)]
#[serde(bound = "T: MetadataType")]
pub(crate) struct UpdateMetadata<'a, T> {
    pub(crate) metadata: Vec<Component<'a, T>>,
}

impl<T: MetadataType> Operation for UpdateMetadata<'_, T> {
    const NAME: &'static str = "updateMetadata";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Each<SaveResult>;
}

#[derive(Serialize)]
#[serde(bound = "T: MetadataType")]
pub(crate) struct UpsertMetadata<'a, T> {
    pub(crate) metadata: Vec<Component<'a, T>>,
}

impl<T: MetadataType> Operation for UpsertMetadata<'_, T> {
    const NAME: &'static str = "upsertMetadata";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Each<UpsertResult>;
}

/// Asks for the components of the type `T` named by `full_names`.
#[derive(Serialize)]
#[serde(bound = "")]
pub(crate) struct ReadMetadata<'a, T> {
    #[serde(rename = "type")]
    metadata_type: &'static str,
    #[serde(rename = "fullNames")]
    full_names: &'a [&'a str],
    #[serde(skip)]
    component: PhantomData<fn() -> T>,
}

impl<'a, T: MetadataType> ReadMetadata<'a, T> {
    pub(crate) fn new(full_names: &'a [&'a str]) -> Self {
        Self {
            metadata_type: T::METADATA_TYPE_NAME,
            full_names,
            component: PhantomData,
        }
    }
}

impl<T: MetadataType> Operation for ReadMetadata<'_, T> {
    const NAME: &'static str = "readMetadata";
    const RETRY: Option<RetryCondition> = Some(RetryCondition::Unavailable);
    type Reply = Single<Records<T>>;
}

#[derive(Serialize)]
pub(crate) struct DeleteMetadata<'a> {
    #[serde(rename = "type")]
    pub(crate) metadata_type: &'a str,
    #[serde(rename = "fullNames")]
    pub(crate) full_names: &'a [&'a str],
}

impl Operation for DeleteMetadata<'_> {
    const NAME: &'static str = "deleteMetadata";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Each<DeleteResult>;
}

#[derive(Serialize)]
pub(crate) struct RenameMetadata<'a> {
    #[serde(rename = "type")]
    pub(crate) metadata_type: &'a str,
    #[serde(rename = "oldFullName")]
    pub(crate) old_full_name: &'a str,
    #[serde(rename = "newFullName")]
    pub(crate) new_full_name: &'a str,
}

impl Operation for RenameMetadata<'_> {
    const NAME: &'static str = "renameMetadata";
    const RETRY: Option<RetryCondition> = None;
    type Reply = Single<SaveResult>;
}

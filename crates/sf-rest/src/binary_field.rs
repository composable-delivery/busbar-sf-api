//! [`BinaryField`].

use std::marker::PhantomData;

use busbar_sf_types::sobjects::{FieldType, Record, SObjectApi, SObjectFieldDescriptor};

use crate::records::is_same_text;

/// A field of an object that holds binary content (`base64`), as a type of the crate that reads it.
///
/// [`binary_field`](crate::SalesforceRestClient::binary_field) reads the content of the field of one
/// record. It does not compile for a field the descriptor of the object does not list, for one of
/// another type than `base64` or for an object of another API than the REST API. The compiler
/// reports each when it builds the code, not in `cargo check`.
///
/// # Examples
///
/// The body of an event log file, written to a file as it arrives:
///
/// ```no_run
/// use busbar_sf_rest::{BinaryField, Record, RecordField, SalesforceRestClient};
/// use busbar_sf_types::record_id::RecordId;
/// use busbar_sf_types::sobjects::{
///     FieldType, SObjectApi, SObjectDescriptor, SObjectFieldDescriptor,
/// };
/// use futures::TryStreamExt;
/// use serde::{Deserialize, Serialize};
/// use tokio::io::AsyncWriteExt;
///
/// static EVENT_LOG_FILE: SObjectDescriptor = SObjectDescriptor::new(
///     "EventLogFile",
///     "EventLogFile",
///     "example",
///     "example",
///     SObjectApi::Rest,
/// )
/// .with_fields(&[SObjectFieldDescriptor::new(
///     "LogFile",
///     "log_file",
///     FieldType::Base64,
///     "xsd:base64Binary",
/// )]);
///
/// /// A record of `EventLogFile`.
/// #[derive(Deserialize)]
/// struct EventLogFile {}
///
/// /// The fields of `EventLogFile`.
/// #[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
/// enum EventLogFileField {
///     LogFile,
/// }
///
/// impl Record for EventLogFile {
///     const DESCRIPTOR: &'static SObjectDescriptor = &EVENT_LOG_FILE;
///     type Field = EventLogFileField;
///     const FIELDS: &'static [EventLogFileField] = &[];
/// }
///
/// impl RecordField for EventLogFileField {
///     type Record = EventLogFile;
///     const ALL: &'static [Self] = &[Self::LogFile];
///
///     fn descriptor(self) -> &'static SObjectFieldDescriptor {
///         &EVENT_LOG_FILE.fields[0]
///     }
/// }
///
/// /// `EventLogFile.LogFile`.
/// struct LogFile;
///
/// impl BinaryField for LogFile {
///     type Record = EventLogFile;
///     const API_NAME: &'static str = "LogFile";
/// }
///
/// async fn save(
///     client: &SalesforceRestClient,
///     log_file: RecordId,
///     mut file: tokio::fs::File,
/// ) -> Result<(), Box<dyn std::error::Error>> {
///     let mut body = client.binary_field::<LogFile>(log_file).await.reply?;
///     while let Some(bytes) = body.try_next().await? {
///         file.write_all(&bytes).await?;
///     }
///     file.flush().await?;
///     Ok(())
/// }
/// ```
///
/// A field of text:
///
/// ```compile_fail,E0080
/// use busbar_sf_rest::{BinaryField, SalesforceRestClient};
/// use busbar_sf_types::sobjects::user::User;
///
/// struct Username;
///
/// impl BinaryField for Username {
///     type Record = User;
///     const API_NAME: &'static str = "Username";
/// }
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let client = SalesforceRestClient::new("https://example.my.salesforce.com", "example")?;
/// let body = client.binary_field::<Username>("005000000000001".parse()?).await.reply?;
/// # Ok(())
/// # }
/// ```
pub trait BinaryField {
    /// The record type of the object that has the field.
    type Record: Record;

    /// The API name of the field, as the [`DESCRIPTOR`](Record::DESCRIPTOR) of
    /// [`Record`](Self::Record) lists it. It is text because a field's descriptor cannot be read
    /// in a constant through the field enum.
    const API_NAME: &'static str;
}

/// The facts of the [`BinaryField`] `F`, which the compiler finds.
pub(crate) struct BinaryFieldFacts<F>(PhantomData<F>);

impl<F: BinaryField> BinaryFieldFacts<F> {
    /// The field among those of its object. Naming it checks the rules of [`BinaryField`].
    pub(crate) const FIELD: &'static SObjectFieldDescriptor = {
        assert!(
            matches!(<F::Record as Record>::DESCRIPTOR.api, SObjectApi::Rest),
            "the object of this binary field is not one of the REST API"
        );
        let fields = <F::Record as Record>::DESCRIPTOR.fields;
        let mut index = 0;
        while index < fields.len() && !is_same_text(fields[index].api_name, F::API_NAME) {
            index += 1;
        }
        assert!(
            index < fields.len(),
            "the object of this binary field has no field of its API name"
        );
        assert!(
            matches!(fields[index].field_type, FieldType::Base64),
            "this field does not hold binary content"
        );
        &fields[index]
    };
}

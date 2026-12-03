//! The SOAP envelope of a Metadata API request and of its reply.
//!
//! | Function | Does |
//! |---|---|
//! | [`request`] | serializes an [`Operation`] inside a `soap:Envelope` and `soap:Body` |
//! | [`reply`] | deserializes a reply envelope into the operation's [`Reply`] |
//!
//! Both go through `quick_xml`'s serde support; no XML is written or searched as text.

use std::fmt;
use std::marker::PhantomData;

use quick_xml::events::{BytesDecl, BytesText, Event};
use quick_xml::Writer;
use serde::de::{DeserializeOwned, Error as _, IgnoredAny, MapAccess, Visitor};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::attributes::WithAttributes;
use crate::error::{Error, Result};
use crate::fault::SoapFault;

/// The namespace of the Metadata API's elements.
pub(crate) const METADATA_NAMESPACE: &str = "http://soap.sforce.com/2006/04/metadata";

/// The namespace of the `soap` prefix: SOAP 1.1 envelopes.
const SOAP_NAMESPACE: &str = "http://schemas.xmlsoap.org/soap/envelope/";

/// The namespace of the `xsi` prefix, which `xsi:type` and `xsi:nil` use.
const XSI_NAMESPACE: &str = "http://www.w3.org/2001/XMLSchema-instance";

/// The namespace of the `xsd` prefix, which the value of an `xsi:type` such as `xsd:string`
/// uses.
const XSD_NAMESPACE: &str = "http://www.w3.org/2001/XMLSchema";

/// The local name of the element a reply holds in place of a result when the org refuses the
/// call.
const FAULT_ELEMENT: &str = "Fault";

/// A Metadata API call: the value serializes as the content of the operation's element, and
/// the reply's `<NAME>Response` element deserializes into [`Reply`](Self::Reply).
pub(crate) trait Operation: Serialize {
    /// The name of the operation's element, which is also its `SOAPAction`, such as
    /// `checkDeployStatus`.
    const NAME: &'static str;

    /// The content of the reply's `<NAME>Response` element.
    type Reply: DeserializeOwned;
}

/// A `Response` element that holds exactly one `result`.
#[derive(Debug, Deserialize)]
pub(crate) struct Single<T> {
    pub(crate) result: T,
}

/// A `Response` element that holds any number of `result` elements, none included.
#[derive(Debug, Deserialize)]
pub(crate) struct Each<T> {
    // Names the function, because a bare `default` makes the derive require `T: Default`.
    #[serde(default = "Vec::new")]
    pub(crate) result: Vec<T>,
}

/// What the body of a reply holds.
#[derive(Debug)]
pub(crate) enum Reply<R> {
    /// The org refused the call.
    Fault(SoapFault),
    /// The content of the operation's `Response` element.
    Response(R),
}

/// Serializes `operation` as the one element of the body of a SOAP envelope.
///
/// The text starts with an XML declaration, a line break and the envelope's start tag, which
/// declares the `soap`, `xsi` and `xsd` prefixes: exactly
/// [`SOAP_ENVELOPE_OPEN`](busbar_sf_client::SOAP_ENVELOPE_OPEN), after which the transport
/// places the session header. The operation's element declares [`METADATA_NAMESPACE`] as the
/// default namespace. The envelope has no header.
///
/// # Errors
///
/// Returns an error of the kind
/// [`ErrorKind::RequestNotSerialized`](crate::ErrorKind::RequestNotSerialized) when
/// `operation` does not serialize.
pub(crate) fn request<O: Operation>(operation: &O) -> Result<String> {
    let envelope = RequestEnvelope {
        soap: SOAP_NAMESPACE,
        xsi: XSI_NAMESPACE,
        xsd: XSD_NAMESPACE,
        body: RequestBody(operation),
    };
    let mut writer = Writer::new(Vec::new());
    writer
        .write_event(Event::Decl(BytesDecl::new("1.0", Some("utf-8"), None)))
        .and_then(|()| writer.write_event(Event::Text(BytesText::new("\n"))))
        .map_err(|error| Error::request_not_serialized(O::NAME, error))?;
    writer
        .write_serializable("soap:Envelope", &envelope)
        .map_err(|error| Error::request_not_serialized(O::NAME, error))?;
    String::from_utf8(writer.into_inner())
        .map_err(|error| Error::request_not_serialized(O::NAME, error))
}

/// Deserializes the reply envelope `xml` of the operation `O`.
///
/// # Errors
///
/// Returns an error of the kind [`ErrorKind::Parse`](crate::ErrorKind::Parse) when `xml` is
/// not a SOAP envelope whose body holds one element, either a fault or the operation's
/// `Response` element with content valid for [`Operation::Reply`].
pub(crate) fn reply<O: Operation>(xml: &str) -> Result<Reply<O::Reply>> {
    let envelope: ReplyEnvelope<O> = quick_xml::de::from_str(xml).map_err(Error::parse)?;
    Ok(match envelope.body.0 {
        Reply::Fault(fault) => Reply::Fault(fault.redacted()),
        response @ Reply::Response(_) => response,
    })
}

#[derive(Serialize)]
#[serde(bound = "")]
struct RequestEnvelope<'a, O: Operation> {
    #[serde(rename = "@xmlns:soap")]
    soap: &'static str,
    #[serde(rename = "@xmlns:xsi")]
    xsi: &'static str,
    #[serde(rename = "@xmlns:xsd")]
    xsd: &'static str,
    #[serde(rename = "soap:Body")]
    body: RequestBody<'a, O>,
}

/// The `soap:Body` of a request: one element named for the operation.
struct RequestBody<'a, O>(&'a O);

impl<O: Operation> Serialize for RequestBody<'_, O> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut body = serializer.serialize_struct("Body", 1)?;
        body.serialize_field(
            O::NAME,
            &WithAttributes {
                attributes: &[("@xmlns", METADATA_NAMESPACE)],
                value: self.0,
            },
        )?;
        body.end()
    }
}

#[derive(Deserialize)]
#[serde(bound = "")]
struct ReplyEnvelope<O: Operation> {
    #[serde(rename = "Body")]
    body: ReplyBody<O>,
}

/// The `Body` of a reply: one element, a fault or the operation's `Response`.
struct ReplyBody<O: Operation>(Reply<O::Reply>);

impl<'de, O: Operation> Deserialize<'de> for ReplyBody<O> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct BodyVisitor<O>(PhantomData<fn() -> O>);

        impl<'de, O: Operation> Visitor<'de> for BodyVisitor<O> {
            type Value = ReplyBody<O>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(
                    formatter,
                    "a SOAP body that holds a Fault or a {}Response",
                    O::NAME
                )
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let Some(element) = map.next_key::<String>()? else {
                    return Err(A::Error::custom("the SOAP body is empty"));
                };
                let content = if element == FAULT_ELEMENT {
                    Reply::Fault(map.next_value()?)
                } else if element.strip_suffix("Response") == Some(O::NAME) {
                    Reply::Response(map.next_value()?)
                } else {
                    return Err(A::Error::custom(format_args!(
                        "the SOAP body holds the element {element}, not {}Response",
                        O::NAME
                    )));
                };
                if map.next_key::<IgnoredAny>()?.is_some() {
                    return Err(A::Error::custom(
                        "the SOAP body holds more than one element",
                    ));
                }
                Ok(ReplyBody(content))
            }
        }

        deserializer.deserialize_map(BodyVisitor(PhantomData))
    }
}

#[cfg(test)]
mod tests {
    use busbar_sf_client::SOAP_ENVELOPE_OPEN;

    use super::*;

    #[derive(Serialize)]
    struct CheckDeployStatus<'a> {
        #[serde(rename = "asyncProcessId")]
        id: &'a str,
    }

    impl Operation for CheckDeployStatus<'_> {
        const NAME: &'static str = "checkDeployStatus";
        type Reply = Single<String>;
    }

    fn reply_of(body: &str) -> Result<Reply<Single<String>>> {
        let xml = [
            r#"<?xml version="1.0" encoding="UTF-8"?><soapenv:Envelope xmlns:soapenv="http://schemas.xmlsoap.org/soap/envelope/" xmlns="http://soap.sforce.com/2006/04/metadata"><soapenv:Body>"#,
            body,
            "</soapenv:Body></soapenv:Envelope>",
        ]
        .concat();
        reply::<CheckDeployStatus<'_>>(&xml)
    }

    #[test]
    fn a_request_is_the_fixed_envelope_opening_and_the_operation_in_the_metadata_namespace() {
        let text = request(&CheckDeployStatus { id: "a&b<c" }).unwrap();
        assert_eq!(
            text,
            format!(
                "{SOAP_ENVELOPE_OPEN}<soap:Body><checkDeployStatus xmlns=\"{METADATA_NAMESPACE}\"><asyncProcessId>a&amp;b&lt;c</asyncProcessId></checkDeployStatus></soap:Body></soap:Envelope>"
            )
        );
    }

    #[test]
    fn a_reply_holds_the_content_of_the_operations_response() {
        let reply = reply_of("<checkDeployStatusResponse><result>a &lt;b&gt; &amp; c</result></checkDeployStatusResponse>").unwrap();
        match reply {
            Reply::Response(response) => assert_eq!(response.result, "a <b> & c"),
            Reply::Fault(fault) => panic!("{fault}"),
        }
    }

    #[test]
    fn a_fault_is_read_whatever_its_prefix_and_its_session_ids_are_replaced() {
        let reply = reply_of("<soapenv:Fault><faultcode>sf:INVALID_SESSION_ID</faultcode><faultstring>bad 00Dxx0000001abcEAA!AQEAQNPSomeLongTokenBody123</faultstring></soapenv:Fault>").unwrap();
        match reply {
            Reply::Fault(fault) => {
                assert_eq!(fault.fault_code, "sf:INVALID_SESSION_ID");
                assert_eq!(fault.fault_string, "bad [REDACTED]");
            }
            Reply::Response(response) => panic!("{response:?}"),
        }
    }

    #[test]
    fn the_response_of_another_operation_is_refused() {
        let error = reply_of("<deployResponse><result>x</result></deployResponse>").unwrap_err();
        assert!(
            error.to_string().contains(
                "the SOAP body holds the element deployResponse, not checkDeployStatusResponse"
            ),
            "{error}"
        );
    }

    #[test]
    fn an_empty_body_and_a_body_of_two_elements_are_refused() {
        assert!(reply_of("").is_err());
        let two = "<checkDeployStatusResponse><result>x</result></checkDeployStatusResponse>";
        assert!(reply_of(&[two, two].concat()).is_err());
    }

    #[test]
    fn text_that_is_not_xml_is_refused() {
        assert!(reply::<CheckDeployStatus<'_>>("Service Unavailable").is_err());
    }
}

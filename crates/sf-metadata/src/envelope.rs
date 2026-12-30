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

use busbar_sf_client::RetryCondition;
use quick_xml::events::{BytesDecl, BytesStart, Event};
use quick_xml::name::{Namespace, ResolveResult};
use quick_xml::{NsReader, Writer};
use serde::de::{DeserializeOwned, Error as _, IgnoredAny, MapAccess, Visitor};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::attributes::WithAttributes;
use crate::error::{Error, Result};
use crate::fault::SoapFault;

/// The namespace of the Metadata API's elements.
pub(crate) const METADATA_NAMESPACE: &str = "http://soap.sforce.com/2006/04/metadata";

/// The namespace of the `soap` prefix: SOAP 1.1 envelopes.
pub(crate) const SOAP_NAMESPACE: &str = "http://schemas.xmlsoap.org/soap/envelope/";

/// The namespace of the `xsi` prefix, which `xsi:type` and `xsi:nil` use.
const XSI_NAMESPACE: &str = "http://www.w3.org/2001/XMLSchema-instance";

/// The namespace of the `xsd` prefix, which the value of an `xsi:type` such as `xsd:string`
/// uses.
const XSD_NAMESPACE: &str = "http://www.w3.org/2001/XMLSchema";

/// The local name, in [`SOAP_NAMESPACE`], of the element that holds what a message carries.
const BODY_ELEMENT: &str = "Body";

/// The local name, in [`SOAP_NAMESPACE`], of the element a reply's body holds in place of a
/// result when the org refuses the call.
const FAULT_ELEMENT: &str = "Fault";

/// A Metadata API call: the value serializes as the content of the operation's element, and
/// the reply's `<NAME>Response` element deserializes into [`Reply`](Self::Reply).
pub(crate) trait Operation: Serialize {
    /// The name of the operation's element, which is also its `SOAPAction`, such as
    /// `checkDeployStatus`.
    const NAME: &'static str;

    /// The faults after which a call is sent again; `None` for a call that is sent once.
    const RETRY: Option<RetryCondition>;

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
/// The text is an XML declaration and a `soap:Envelope` element that declares the `soap`,
/// `xsi` and `xsd` prefixes. The operation's element declares [`METADATA_NAMESPACE`] as the
/// default namespace. The envelope has no header: the transport writes the session header
/// into it.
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
/// not a SOAP envelope whose body holds either a SOAP fault, as [`body_holds_fault`] finds
/// it, or one element, the operation's `Response` element with content valid for
/// [`Operation::Reply`].
pub(crate) fn reply<O: Operation>(xml: &str) -> Result<Reply<O::Reply>> {
    if body_holds_fault(xml)? {
        let envelope: FaultEnvelope = quick_xml::de::from_str(xml).map_err(Error::parse)?;
        Ok(Reply::Fault(envelope.body.fault.redacted()))
    } else {
        let envelope: ResponseEnvelope<O> = quick_xml::de::from_str(xml).map_err(Error::parse)?;
        Ok(Reply::Response(envelope.body.0))
    }
}

/// Returns whether the first element of the SOAP body of `xml` is a SOAP fault: an element
/// with the local name `Fault` in [`SOAP_NAMESPACE`], whatever prefix the reply binds to that
/// namespace.
///
/// An element named `Fault` in another namespace, or in none, is not a fault. The body is
/// the `Body` element in [`SOAP_NAMESPACE`] that is a child of the root element. The names
/// are resolved by the XML reader, which stops at the body's first element. A text without
/// such a body holds no fault.
///
/// # Errors
///
/// Returns an error of the kind [`ErrorKind::Parse`](crate::ErrorKind::Parse) when the
/// reader refuses the text before it reaches that element.
fn body_holds_fault(xml: &str) -> Result<bool> {
    let is_soap = |namespace: &ResolveResult<'_>, element: &BytesStart<'_>, name: &str| {
        *namespace == ResolveResult::Bound(Namespace(SOAP_NAMESPACE))
            && element.local_name().as_ref() == name
    };

    let mut reader = NsReader::from_str(xml);
    // How many elements are open, and whether the open child of the root is the SOAP body.
    let mut depth = 0_usize;
    let mut in_body = false;
    loop {
        match reader.read_resolved_event().map_err(Error::parse)? {
            (namespace, Event::Start(element) | Event::Empty(element)) if depth == 2 && in_body => {
                return Ok(is_soap(&namespace, &element, FAULT_ELEMENT));
            }
            (namespace, Event::Start(element)) => {
                if depth == 1 {
                    in_body = is_soap(&namespace, &element, BODY_ELEMENT);
                }
                depth += 1;
            }
            (_, Event::End(_)) => depth = depth.saturating_sub(1),
            (_, Event::Eof) => return Ok(false),
            _ => {}
        }
    }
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

/// The envelope of a reply whose body holds a SOAP fault.
#[derive(Deserialize)]
struct FaultEnvelope {
    #[serde(rename = "Body")]
    body: FaultBody,
}

/// The `Body` of a reply that holds a SOAP fault.
#[derive(Deserialize)]
struct FaultBody {
    #[serde(rename = "Fault")]
    fault: SoapFault,
}

/// The envelope of a reply whose body holds no SOAP fault.
#[derive(Deserialize)]
#[serde(bound = "")]
struct ResponseEnvelope<O: Operation> {
    #[serde(rename = "Body")]
    body: ResponseBody<O>,
}

/// The `Body` of a reply that holds no SOAP fault: one element, the operation's `Response`.
struct ResponseBody<O: Operation>(O::Reply);

impl<'de, O: Operation> Deserialize<'de> for ResponseBody<O> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct BodyVisitor<O>(PhantomData<fn() -> O>);

        impl<'de, O: Operation> Visitor<'de> for BodyVisitor<O> {
            type Value = ResponseBody<O>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, "a SOAP body that holds a {}Response", O::NAME)
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let Some(element) = map.next_key::<String>()? else {
                    return Err(A::Error::custom("the SOAP body is empty"));
                };
                if element.strip_suffix("Response") != Some(O::NAME) {
                    return Err(A::Error::custom(format_args!(
                        "the SOAP body holds the element {element}, not {}Response",
                        O::NAME
                    )));
                }
                let response = map.next_value()?;
                if map.next_key::<IgnoredAny>()?.is_some() {
                    return Err(A::Error::custom(
                        "the SOAP body holds more than one element",
                    ));
                }
                Ok(ResponseBody(response))
            }
        }

        deserializer.deserialize_map(BodyVisitor(PhantomData))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize)]
    struct CheckDeployStatus<'a> {
        #[serde(rename = "asyncProcessId")]
        id: &'a str,
    }

    impl Operation for CheckDeployStatus<'_> {
        const NAME: &'static str = "checkDeployStatus";
        const RETRY: Option<RetryCondition> = None;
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

    /// The envelope of a request, read back by its elements' local names.
    #[derive(Debug, Deserialize)]
    struct SentEnvelope {
        #[serde(rename = "Body")]
        body: SentBody,
    }

    #[derive(Debug, Deserialize)]
    struct SentBody {
        #[serde(rename = "checkDeployStatus")]
        check_deploy_status: SentCheckDeployStatus,
    }

    #[derive(Debug, Deserialize)]
    struct SentCheckDeployStatus {
        #[serde(rename = "asyncProcessId")]
        id: String,
    }

    #[test]
    fn a_request_reads_back_as_an_envelope_whose_body_holds_the_operation() {
        let text = request(&CheckDeployStatus { id: "a&b<c" }).unwrap();
        let envelope: SentEnvelope = quick_xml::de::from_str(&text).unwrap();
        assert_eq!(envelope.body.check_deploy_status.id, "a&b<c");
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
    fn a_fault_is_read_under_any_prefix_bound_to_the_soap_namespace() {
        let reply = reply_of(
            r#"<s:Fault xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><faultcode>sf:X</faultcode><faultstring>refused</faultstring></s:Fault>"#,
        )
        .unwrap();
        assert!(
            matches!(&reply, Reply::Fault(fault) if fault.fault_code == "sf:X"),
            "{reply:?}"
        );

        let reply = reply_of(
            r#"<Fault xmlns="http://schemas.xmlsoap.org/soap/envelope/"><faultcode xmlns="">sf:X</faultcode><faultstring xmlns="">refused</faultstring></Fault>"#,
        )
        .unwrap();
        assert!(matches!(reply, Reply::Fault(_)), "{reply:?}");
    }

    #[test]
    fn an_element_named_fault_in_another_namespace_is_not_a_fault() {
        // In the Metadata API's namespace, which is the default namespace of the envelope,
        // in a namespace of its own, and under a prefix bound to another namespace.
        for body in [
            "<Fault><faultcode>sf:X</faultcode><faultstring>refused</faultstring></Fault>",
            r#"<Fault xmlns="urn:example:other"><faultcode>sf:X</faultcode><faultstring>refused</faultstring></Fault>"#,
            r#"<soapenv:Fault xmlns:soapenv="urn:example:other"><faultcode>sf:X</faultcode><faultstring>refused</faultstring></soapenv:Fault>"#,
        ] {
            let error = reply_of(body).unwrap_err();
            assert!(
                error.to_string().contains(
                    "the SOAP body holds the element Fault, not checkDeployStatusResponse"
                ),
                "{body}: {error}"
            );
        }
    }

    #[test]
    fn an_element_named_fault_inside_a_response_is_not_a_fault() {
        #[derive(Debug, Deserialize)]
        struct Nested {
            #[serde(rename = "Fault")]
            fault: String,
        }
        #[derive(Serialize)]
        struct Describe;
        impl Operation for Describe {
            const NAME: &'static str = "describe";
            const RETRY: Option<RetryCondition> = None;
            type Reply = Single<Nested>;
        }

        let reply = reply::<Describe>(
            r#"<soapenv:Envelope xmlns:soapenv="http://schemas.xmlsoap.org/soap/envelope/"><soapenv:Header><soapenv:Fault/></soapenv:Header><soapenv:Body><describeResponse><result><soapenv:Fault>inner</soapenv:Fault></result></describeResponse></soapenv:Body></soapenv:Envelope>"#,
        )
        .unwrap();
        match reply {
            Reply::Response(response) => assert_eq!(response.result.fault, "inner"),
            Reply::Fault(fault) => panic!("{fault}"),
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

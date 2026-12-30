//! [`BatchRequest`]: the request of one composite batch.

use busbar_sf_client::{RequestBuilder, SalesforceClient, API_VERSION};
use serde::Serialize;

use super::parts::BatchAnswer;
use super::{BatchPart, BatchResource, PartError, PartReply};
use crate::part::{PartAnswer, PartAnswers, PartMethod};
use crate::records::Operation;

/// One composite batch, of parts that are carried out whether or not another is refused.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BatchRequest {
    /// The parts.
    batch_requests: Vec<PartRequest>,
    /// Whether the parts after a refused one are left out.
    halt_on_error: bool,
}

/// One part as the batch carries it.
#[derive(Debug, Serialize)]
pub struct PartRequest {
    /// The HTTP method.
    method: PartMethod,
    /// The address below `/services/data/`.
    url: String,
}

impl BatchRequest {
    /// The most parts an org carries out in one batch. It refuses a batch of more as a whole, with
    /// the code `OPERATION_TOO_LARGE`.
    pub(crate) const MOST_PARTS: usize = 25;

    /// Returns the batch of `parts`.
    pub(crate) fn new(parts: Vec<PartRequest>) -> Self {
        Self {
            batch_requests: parts,
            halt_on_error: false,
        }
    }

    /// Returns the number of parts.
    pub(crate) fn len(&self) -> usize {
        self.batch_requests.len()
    }
}

impl Operation for BatchRequest {
    type Reply = PartAnswers;

    fn request(&self, client: &SalesforceClient) -> busbar_sf_client::Result<RequestBuilder> {
        client
            .post(&client.rest_url("composite/batch"))
            .header("Accept", "application/json")
            .json(self)
    }
}

impl PartRequest {
    /// Returns the request of `part`.
    pub(crate) fn of<P: BatchPart>(part: &P) -> Self {
        let resource = part.resource();
        let mut url = format!("v{API_VERSION}");
        for name in resource.segments() {
            url.push('/');
            url.push_str(&urlencoding::encode(&name));
        }
        let mut mark = '?';
        for (name, value) in resource.parameters() {
            url.push(mark);
            url.push_str(&urlencoding::encode(&name));
            url.push('=');
            url.push_str(&urlencoding::encode(&value));
            mark = '&';
        }
        Self {
            method: PartMethod::Get,
            url,
        }
    }

    /// Returns the address of the part, below `/services/data/`.
    pub(crate) fn url(&self) -> &str {
        &self.url
    }
}

impl PartAnswer {
    /// Returns the reply to `part`, whose answer is `answer`.
    pub(crate) fn reply_to<P: BatchPart>(
        answer: BatchAnswer,
        part: &P,
    ) -> PartReply<P::Reply, P::Error> {
        let answer = answer.map_err(PartError::BatchFailed)?;
        part.read(answer.read()?).map_err(PartError::NotAReply)
    }
}

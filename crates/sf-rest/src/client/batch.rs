use std::sync::Arc;

use futures::stream::{self, StreamExt};

use crate::batch::{
    AnsweredBatch, BatchAnswer, BatchPart, BatchParts, BatchReplies, BatchRequest, Batched,
    PartRequest,
};
use crate::part::PartAnswer;
use crate::RequestWay;

impl super::SalesforceRestClient {
    /// Sends independent requests together, as parts of composite batches, and returns the reply
    /// to each in its own type.
    ///
    /// The parts may be of the REST API and of the Tooling API, and of different record types. One
    /// the org refuses leaves the others as they are. An org carries out 25 parts in one batch;
    /// more are sent in as many batches as they take, up to
    /// [`max_requests_in_flight`](crate::ClientConfig::max_requests_in_flight) of them at the same
    /// time.
    ///
    /// Every reply is held until the last has come. [`batch_each`](Self::batch_each) gives those of
    /// many requests as they arrive. The answer to one batch is held whole and is limited by
    /// [`max_response_bytes`](crate::ClientConfig::max_response_bytes): 25 queries can bring 25
    /// first pages in it.
    ///
    /// Each part has a reply or a [`PartError`](crate::PartError) in its place, which `?` makes an
    /// [`Error`](crate::Error) of the kind [`ErrorKind::Part`](crate::ErrorKind::Part). A batch that fails as a whole, such
    /// as by a lost connection, is a [`PartError::BatchFailed`](crate::PartError::BatchFailed) of each of its parts, and the
    /// replies of the other batches are given all the same.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_rest::{Query, SalesforceRestClient};
    /// use busbar_sf_types::sobjects::permission_set::PermissionSet;
    /// use busbar_sf_types::sobjects::user::User;
    ///
    /// # async fn example(client: SalesforceRestClient) -> busbar_sf_rest::Result<()> {
    /// let batched = client
    ///     .batch((Query::<PermissionSet>::new(), Query::<User>::new().count()))
    ///     .await;
    /// let (permission_sets, users) = batched.replies;
    /// println!("{} permission sets, {} users", permission_sets?.records.len(), users?);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn batch<P>(&self, parts: P) -> Batched<P::Replies>
    where
        P: BatchParts + Send,
    {
        let mut parts_to_send = Vec::new();
        parts.add_requests(&mut parts_to_send);
        let client = self.clone();
        let batches: Vec<AnsweredBatch<BatchAnswer>> = stream::iter(parts_to_send)
            .chunks(BatchRequest::MOST_PARTS)
            .map(move |requests| client.clone().send_batch(requests))
            .buffered(self.client.config().max_requests_in_flight.get())
            .collect()
            .await;

        let mut requests = Vec::with_capacity(batches.len());
        let mut answers = Vec::new();
        for batch in batches {
            requests.push(batch.request);
            answers.extend(batch.parts);
        }
        Batched {
            replies: parts.take_replies(&mut answers.into_iter()),
            requests,
        }
    }

    /// Sends any number of independent requests of one type as parts of composite batches, and
    /// returns the replies as a stream, in the order of the requests.
    ///
    /// Each batch has at most 25 parts, the most an org carries out in one, and up to
    /// [`max_requests_in_flight`](crate::ClientConfig::max_requests_in_flight) batches are in
    /// flight at the same time. No request is sent until the stream is polled, and the replies of
    /// no more than those batches are held.
    ///
    /// Each item is the reply to one request or a [`PartError`](crate::PartError) in its place, as for
    /// [`batch`](Self::batch); an error does not end the stream.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_rest::{Query, QueryField, SalesforceRestClient};
    /// use busbar_sf_types::record_id::RecordId;
    /// use busbar_sf_types::sobjects::permission_set_assignment::{
    ///     PermissionSetAssignment, PermissionSetAssignmentField,
    /// };
    /// use futures::StreamExt;
    ///
    /// /// Prints the number of assignments of each of `permission_sets`.
    /// async fn print_assignments(
    ///     client: &SalesforceRestClient,
    ///     permission_sets: Vec<RecordId>,
    /// ) -> Result<(), Box<dyn std::error::Error>> {
    ///     let mut counts = Vec::new();
    ///     for id in permission_sets {
    ///         let of_set = PermissionSetAssignmentField::PermissionSetId.equals(id);
    ///         let query = Query::<PermissionSetAssignment>::new().matching(of_set)?;
    ///         counts.push(query.count());
    ///     }
    ///     let mut replies = client.batch_each(counts);
    ///     while let Some(reply) = replies.next().await {
    ///         match reply {
    ///             Ok(assignments) => println!("{assignments}"),
    ///             Err(refused) => println!("not counted: {refused}"),
    ///         }
    ///     }
    ///     Ok(())
    /// }
    /// ```
    pub fn batch_each<P>(
        &self,
        parts: impl IntoIterator<Item = P, IntoIter: Send + 'static>,
    ) -> BatchReplies<P::Reply, P::Error>
    where
        P: BatchPart + Send + 'static,
        P::Reply: Send + 'static,
    {
        let client = self.clone();
        let batches = stream::iter(parts)
            .chunks(BatchRequest::MOST_PARTS)
            .map(move |parts: Vec<P>| {
                let requests = parts.iter().map(PartRequest::of).collect();
                let sent = client.clone().send_batch(requests);
                async move {
                    let batch = sent.await;
                    AnsweredBatch {
                        request: batch.request,
                        parts: parts
                            .iter()
                            .zip(batch.parts)
                            .map(|(part, answer)| PartAnswer::reply_to(answer, part))
                            .collect(),
                    }
                }
            })
            .buffered(self.client.config().max_requests_in_flight.get());
        BatchReplies::new(batches.boxed())
    }

    /// Sends one composite batch of `parts` and returns an answer, or the error of the batch, for
    /// each.
    async fn send_batch(self, parts: Vec<PartRequest>) -> AnsweredBatch<BatchAnswer> {
        let batch = BatchRequest::new(parts);
        let (request, answer) = self.send(RequestWay::CompositeBatch, &batch).await;
        AnsweredBatch {
            request,
            parts: match answer.and_then(|answers| answers.of_parts(batch.len())) {
                Ok(answers) => answers.into_iter().map(Ok).collect(),
                Err(error) => {
                    let error = Arc::new(error);
                    (0..batch.len()).map(|_| Err(Arc::clone(&error))).collect()
                }
            },
        }
    }
}

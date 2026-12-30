//! [`BatchParts`].

use std::sync::Arc;
use std::vec;

use super::request::PartRequest;
use super::{BatchPart, PartReply};
use crate::error::Error;
use crate::part::PartAnswer;

/// The answer to one part, or the error of the batch that carried it.
pub type BatchAnswer = Result<PartAnswer, Arc<Error>>;

/// The answers to the parts of several batches, in the order of the parts.
pub type Answers = vec::IntoIter<BatchAnswer>;

/// Several parts sent together: a [`BatchPart`], a `Vec` of them, or a tuple of up to eight of
/// these.
///
/// The type of the parts states the type of the replies, so each part of a tuple is answered as
/// its own type. A tuple of a `Vec` for each type holds any number of parts of several types. No
/// other type can implement it.
///
/// # Examples
///
/// ```no_run
/// use busbar_sf_rest::{Query, SalesforceRestClient};
/// use busbar_sf_types::sobjects::apex_class::ApexClass;
/// use busbar_sf_types::sobjects::permission_set::PermissionSet;
/// use busbar_sf_types::sobjects::user::User;
///
/// # async fn example(client: SalesforceRestClient) {
/// let users = Query::<User>::new();
/// let counts = vec![users.count(), users.clone().including_deleted().count()];
/// let batched = client
///     .batch((Query::<PermissionSet>::new(), Query::<ApexClass>::new(), counts))
///     .await;
/// let (permission_sets, classes, counts) = batched.replies;
/// if let Ok(page) = permission_sets {
///     println!("{} permission sets on the first page", page.records.len());
/// }
/// if let Err(refused) = classes {
///     println!("the Apex classes were not read: {refused}");
/// }
/// for count in counts.into_iter().flatten() {
///     println!("{count} users");
/// }
/// # }
/// ```
pub trait BatchParts: sealed::Parts {
    /// The replies: a [`PartReply`] for a part, a `Vec` for a `Vec` and a tuple for a tuple, each
    /// in the order of the parts.
    type Replies;

    /// Adds the request of each part to `requests`.
    #[doc(hidden)]
    fn add_requests(&self, requests: &mut Vec<PartRequest>);

    /// Takes one answer for each request added, and returns the replies they hold.
    #[doc(hidden)]
    fn take_replies(self, answers: &mut Answers) -> Self::Replies;
}

mod sealed {
    /// The seal of [`BatchParts`](super::BatchParts).
    pub trait Parts {}
}

impl<P: BatchPart> sealed::Parts for P {}

impl<P: BatchPart> BatchParts for P {
    type Replies = PartReply<P::Reply, P::Error>;

    fn add_requests(&self, requests: &mut Vec<PartRequest>) {
        requests.push(PartRequest::of(self));
    }

    fn take_replies(self, answers: &mut Answers) -> Self::Replies {
        let answer = answers
            .next()
            .expect("the client gives one answer or error for each part");
        PartAnswer::reply_to(answer, &self)
    }
}

impl<P: BatchPart> sealed::Parts for Vec<P> {}

impl<P: BatchPart> BatchParts for Vec<P> {
    type Replies = Vec<PartReply<P::Reply, P::Error>>;

    fn add_requests(&self, requests: &mut Vec<PartRequest>) {
        requests.extend(self.iter().map(PartRequest::of));
    }

    fn take_replies(self, answers: &mut Answers) -> Self::Replies {
        self.into_iter()
            .map(|part| part.take_replies(answers))
            .collect()
    }
}

/// Implements [`BatchParts`] for the tuple of the given members, each a type parameter and a name.
macro_rules! parts_of_tuple {
    ($($member:ident $name:ident),+) => {
        impl<$($member: BatchParts),+> sealed::Parts for ($($member,)+) {}

        impl<$($member: BatchParts),+> BatchParts for ($($member,)+) {
            type Replies = ($($member::Replies,)+);

            fn add_requests(&self, requests: &mut Vec<PartRequest>) {
                let ($($name,)+) = self;
                $($name.add_requests(requests);)+
            }

            fn take_replies(self, answers: &mut Answers) -> Self::Replies {
                let ($($name,)+) = self;
                ($($name.take_replies(answers),)+)
            }
        }
    };
}

parts_of_tuple!(A a);
parts_of_tuple!(A a, B b);
parts_of_tuple!(A a, B b, C c);
parts_of_tuple!(A a, B b, C c, D d);
parts_of_tuple!(A a, B b, C c, D d, E e);
parts_of_tuple!(A a, B b, C c, D d, E e, F f);
parts_of_tuple!(A a, B b, C c, D d, E e, F f, G g);
parts_of_tuple!(A a, B b, C c, D d, E e, F f, G g, H h);

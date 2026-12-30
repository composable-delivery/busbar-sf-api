//! [`PagesPerRequest`].

/// The most pages of a query one composite request asks for: two to five.
///
/// An org refuses a sixth query part of a composite request, so there is no value for six and
/// more do not compile. A composite request of five pages of 2,000 records was answered in two to
/// three seconds, and the same pages one by one in 4.4 seconds.
///
/// The client holds the answer to a composite request whole, up to
/// [`ClientConfig::max_response_bytes`](crate::ClientConfig::max_response_bytes). Fewer pages, or
/// a smaller [`page_size`](crate::Query::page_size), make it smaller for records with long text.
///
/// # Examples
///
/// ```
/// use busbar_sf_rest::PagesPerRequest;
///
/// assert_eq!(PagesPerRequest::default(), PagesPerRequest::Five);
/// ```
///
/// Six pages in one composite request do not compile:
///
/// ```compile_fail,E0599
/// use busbar_sf_rest::PagesPerRequest;
///
/// let six = PagesPerRequest::Six;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum PagesPerRequest {
    /// Two pages.
    Two,
    /// Three pages.
    Three,
    /// Four pages.
    Four,
    /// Five pages, the most an org answers in one composite request.
    #[default]
    Five,
}

impl PagesPerRequest {
    /// Returns the number of pages.
    pub(super) const fn count(self) -> usize {
        match self {
            Self::Two => 2,
            Self::Three => 3,
            Self::Four => 4,
            Self::Five => 5,
        }
    }
}

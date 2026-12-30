//! [`BatchResource`].

use std::borrow::Cow;

/// The address of a resource, as names and parameters that are not encoded.
///
/// The type of a [`BatchPart::Resource`](super::BatchPart::Resource). The crate joins the names,
/// percent-encodes them and the parameters, and adds the API version, so no part is made from the
/// text of a URL.
///
/// # Examples
///
/// The users of one app, `apps/oauth/usage/<app>/users`:
///
/// ```
/// use std::borrow::Cow;
///
/// use busbar_sf_rest::BatchResource;
/// use busbar_sf_types::record_id::RecordId;
///
/// /// The address of the users of an app.
/// struct AppUsers {
///     /// The app.
///     app: RecordId,
/// }
///
/// impl BatchResource for AppUsers {
///     fn segments(&self) -> impl IntoIterator<Item = Cow<'_, str>> {
///         ["apps", "oauth", "usage", self.app.as_str(), "users"].map(Cow::Borrowed)
///     }
/// }
/// ```
///
/// A text is no resource:
///
/// ```compile_fail,E0277
/// fn is_resource<R: busbar_sf_rest::BatchResource>() {}
///
/// is_resource::<String>();
/// ```
pub trait BatchResource {
    /// Returns the names of the path below `/services/data/v<version>/`, the first name first.
    ///
    /// A slash within a name is encoded, and does not begin another.
    fn segments(&self) -> impl IntoIterator<Item = Cow<'_, str>>;

    /// Returns the name and the value of each parameter. By default there is none.
    fn parameters(&self) -> impl IntoIterator<Item = (Cow<'_, str>, Cow<'_, str>)> {
        []
    }
}

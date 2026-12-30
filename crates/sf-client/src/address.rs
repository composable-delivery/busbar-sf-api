//! [`Address`].

use std::fmt;

/// The address of a request as a span or an event records it: without its query string.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Address<'a>(pub(crate) &'a str);

impl fmt::Display for Address<'_> {
    /// Writes the address up to its query string or fragment.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let end = self.0.find(['?', '#']).unwrap_or(self.0.len());
        f.write_str(&self.0[..end])
    }
}

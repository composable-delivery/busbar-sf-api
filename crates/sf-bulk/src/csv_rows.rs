//! [`CsvRows`] and [`CsvRow`].

use std::ops::Range;

use busbar_sf_client::{Error, ErrorKind, ResponseBody, Result};
use bytes::{Buf, Bytes};
use csv_core::ReadRecordResult;
use futures::TryStreamExt;

/// The rows of a CSV body, read as it arrives. The chunk last received and one row are held.
pub(crate) struct CsvRows {
    /// The body.
    body: ResponseBody,
    /// The part of the last chunk that is not parsed yet.
    chunk: Bytes,
    /// The parser, which keeps its place between two chunks.
    parser: csv_core::Reader,
    /// The values of the row, one after another, then unused space.
    values: Vec<u8>,
    /// The end of each value in `values`, then unused space.
    ends: Vec<usize>,
}

/// One row: its values, as the body writes them without their quotes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CsvRow<'r> {
    /// The values, one after another.
    values: &'r [u8],
    /// The end of each value in `values`.
    ends: &'r [usize],
}

impl CsvRows {
    /// The space for the values of a row before it grows.
    const VALUES: usize = 1024;
    /// The number of values of a row before the space for them grows.
    const ENDS: usize = 32;

    /// Returns the rows of `body`.
    pub(crate) fn new(body: ResponseBody) -> Self {
        Self {
            body,
            chunk: Bytes::new(),
            parser: csv_core::Reader::new(),
            values: vec![0; Self::VALUES],
            ends: vec![0; Self::ENDS],
        }
    }

    /// Returns the next row once the end of its line has arrived, or `None` after the last.
    ///
    /// # Errors
    ///
    /// Returns the error the body stopped with. A body that ends inside a line stopped part-way
    /// too, as every line of an org's results ends with a line feed; it is
    /// [`ErrorKind::Connection`].
    pub(crate) async fn next(&mut self) -> Result<Option<CsvRow<'_>>> {
        let (mut values, mut ends) = (0, 0);
        loop {
            if self.chunk.is_empty() {
                match self.body.try_next().await? {
                    Some(chunk) => self.chunk = chunk,
                    None if values == 0 && ends == 0 => return Ok(None),
                    None => {
                        return Err(Error::new(ErrorKind::Connection(
                            "the body ended inside a line".to_owned(),
                        )))
                    }
                }
                // The parser takes an empty input for the end of the body.
                continue;
            }
            let (result, read, written, ended) = self.parser.read_record(
                &self.chunk,
                &mut self.values[values..],
                &mut self.ends[ends..],
            );
            self.chunk.advance(read);
            values += written;
            ends += ended;
            match result {
                ReadRecordResult::Record => break,
                ReadRecordResult::OutputFull => self.values.resize(self.values.len() * 2, 0),
                ReadRecordResult::OutputEndsFull => self.ends.resize(self.ends.len() * 2, 0),
                ReadRecordResult::InputEmpty | ReadRecordResult::End => {}
            }
        }
        Ok(Some(CsvRow {
            values: &self.values[..values],
            ends: &self.ends[..ends],
        }))
    }
}

impl<'r> CsvRow<'r> {
    /// Returns the number of values.
    pub(crate) fn len(self) -> usize {
        self.ends.len()
    }

    /// Returns the value at `index`, or `None` for a row with fewer.
    pub(crate) fn value(self, index: usize) -> Option<&'r [u8]> {
        let end = *self.ends.get(index)?;
        let start = match index.checked_sub(1) {
            Some(before) => *self.ends.get(before)?,
            None => 0,
        };
        self.values.get(start..end)
    }

    /// Returns whether every value at `indexes` is empty.
    pub(crate) fn is_empty_at(self, mut indexes: Range<usize>) -> bool {
        indexes.all(|index| self.value(index).is_none_or(<[u8]>::is_empty))
    }
}

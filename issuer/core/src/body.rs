//! Reading a request body without holding more of it than the issuer reads.

use crate::{Error, MAX_BODY_BYTES};

/// The body could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BodyError;

/// A request body, read a chunk at a time: the request's stream in the
/// Worker, bytes in memory in the tests.
// The Worker runs on one thread, so the futures need not be `Send`.
#[allow(async_fn_in_trait)]
pub trait Chunks {
    /// The next chunk, or `None` at the end of the body.
    async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, BodyError>;
}

/// A body held in memory, given as one chunk.
#[derive(Debug, Clone, Default)]
pub struct Whole(Option<Vec<u8>>);

impl Whole {
    /// The body `bytes`.
    #[must_use]
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self(Some(bytes.into()))
    }

    /// An empty body.
    #[must_use]
    pub fn empty() -> Self {
        Self(None)
    }
}

impl Chunks for Whole {
    // It answers at once, as the trait allows, so it awaits nothing.
    #[allow(clippy::unused_async_trait_impl)]
    async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, BodyError> {
        Ok(self.0.take())
    }
}

/// The body of `chunks`, read until it ends. Reading stops as soon as it is
/// past [`MAX_BODY_BYTES`], so no more than one chunk beyond the limit is
/// ever held.
///
/// # Errors
///
/// Returns [`Error::TooLarge`] for a body past the limit, and
/// [`Error::BadRequest`] for one that cannot be read.
pub async fn read_limited(chunks: &mut impl Chunks) -> Result<Vec<u8>, Error> {
    let mut body = Vec::new();
    while let Some(chunk) = chunks
        .next_chunk()
        .await
        .map_err(|BodyError| Error::BadRequest("the body cannot be read".to_owned()))?
    {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            return Err(Error::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

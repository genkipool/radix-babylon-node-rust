//! Answers on their way to other machines. One takes up to 32 MiB of memory until it is sent,
//! which its client can put off by reading it slowly: it keeps that client's turn until then, and
//! all of them together never take more than [`MOST`].

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use axum::body::{Body, Bytes, HttpBody};
use axum::response::Response;
use hyper::body::{Frame, SizeHint};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::budget::Account;

/// The most memory of all the answers being sent.
const MOST: usize = 256 << 20;
/// How much of an answer the connection is handed at a time: what is left stays here, so an
/// answer is not taken for sent while most of it waits in the connection.
const PIECE: usize = 64 << 10;

/// The memory of the answers being sent.
#[derive(Debug)]
pub(super) struct Memory(Arc<Semaphore>);

impl Default for Memory {
    fn default() -> Self {
        Self::of(MOST)
    }
}

impl Memory {
    /// Room for `most` bytes.
    pub(super) fn of(most: usize) -> Self {
        Self(Arc::new(Semaphore::new(most)))
    }

    /// `answer`, keeping its memory and the turn of `account` until it is sent; `None` when
    /// there is no room for it now. One that fits in a [`PIECE`] always has room.
    pub(super) fn send(&self, answer: Response, account: Option<Arc<Account>>) -> Option<Response> {
        let size = answer.body().size_hint();
        let size = usize::try_from(size.upper().unwrap_or(size.lower())).ok()?;
        let room = if size > PIECE {
            let taken = Arc::clone(&self.0).try_acquire_many_owned(u32::try_from(size).ok()?);
            Some(taken.ok()?)
        } else {
            None
        };
        Some(answer.map(|body| {
            Body::new(Sending {
                body,
                rest: Bytes::new(),
                _room: room,
                _account: account,
            })
        }))
    }
}

struct Sending {
    body: Body,
    /// What is left of the last piece `body` gave.
    rest: Bytes,
    _room: Option<OwnedSemaphorePermit>,
    _account: Option<Arc<Account>>,
}

impl HttpBody for Sending {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let this = self.get_mut();
        if this.rest.is_empty() {
            let frame = match std::task::ready!(Pin::new(&mut this.body).poll_frame(cx)) {
                Some(Ok(frame)) => frame,
                end => return Poll::Ready(end),
            };
            match frame.into_data() {
                Ok(data) => this.rest = data,
                Err(other) => return Poll::Ready(Some(Ok(other))),
            }
        }
        let piece = this.rest.split_to(PIECE.min(this.rest.len()));
        Poll::Ready(Some(Ok(Frame::data(piece))))
    }

    fn is_end_stream(&self) -> bool {
        self.rest.is_empty() && self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        let rest = self.rest.len() as u64;
        let of = self.body.size_hint();
        let mut size = SizeHint::new();
        if let Some(upper) = of.upper() {
            size.set_upper(upper.saturating_add(rest));
        }
        size.set_lower(of.lower().saturating_add(rest));
        size
    }
}

#[cfg(test)]
#[path = "sending_tests.rs"]
mod tests;

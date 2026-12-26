//! What an answer leaves unread of its request's body: a refusal, or a path that does not exist.
//! hyper then closes the connection without a word, and the client loses the request it sends
//! next, or this very answer. As Kestrel (the Gateway's server), the rest is read and thrown
//! away; when it is not worth it, the answer says that the connection ends.

use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody};
use axum::http::{HeaderValue, Request, Response, header};
use hyper::body::{Frame, Incoming, SizeHint};

/// The most that is read to throw it away: the longest body a route takes.
const MOST: u64 = 4 << 20;
/// The longest that reading it may take, as Kestrel gives.
const TIME: Duration = Duration::from_secs(5);

/// Where a request's body comes back to once nobody reads it any more.
pub(super) struct Unread {
    back: Arc<Mutex<Option<Incoming>>>,
    /// The client sends the body only if it is asked to: reading it would ask.
    waits: bool,
}

/// `request` with a body that comes back to the [`Unread`].
pub(super) fn watched(request: Request<Incoming>) -> (Request<Body>, Unread) {
    let back = Arc::new(Mutex::new(None));
    let unread = Unread {
        back: Arc::clone(&back),
        waits: request.headers().contains_key(header::EXPECT),
    };
    let request = request.map(|body| {
        let body = Some(body);
        Body::new(Lent { body, back })
    });
    (request, unread)
}

impl Unread {
    /// Reads what is left of the body, or has `answer` say that the connection ends.
    pub(super) async fn settle(self, answer: &mut Response<Body>) {
        let left = self
            .back
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(body) = left.filter(|body| !body.is_end_stream()) else {
            return;
        };
        let read = !self.waits
            && body.size_hint().lower() <= MOST
            && tokio::time::timeout(TIME, throw_away(body)).await == Ok(true);
        if !read {
            let close = HeaderValue::from_static("close");
            answer.headers_mut().insert(header::CONNECTION, close);
        }
    }
}

/// Reads `body`; whether it came to its end within [`MOST`].
async fn throw_away(mut body: Incoming) -> bool {
    let mut read = 0;
    loop {
        match std::future::poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
            None => return true,
            Some(Err(_)) => return false,
            Some(Ok(frame)) => read += frame.data_ref().map_or(0, |data| data.len() as u64),
        }
        if read > MOST {
            return false;
        }
    }
}

/// A body that goes back when it is dropped.
struct Lent {
    body: Option<Incoming>,
    back: Arc<Mutex<Option<Incoming>>>,
}

impl HttpBody for Lent {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        match &mut self.body {
            Some(body) => Pin::new(body).poll_frame(cx),
            None => Poll::Ready(None),
        }
    }

    fn is_end_stream(&self) -> bool {
        self.body.as_ref().is_none_or(HttpBody::is_end_stream)
    }

    fn size_hint(&self) -> SizeHint {
        self.body
            .as_ref()
            .map_or_else(SizeHint::default, HttpBody::size_hint)
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        *self.back.lock().unwrap_or_else(PoisonError::into_inner) = self.body.take();
    }
}

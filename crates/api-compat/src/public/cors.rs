//! Which web pages may read the answers: any, as the mainnet Gateway lets them (its answers to
//! the same requests, 26 December 2026).

use axum::extract::Request;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse as _, Response};

/// How long a browser may remember a preflight's answer, in seconds: the Gateway's 20 days.
const REMEMBER: HeaderValue = HeaderValue::from_static("1728000");

/// What a page may read besides the body: how far back a pruned node's history goes, and when a
/// client that spent its budget may come back.
const EXPOSED: HeaderValue = HeaderValue::from_static("radixd-history-from, retry-after");

/// The answer to a browser asking, before a page's request, whether it may be sent. `None` for
/// any other request.
pub(super) fn preflight(request: &Request) -> Option<Response> {
    let headers = request.headers();
    if request.method() != Method::OPTIONS || !headers.contains_key(header::ORIGIN) {
        return None;
    }
    let method = headers.get(header::ACCESS_CONTROL_REQUEST_METHOD)?;
    let mut answer = StatusCode::NO_CONTENT.into_response();
    let said = answer.headers_mut();
    said.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, any_page());
    said.insert(header::ACCESS_CONTROL_ALLOW_METHODS, method.clone());
    if let Some(asked) = headers.get(header::ACCESS_CONTROL_REQUEST_HEADERS) {
        said.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, asked.clone());
    }
    said.insert(header::ACCESS_CONTROL_MAX_AGE, REMEMBER);
    Some(answer)
}

/// `answer`, which any page may read. Said also to requests without `Origin`, so a cache between
/// the two never keeps an answer that pages may not read.
pub(super) fn open_to_pages(mut answer: Response) -> Response {
    let said = answer.headers_mut();
    said.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, any_page());
    said.insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED);
    answer
}

const fn any_page() -> HeaderValue {
    HeaderValue::from_static("*")
}

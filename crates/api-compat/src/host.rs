//! The API's answer to a request whose `Host` it does not answer; which names it answers is
//! `radixd_admin_core::HostRule`, shared with the metrics endpoint.

/// The answer to a request whose `Host` is not answered: 403, with a code and no words, as
/// no browser page may read it anyway.
#[must_use]
pub fn refused() -> axum::response::Response {
    use axum::response::IntoResponse as _;
    (
        axum::http::StatusCode::FORBIDDEN,
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        r#"{"code":"host_not_allowed"}"#,
    )
        .into_response()
}

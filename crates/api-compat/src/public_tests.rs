#![allow(clippy::unwrap_used, reason = "test")]

use axum::body::Body;
use axum::http::Method;
use axum::routing::post;

use super::*;

const CLIENT: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 7));
const WORK: Duration = Duration::from_millis(30);

/// A route whose read takes [`WORK`], and one that never answers.
fn app() -> Router {
    let read = || async {
        let work = crate::cost::measured(|| std::thread::sleep(WORK));
        tokio::task::spawn_blocking(work).await.unwrap();
        "read"
    };
    Router::new()
        .route("/read", post(read))
        .route("/never", post(std::future::pending::<()>))
}

fn public(saved: Duration) -> Public {
    let per_second = Duration::from_millis(1);
    let mut public = Public::new(Some(Budget { per_second, saved }), Proxies::default());
    public.answer_time = Duration::from_millis(200);
    public
}

fn request(method: Method, path: &str, headers: &[(&str, &str)]) -> Request {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.body(Body::empty()).unwrap()
}

/// The status and the headers this module says, in order, and the body.
async fn said(answer: Response) -> (u16, Vec<String>, String) {
    let mut headers: Vec<_> = answer
        .headers()
        .iter()
        .filter(|(name, _)| name.as_str().starts_with("access-") || *name == header::RETRY_AFTER)
        .map(|(name, value)| format!("{name}: {}", value.to_str().unwrap()))
        .collect();
    headers.sort();
    let status = answer.status().as_u16();
    let body = axum::body::to_bytes(answer.into_body(), 1 << 16)
        .await
        .unwrap();
    (status, headers, String::from_utf8(body.to_vec()).unwrap())
}

const ANY: &str = "access-control-allow-origin: *";
const READABLE: &str = "access-control-expose-headers: radixd-history-from, retry-after";

#[tokio::test]
async fn a_client_pays_what_its_reads_take_and_then_waits_while_others_go_on() {
    let public = public(WORK);
    let ask = |client| public.answer(client, request(Method::POST, "/read", &[]), app());
    let open = vec![ANY.to_owned(), READABLE.to_owned()];
    assert_eq!(
        said(ask(CLIENT).await).await,
        (200, open.clone(), "read".into())
    );
    let (status, headers, body) = said(ask(CLIENT).await).await;
    assert_eq!((status, &headers[..2]), (429, &open[..]));
    // It owes under what its budget saves, at a millisecond a second.
    let wait = headers[2].strip_prefix("retry-after: ").unwrap();
    assert!((1..=31).contains(&wait.parse::<u64>().unwrap()), "{wait}");
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["code"], 429);
    assert!(body["message"].is_string() && body["trace_id"].is_string());
    let other = IpAddr::from([203, 0, 113, 1]);
    assert_eq!(ask(other).await.status(), 200);
}

#[tokio::test]
async fn clients_behind_this_machine_s_proxy_have_a_budget_each() {
    let public = public(WORK);
    let ask = async |client| {
        let request = request(Method::POST, "/read", &[("x-forwarded-for", client)]);
        let here = IpAddr::from([127, 0, 0, 1]);
        public.answer(here, request, app()).await.status()
    };
    assert_eq!(ask("192.0.2.7").await, 200);
    assert_eq!(ask("192.0.2.7").await, 429);
    assert_eq!(ask("203.0.113.1").await, 200);
}

#[tokio::test]
async fn without_a_budget_nobody_waits() {
    let public = Public::new(None, Proxies::default());
    for _ in 0..5 {
        let answer = public.answer(CLIENT, request(Method::POST, "/read", &[]), app());
        assert_eq!(said(answer.await).await.0, 200);
    }
}

#[tokio::test]
async fn a_request_that_takes_too_long_is_given_up() {
    let public = public(WORK);
    let answer = public.answer(CLIENT, request(Method::POST, "/never", &[]), app());
    let (status, headers, body) = said(answer.await).await;
    assert_eq!((status, headers.len()), (408, 2));
    assert!(body.contains("\"code\":408"), "{body}");
}

/// The mainnet Gateway's answers to the same requests, 26 December 2026.
#[tokio::test]
async fn browsers_are_answered_as_the_gateway_answers_them() {
    let public = public(WORK);
    let page = ("origin", "https://a.example");
    let method = ("access-control-request-method", "POST");
    let wanted = (
        "access-control-request-headers",
        "content-type,rdx-app-name",
    );
    let ask =
        |headers: &[_]| public.answer(CLIENT, request(Method::OPTIONS, "/read", headers), app());
    let mut expected = vec![
        "access-control-allow-headers: content-type,rdx-app-name",
        "access-control-allow-methods: POST",
        ANY,
        "access-control-max-age: 1728000",
    ];
    let answer = said(ask(&[page, method, wanted]).await).await;
    assert_eq!(
        answer,
        (
            204,
            expected.iter().map(|h| (*h).to_owned()).collect(),
            String::new()
        )
    );
    expected.remove(0);
    let answer = said(ask(&[page, method]).await).await;
    assert_eq!(
        (answer.0, answer.1),
        (204, expected.iter().map(|h| (*h).to_owned()).collect())
    );
    // Not a preflight: the route's own answer to a method it does not take.
    for headers in [&[page][..], &[method], &[]] {
        let answer = ask(headers).await;
        assert_eq!(answer.headers()[header::ALLOW], "POST");
        assert_eq!(answer.status(), 405, "{headers:?}");
    }
}

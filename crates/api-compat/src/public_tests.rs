#![allow(clippy::unwrap_used, reason = "test")]

use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::Body;
use axum::http::Method;
use axum::routing::post;

use super::*;

const CLIENT: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 7));
const WORK: Duration = Duration::from_millis(30);

/// How many [`LONG`] works are being done now, also those nobody waits for any more.
static WORKING: AtomicUsize = AtomicUsize::new(0);
const LONG: Duration = Duration::from_millis(400);

/// A work as a preview: on a thread of its own, which goes on when the client is gone.
async fn long() -> &'static str {
    let work = crate::cost::measured(crate::cost::Work::Reads, || {
        WORKING.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(LONG);
        WORKING.fetch_sub(1, Ordering::SeqCst);
    });
    tokio::task::spawn_blocking(work).await.unwrap();
    "long"
}

/// A route whose read takes [`WORK`], a long one, and one that never answers.
fn app() -> Router {
    let read = || async {
        let work = crate::cost::measured(crate::cost::Work::Reads, || std::thread::sleep(WORK));
        tokio::task::spawn_blocking(work).await.unwrap();
        "read"
    };
    Router::new()
        .route("/read", post(read))
        .route("/long", post(long))
        .route("/never", post(std::future::pending::<()>))
}

fn public(saved: Duration) -> Public {
    let per_second = Duration::from_millis(1);
    let mut public = Public::new(Some(Budget { per_second, saved }), 4, Proxies::default());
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
    let public = Public::new(None, 4, Proxies::default());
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

#[tokio::test]
async fn opening_connections_is_charged_apart_and_not_to_the_proxies() {
    let public = public(WORK * 10);
    // A tenth of what the client may save up, spent at once by one costly agreement.
    let agree = || async { std::thread::sleep(WORK) };
    assert_eq!(public.opened(CLIENT, agree()).await, Some(()));
    assert_eq!(public.opened(CLIENT, agree()).await, None);
    // Its requests, on a connection it already had, are still answered.
    let answer = public.answer(CLIENT, request(Method::POST, "/read", &[]), app());
    assert_eq!(answer.await.status(), 200);
    let other = IpAddr::V4(std::net::Ipv4Addr::new(198, 51, 100, 7));
    assert_eq!(public.opened(other, agree()).await, Some(()));
    for _ in 0..3 {
        let proxy = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        assert_eq!(public.opened(proxy, agree()).await, Some(()));
    }
    // Waiting costs nothing.
    let patient = IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 7));
    for _ in 0..3 {
        let waited = public.opened(patient, tokio::time::sleep(WORK)).await;
        assert_eq!(waited, Some(()));
    }
}

/// Once `count` long works are being done; and that no more are a while later.
async fn working(count: usize) {
    while WORKING.load(Ordering::SeqCst) != count {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    tokio::time::sleep(LONG / 8).await;
    assert_eq!(WORKING.load(Ordering::SeqCst), count);
}

/// The one test that asks for `/long`: [`WORKING`] is everyone's.
#[tokio::test]
async fn a_client_has_three_requests_worked_on_at_once_even_if_it_hangs_up() {
    let mut public = public(LONG);
    public.answer_time = Duration::from_secs(20);
    let public = Arc::new(public);
    let ask = |client: IpAddr| {
        let public = Arc::clone(&public);
        tokio::spawn(async move {
            let request = request(Method::POST, "/long", &[]);
            public.answer(client, request, app()).await.status()
        })
    };
    let first: Vec<_> = (0..3).map(|_| ask(CLIENT)).collect();
    working(3).await;
    for gone in &first {
        gone.abort();
    }
    let next: Vec<_> = (0..20).map(|_| ask(CLIENT)).collect();
    // Those it hung up on still have its turns, and nobody else waits for them.
    working(3).await;
    let other = ask(IpAddr::from([203, 0, 113, 1]));
    working(4).await;
    assert_eq!(other.await.unwrap(), 200);
    // The first to end cost all it had: the twenty, admitted before, are not worked on.
    for answer in next {
        assert_eq!(answer.await.unwrap(), 429);
    }
}

/// Of those that wait for the one thread, whoever came last waits for one turn of each at most.
#[tokio::test]
async fn a_client_waits_for_one_turn_at_most_of_each_in_a_crowd_that_came_earlier() {
    let budget = Budget {
        per_second: WORK,
        saved: Duration::from_secs(60),
    };
    let public = Arc::new(Public::new(Some(budget), 1, Proxies::default()));
    let order = Arc::new(std::sync::Mutex::new(Vec::new()));
    let ask = |last: u8| {
        let (public, order) = (Arc::clone(&public), Arc::clone(&order));
        let read = async move || {
            let turn = crate::cost::read_turn().await.map_err(|_| busy())?;
            order.lock().unwrap().push(last);
            let work = crate::cost::measured(crate::cost::Work::Reads, move || {
                std::thread::sleep(WORK);
            });
            // Charged before the turn is passed on, as a real read is.
            let read = tokio::task::spawn_blocking(move || {
                work();
                drop(turn);
            });
            read.await.unwrap();
            Ok::<_, Response>("read")
        };
        let app = Router::new().route("/read", post(read));
        let client = IpAddr::from([198, 51, last, 1]);
        tokio::spawn(async move {
            let asked = public.answer(client, request(Method::POST, "/read", &[]), app);
            asked.await.status().as_u16()
        })
    };
    let crowd = 1..=5;
    for client in crowd.clone().cycle().take(5 * 4) {
        assert_eq!(ask(client).await.unwrap(), 200);
    }
    order.lock().unwrap().clear();
    let mut asked: Vec<_> = crowd.cycle().take(5 * 3).map(ask).collect();
    tokio::time::sleep(WORK / 3).await;
    asked.push(ask(9));
    for answer in asked {
        assert_eq!(answer.await.unwrap(), 200);
    }
    let order = order.lock().unwrap();
    assert_eq!(order.len(), 16);
    let before = order.iter().take_while(|&&last| last != 9);
    let mut seen = std::collections::BTreeSet::new();
    assert!(
        before.into_iter().all(|last| seen.insert(last)),
        "{order:?}"
    );
}

#[tokio::test]
async fn whoever_waited_too_long_is_told_when_to_come_back() {
    let (status, headers, body) = said(busy()).await;
    assert_eq!((status, headers), (503, vec!["retry-after: 1".to_owned()]));
    assert!(body.contains("\"code\":503"), "{body}");
}

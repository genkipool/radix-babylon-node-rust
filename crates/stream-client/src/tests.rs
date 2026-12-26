use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into()
}

/// Answers `answers` connections in turn with a 200 and the body given, then stops.
fn server(answers: Vec<&'static str>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for answer in answers {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
            s.write_all(reply.as_bytes()).unwrap();
            // Closed with a part of the request unread, the system would drop the answer.
            s.shutdown(std::net::Shutdown::Write).unwrap();
            let _ = std::io::copy(&mut s, &mut std::io::sink());
        }
    });
    url
}

/// Accepts connections and drops them unanswered, counting them.
fn hang_up() -> (String, std::sync::Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(AtomicUsize::new(0));
    let counter = std::sync::Arc::clone(&seen);
    std::thread::spawn(move || {
        for s in listener.incoming() {
            counter.fetch_add(1, Ordering::SeqCst);
            drop(s);
        }
    });
    (url, seen)
}

#[test]
fn the_url_is_the_stream_under_the_core_api() {
    assert_eq!(
        stream_url("http://h:3333/"),
        "http://h:3333/core/stream/ledger-transactions"
    );
    assert_eq!(
        stream_url("http://h"),
        "http://h/core/stream/ledger-transactions"
    );
}

#[test]
fn waits_double_up_to_thirty_seconds() {
    assert_eq!(next_wait(FIRST_WAIT), Duration::from_secs(2));
    assert_eq!(next_wait(Duration::from_secs(16)), MAX_WAIT);
    assert_eq!(next_wait(MAX_WAIT), MAX_WAIT);
}

#[test]
fn the_answer_is_returned_whole() {
    let url = server(vec!["{\"ok\":1}"]);
    let a = agent();
    let post = Post {
        agent: &a,
        url: &url,
        attempts: 1,
        max_bytes: 100,
        keep_going: &|| true,
    };
    assert_eq!(post.send("{}").unwrap(), b"{\"ok\":1}");
}

#[test]
fn a_body_over_the_cap_is_refused_and_not_tried_again() {
    let url = server(vec!["0123456789", "0123"]);
    let a = agent();
    let post = Post {
        agent: &a,
        url: &url,
        attempts: 2,
        max_bytes: 4,
        keep_going: &|| true,
    };
    assert!(post.send("{}").is_err());
}

#[test]
fn a_failed_post_is_tried_again_after_the_first_wait() {
    let (url, seen) = hang_up();
    let a = agent();
    let started = Instant::now();
    // Long enough for the first wait (1 s) and the second attempt, then stop during the second
    // wait (2 s): exactly two attempts, and no sleep through the whole of it.
    let keep_going = || started.elapsed() < FIRST_WAIT + Duration::from_millis(500);
    let post = Post {
        agent: &a,
        url: &url,
        attempts: 5,
        max_bytes: 4,
        keep_going: &keep_going,
    };
    assert!(matches!(post.send("{}"), Err(PostError::Failed(why)) if !why.is_empty()));
    assert_eq!(seen.load(Ordering::SeqCst), 2);
    assert!(
        started.elapsed() < FIRST_WAIT * 2,
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn nothing_waits_after_the_last_attempt() {
    let (url, seen) = hang_up();
    let a = agent();
    let post = Post {
        agent: &a,
        url: &url,
        attempts: 1,
        max_bytes: 4,
        keep_going: &|| true,
    };
    let started = Instant::now();
    assert!(post.send("{}").is_err());
    assert_eq!(seen.load(Ordering::SeqCst), 1);
    assert!(started.elapsed() < FIRST_WAIT, "{:?}", started.elapsed());
}

#[test]
fn a_stop_before_the_first_attempt_posts_nothing() {
    let url = server(vec!["{}"]);
    let a = agent();
    let post = Post {
        agent: &a,
        url: &url,
        attempts: 3,
        max_bytes: 4,
        keep_going: &|| false,
    };
    assert_eq!(post.send("{}"), Err(PostError::Failed(String::new())));
}

#[test]
fn zero_attempts_still_tries_once() {
    let url = server(vec!["{}"]);
    let a = agent();
    let post = Post {
        agent: &a,
        url: &url,
        attempts: 0,
        max_bytes: 4,
        keep_going: &|| true,
    };
    assert_eq!(post.send("{}").unwrap(), b"{}");
}

#[test]
fn debug_names_the_url_and_hides_the_stop_check() {
    let a = agent();
    let post = Post {
        agent: &a,
        url: "http://h",
        attempts: 2,
        max_bytes: 4,
        keep_going: &|| true,
    };
    assert_eq!(
        format!("{post:?}"),
        "Post { url: \"http://h\", attempts: 2, max_bytes: 4, .. }"
    );
}

use std::io::{BufRead as _, BufReader, Read as _, Write as _};

use super::*;

const SOON: Duration = Duration::from_secs(10);

/// Answers one request with `status` and `body`; what it was asked.
fn node(status: &str, body: &'static str) -> (String, std::thread::JoinHandle<(String, String)>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let asked = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut lines = BufReader::new(stream.try_clone().unwrap());
        let (mut first, mut line, mut length) = (String::new(), String::new(), 0);
        let mut closes = false;
        lines.read_line(&mut first).unwrap();
        while line != "\r\n" {
            line.clear();
            lines.read_line(&mut line).unwrap();
            let lower = line.to_ascii_lowercase();
            closes |= lower == "connection: close\r\n";
            if let Some(n) = lower.strip_prefix("content-length:") {
                length = n.trim().parse().unwrap();
            }
        }
        assert!(closes, "the end of a large answer would wait");
        let mut sent = vec![0; length];
        lines.read_exact(&mut sent).unwrap();
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body.as_bytes()).unwrap();
        (first, String::from_utf8(sent).unwrap())
    });
    (url, asked)
}

#[test]
fn an_answer_comes_with_its_status_whatever_it_is() {
    for (status, code) in [("200 OK", 200), ("400 Bad Request", 400)] {
        let (url, asked) = node(status, "{\"a\":1}");
        let answer = CoreClient::new(&url).post("/core/x", b"{}", SOON);
        assert_eq!(answer, Ok((code, b"{\"a\":1}".to_vec())));
        let (line, sent) = asked.join().unwrap();
        assert_eq!(line, "POST /core/x HTTP/1.1\r\n");
        assert_eq!(sent, "{}");
    }
}

#[test]
fn a_node_that_is_not_there_gives_no_answer() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", taken.local_addr().unwrap());
    drop(taken);
    let why = CoreClient::new(&url)
        .post("/core/x", b"{}", SOON)
        .unwrap_err();
    assert!(why.contains("refused"), "{why}");
}

#[test]
fn a_node_that_says_nothing_is_waited_for_only_so_long() {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", silent.local_addr().unwrap());
    let began = std::time::Instant::now();
    let within = Duration::from_millis(200);
    let answer = CoreClient::new(&url).post("/core/x", b"{}", within);
    assert_eq!(answer.unwrap_err(), "timeout after 200ms");
    assert!(began.elapsed() < SOON);
}

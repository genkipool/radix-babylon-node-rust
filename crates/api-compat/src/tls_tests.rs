use std::time::Duration;

use axum::Router;
use axum::routing::get;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore, SupportedProtocolVersion};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsConnector;

use super::*;
use crate::guard::{GuardedListener, LIMITS};
use crate::public::{Proxies, Public};
use crate::serve::serve_https;

/// A certificate for `node.example`, as its chain and key files.
struct Files {
    dir: tempfile::TempDir,
    certificate: Certificate,
}

type Pair = rcgen::CertifiedKey<rcgen::KeyPair>;

fn pair() -> Pair {
    rcgen::generate_simple_self_signed(["node.example".to_owned()]).unwrap()
}

impl Files {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let certificate =
            Certificate::new(dir.path().join("chain.pem"), dir.path().join("key.pem"));
        Self { dir, certificate }
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.dir.path().join(name), text).unwrap();
    }

    fn write_pair(&self, pair: &Pair) {
        self.write("chain.pem", &pair.cert.pem());
        self.write("key.pem", &pair.signing_key.serialize_pem());
    }
}

/// `GET /` over TLS, trusting only `trusted`: the answer, or why there is none.
async fn ask(
    address: std::net::SocketAddr,
    trusted: &Pair,
    version: &'static SupportedProtocolVersion,
) -> std::io::Result<String> {
    let mut roots = RootCertStore::empty();
    roots.add(trusted.cert.der().clone()).unwrap();
    let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_protocol_versions(&[version])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let tcp = TcpStream::connect(address).await?;
    let name = ServerName::try_from("node.example").unwrap();
    let mut tls = TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await?;
    tls.write_all(b"GET / HTTP/1.1\r\nHost: node.example\r\nConnection: close\r\n\r\n")
        .await?;
    let mut answer = String::new();
    tls.read_to_string(&mut answer).await?;
    Ok(answer)
}

async fn serve(certificate: &Certificate) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new().route("/", get(|| async { "ok" }));
    let guarded = GuardedListener::new(listener, LIMITS);
    let public = Arc::new(Public::new(None, 4, Proxies::default()));
    let door = (certificate.acceptor().unwrap(), public);
    tokio::spawn(serve_https(guarded, door, app, std::future::pending()));
    address
}

#[tokio::test]
async fn a_renewed_certificate_is_used_and_a_broken_one_is_not() {
    let files = Files::new();
    let address = serve(&files.certificate).await;
    let (old, new) = (pair(), pair());
    let (v12, v13) = (&rustls::version::TLS12, &rustls::version::TLS13);
    // No certificate yet: nobody is answered.
    assert!(!files.certificate.is_ready());
    assert!(ask(address, &old, v13).await.is_err());

    files.write_pair(&old);
    assert_eq!(files.certificate.reload(), Ok(true));
    assert!(files.certificate.is_ready());
    assert_eq!(files.certificate.reload(), Ok(false));
    for version in [v12, v13] {
        let answer = ask(address, &old, version).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert!(answer.ends_with("\r\n\r\nok"), "{answer}");
    }

    // The key's file spoiled under a certificate in use: told now, not when radixd starts again.
    files.write("key.pem", &new.signing_key.serialize_pem());
    let spoiled = files.certificate.reload();
    assert!(matches!(spoiled, Err(TlsError::Unusable(_))), "{spoiled:?}");
    assert!(ask(address, &old, v13).await.is_ok());
    files.write_pair(&old);
    assert_eq!(files.certificate.reload(), Ok(false));

    // Renewed half way: the new certificate with the old key.
    files.write("chain.pem", &new.cert.pem());
    let half = files.certificate.reload();
    assert!(matches!(half, Err(TlsError::Unusable(_))), "{half:?}");
    assert!(ask(address, &old, v13).await.is_ok());

    files.write_pair(&new);
    assert_eq!(files.certificate.reload(), Ok(true));
    assert!(ask(address, &new, v13).await.is_ok());
    assert!(ask(address, &old, v13).await.is_err());
}

#[test]
fn files_that_cannot_be_used_say_which_and_why() {
    let files = Files::new();
    let (chain, key) = (
        files.dir.path().join("chain.pem"),
        files.dir.path().join("key.pem"),
    );
    let pair = pair();
    let unread = |of: &Path| match files.certificate.reload() {
        Err(TlsError::Read { path, .. }) => assert_eq!(path, of),
        other => panic!("{other:?}"),
    };
    unread(&chain);
    let pem = pair.cert.pem();
    for text in ["", "not a certificate", &pem[..pem.len() / 2]] {
        files.write("chain.pem", text);
        assert_eq!(
            files.certificate.reload(),
            Err(TlsError::NoCertificate(chain.clone())),
            "{text}"
        );
    }
    files.write("chain.pem", &pem);
    unread(&key);
    files.write("key.pem", &pem);
    assert_eq!(files.certificate.reload(), Err(TlsError::NoKey(key)));
    assert!(!files.certificate.is_ready());
}

#[tokio::test]
async fn a_client_that_speaks_in_clear_is_not_answered() {
    let files = Files::new();
    files.write_pair(&pair());
    files.certificate.reload().unwrap();
    let mut clear = TcpStream::connect(serve(&files.certificate).await)
        .await
        .unwrap();
    clear.write_all(b"GET / HTTP/1.1\r\n\r\n").await.unwrap();
    let mut answer = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(5), clear.read_to_end(&mut answer));
    let _ = read.await.expect("closed at once");
    assert!(!answer.starts_with(b"HTTP"), "{answer:?}");
}

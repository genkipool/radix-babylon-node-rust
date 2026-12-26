//! HTTPS for the public address: the operator's certificate and its key, read from two PEM files
//! and read again while serving, so a renewed one is used without a restart. New connections get
//! the new certificate; those already open keep theirs. A certificate that cannot be used never
//! takes the place of one that can, and without any, no connection is answered: never in clear.

mod validity;

use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert, ServerConfig};
use rustls::sign::CertifiedKey;
use tokio_rustls::TlsAcceptor;

pub use validity::{Standing, Validity};

/// Why a certificate cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TlsError {
    /// A file could not be read.
    Read {
        /// The file.
        path: PathBuf,
        /// The system's words.
        reason: String,
    },
    /// The file has no PEM certificate, or one that is cut or damaged.
    NoCertificate(PathBuf),
    /// The file has no PEM private key without a password.
    NoKey(PathBuf),
    /// The key is not the certificate's, or neither is of a kind known here.
    Unusable(String),
}

/// The certificate connections get now, if any.
#[derive(Debug, Default)]
struct Current(RwLock<Option<Arc<CertifiedKey>>>);

impl Current {
    fn get(&self) -> Option<Arc<CertifiedKey>> {
        let current = self.0.read().unwrap_or_else(PoisonError::into_inner);
        current.clone()
    }
}

impl ResolvesServerCert for Current {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        self.get()
    }
}

/// A certificate and its key, in files.
#[derive(Debug)]
pub struct Certificate {
    chain: PathBuf,
    key: PathBuf,
    provider: Arc<CryptoProvider>,
    current: Arc<Current>,
}

impl Certificate {
    /// The certificate of `chain` (its own first, then those that vouch for it) with the private
    /// key of `key`. Nothing is read until [`Self::reload`].
    #[must_use]
    pub fn new(chain: PathBuf, key: PathBuf) -> Self {
        Self {
            chain,
            key,
            provider: Arc::new(aws_lc_rs::default_provider()),
            current: Arc::default(),
        }
    }

    /// What takes the connections: TLS 1.2 or 1.3, with whatever certificate is current.
    ///
    /// # Errors
    /// [`TlsError::Unusable`] if the TLS library offers neither version.
    pub fn acceptor(&self) -> Result<TlsAcceptor, TlsError> {
        let mut config = ServerConfig::builder_with_provider(Arc::clone(&self.provider))
            .with_safe_default_protocol_versions()
            .map_err(|e| TlsError::Unusable(e.to_string()))?
            .with_no_client_auth()
            .with_cert_resolver(Arc::clone(&self.current) as _);
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(TlsAcceptor::from(Arc::new(config)))
    }

    /// Whether there is a certificate to answer with.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.current.get().is_some()
    }

    /// Reads the files again; whether their certificate is a new one, in use from now on.
    ///
    /// # Errors
    /// [`TlsError`]; the certificate in use, if any, stays.
    pub fn reload(&self) -> Result<bool, TlsError> {
        let chain = self.certificates(&read(&self.chain)?)?;
        // The key too when the certificate is the one in use: spoiled, it would only be told
        // when radixd starts again and cannot serve.
        let pair = self.pair(chain, &read(&self.key)?)?;
        if self.current.get().is_some_and(|c| c.cert == pair.cert) {
            return Ok(false);
        }
        let mut current = self
            .current
            .0
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        *current = Some(Arc::new(pair));
        Ok(true)
    }

    /// The dates of the certificate in use.
    #[must_use]
    pub fn validity(&self) -> Option<Validity> {
        Validity::of(self.current.get()?.cert.first()?)
    }

    /// Whether files that hold `chain` and `key` could be used, and between which dates.
    ///
    /// # Errors
    /// [`TlsError`], as [`Self::reload`] would say.
    pub fn check(&self, chain: &[u8], key: &[u8]) -> Result<Validity, TlsError> {
        let pair = self.pair(self.certificates(chain)?, key)?;
        let dates = pair.cert.first().and_then(|own| Validity::of(own));
        dates.ok_or_else(|| TlsError::NoCertificate(self.chain.clone()))
    }

    /// Every certificate of `pem`, what the chain's file holds; at least one.
    fn certificates(&self, pem: &[u8]) -> Result<Vec<CertificateDer<'static>>, TlsError> {
        match CertificateDer::pem_slice_iter(pem).collect::<Result<Vec<_>, _>>() {
            Ok(chain) if !chain.is_empty() => Ok(chain),
            _ => Err(TlsError::NoCertificate(self.chain.clone())),
        }
    }

    /// `chain` with the private key of `pem`, what the key's file holds.
    fn pair(
        &self,
        chain: Vec<CertificateDer<'static>>,
        pem: &[u8],
    ) -> Result<CertifiedKey, TlsError> {
        let key =
            PrivateKeyDer::from_pem_slice(pem).map_err(|_| TlsError::NoKey(self.key.clone()))?;
        CertifiedKey::from_der(chain, key, &self.provider)
            .map_err(|e| TlsError::Unusable(e.to_string()))
    }
}

fn read(path: &Path) -> Result<Vec<u8>, TlsError> {
    std::fs::read(path).map_err(|e| TlsError::Read {
        path: path.to_owned(),
        reason: e.to_string(),
    })
}

#[cfg(test)]
#[path = "tls_tests.rs"]
mod tests;

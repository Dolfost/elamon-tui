//! The service's certificate is self-signed: this client trusts exactly one certificate per
//! computer, the one whose SHA-256 it pinned at pairing. No CA roots, no host name check (the
//! computer is reached by addresses and names that change), and no way to accept anything else.
//! The handshake's signature is still verified, with the ring provider's algorithms, so a server
//! must hold the pinned certificate's key, not just show the certificate.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, SignatureScheme};
use sha2::{Digest, Sha256};

/// The SHA-256 of a certificate (DER), as the protocol writes it: 64 lowercase hex characters.
pub fn fingerprint(der: &[u8]) -> String {
	data_encoding::HEXLOWER.encode(Sha256::digest(der).as_slice())
}

/// Whether `fp` is a fingerprint: 64 hex characters.
pub fn is_fingerprint(fp: &str) -> bool {
	fp.len() == 64 && fp.bytes().all(|b| b.is_ascii_hexdigit())
}

/// "1F0E 8D2C …", the first 32 characters in groups of four, as `elamond pair` prints it.
pub fn printed(fp: &str) -> String {
	let head: String = fp.chars().take(32).collect::<String>().to_ascii_uppercase();
	head.as_bytes()
		.chunks(4)
		.map(|c| String::from_utf8_lossy(c).into_owned())
		.collect::<Vec<_>>()
		.join(" ")
}

/// "1F:0E:8D:…", all of it, as a browser shows a certificate's.
pub fn colons(fp: &str) -> String {
	fp.to_ascii_uppercase()
		.as_bytes()
		.chunks(2)
		.map(|c| String::from_utf8_lossy(c).into_owned())
		.collect::<Vec<_>>()
		.join(":")
}

fn algorithms() -> WebPkiSupportedAlgorithms {
	rustls::crypto::ring::default_provider().signature_verification_algorithms
}

/// Accepts only the certificate whose SHA-256 is `fp`.
#[derive(Debug)]
pub struct Pinned {
	fp: String,
	algs: WebPkiSupportedAlgorithms,
}

impl Pinned {
	pub fn new(fp: &str) -> Pinned {
		Pinned {
			fp: fp.to_ascii_lowercase(),
			algs: algorithms(),
		}
	}
}

impl ServerCertVerifier for Pinned {
	fn verify_server_cert(
		&self,
		end_entity: &CertificateDer<'_>,
		_intermediates: &[CertificateDer<'_>],
		_server_name: &ServerName<'_>,
		_ocsp_response: &[u8],
		_now: UnixTime,
	) -> Result<ServerCertVerified, rustls::Error> {
		if fingerprint(end_entity.as_ref()) == self.fp {
			Ok(ServerCertVerified::assertion())
		} else {
			Err(rustls::Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure))
		}
	}

	fn verify_tls12_signature(
		&self,
		message: &[u8],
		cert: &CertificateDer<'_>,
		dss: &DigitallySignedStruct,
	) -> Result<HandshakeSignatureValid, rustls::Error> {
		verify_tls12_signature(message, cert, dss, &self.algs)
	}

	fn verify_tls13_signature(
		&self,
		message: &[u8],
		cert: &CertificateDer<'_>,
		dss: &DigitallySignedStruct,
	) -> Result<HandshakeSignatureValid, rustls::Error> {
		verify_tls13_signature(message, cert, dss, &self.algs)
	}

	fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
		self.algs.supported_schemes()
	}
}

/// For pairing by address: notes the certificate presented and refuses it, so the handshake ends
/// there. Nothing is ever exchanged over it; the person compares the fingerprint, and only then is
/// the computer reached again with `Pinned`.
#[derive(Debug)]
pub struct Recorder {
	seen: Mutex<Option<String>>,
	algs: WebPkiSupportedAlgorithms,
}

impl Recorder {
	pub fn new() -> Recorder {
		Recorder {
			seen: Mutex::new(None),
			algs: algorithms(),
		}
	}

	pub fn seen(&self) -> Option<String> {
		self.seen.lock().ok().and_then(|s| s.clone())
	}
}

impl ServerCertVerifier for Recorder {
	fn verify_server_cert(
		&self,
		end_entity: &CertificateDer<'_>,
		_intermediates: &[CertificateDer<'_>],
		_server_name: &ServerName<'_>,
		_ocsp_response: &[u8],
		_now: UnixTime,
	) -> Result<ServerCertVerified, rustls::Error> {
		if let Ok(mut s) = self.seen.lock() {
			*s = Some(fingerprint(end_entity.as_ref()));
		}
		Err(rustls::Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure))
	}

	fn verify_tls12_signature(
		&self,
		message: &[u8],
		cert: &CertificateDer<'_>,
		dss: &DigitallySignedStruct,
	) -> Result<HandshakeSignatureValid, rustls::Error> {
		verify_tls12_signature(message, cert, dss, &self.algs)
	}

	fn verify_tls13_signature(
		&self,
		message: &[u8],
		cert: &CertificateDer<'_>,
		dss: &DigitallySignedStruct,
	) -> Result<HandshakeSignatureValid, rustls::Error> {
		verify_tls13_signature(message, cert, dss, &self.algs)
	}

	fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
		self.algs.supported_schemes()
	}
}

/// A TLS configuration that trusts what `verifier` says alone.
fn config(verifier: Arc<dyn ServerCertVerifier>) -> Result<rustls::ClientConfig, rustls::Error> {
	let provider = Arc::new(rustls::crypto::ring::default_provider());
	let mut cfg = rustls::ClientConfig::builder_with_provider(provider)
		.with_safe_default_protocol_versions()?
		.dangerous()
		.with_custom_certificate_verifier(verifier)
		.with_no_client_auth();
	// No name sent: a service with a certificate from files for one name gives it only to a client
	// that asks for that name, and this client pins the service's own.
	cfg.enable_sni = false;
	cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
	Ok(cfg)
}

/// The header every request carries: this client's kind and version.
pub const CLIENT: &str = concat!("tui/", env!("CARGO_PKG_VERSION"));

/// An HTTP client that talks only to the computer whose certificate is `verifier`'s.
pub fn http(verifier: Arc<dyn ServerCertVerifier>) -> anyhow::Result<reqwest::Client> {
	let mut headers = reqwest::header::HeaderMap::new();
	headers.insert("Elamon-Client", reqwest::header::HeaderValue::from_static(CLIENT));
	Ok(reqwest::Client::builder()
		.tls_backend_preconfigured(config(verifier)?)
		.https_only(true)
		.no_proxy()
		.redirect(reqwest::redirect::Policy::none())
		// The service closes a connection idle for 15 s: never reuse one that old.
		.pool_idle_timeout(Duration::from_secs(10))
		.connect_timeout(Duration::from_secs(10))
		.user_agent(concat!("elamon-tui/", env!("CARGO_PKG_VERSION")))
		.default_headers(headers)
		.build()?)
}

/// Whether `err` (or what caused it) is a certificate this client refused.
pub fn is_certificate_error(err: &(dyn std::error::Error + 'static)) -> bool {
	let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(err);
	while let Some(e) = cur {
		if let Some(rustls::Error::InvalidCertificate(_)) = e.downcast_ref::<rustls::Error>() {
			return true;
		}
		if let Some(io) = e.downcast_ref::<std::io::Error>()
			&& let Some(inner) = io.get_ref()
			&& let Some(rustls::Error::InvalidCertificate(_)) = inner.downcast_ref::<rustls::Error>()
		{
			return true;
		}
		// An io::Error's `source` is its inner error's source, skipping the inner error itself
		// (where the TLS stack puts rustls's): its words say it then.
		if e.to_string().contains("invalid peer certificate") {
			return true;
		}
		cur = e.source();
	}
	false
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn fingerprints_as_people_compare_them() {
		let fp = "1f0e8d2c3b4a59687766554433221100ffeeddccbbaa99887766554433221100";
		assert!(is_fingerprint(fp));
		assert!(!is_fingerprint(&fp[1..]));
		assert_eq!(printed(fp), "1F0E 8D2C 3B4A 5968 7766 5544 3322 1100");
		assert!(colons(fp).starts_with("1F:0E:8D:"));
		assert_eq!(
			fingerprint(b"abc"),
			"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
		);
	}

	#[test]
	fn pinned_takes_its_certificate_alone() {
		let cert = CertificateDer::from(b"a certificate".to_vec());
		let other = CertificateDer::from(b"another".to_vec());
		let p = Pinned::new(&fingerprint(cert.as_ref()).to_uppercase());
		let name = ServerName::try_from("desk.example.net").expect("name");
		assert!(p.verify_server_cert(&cert, &[], &name, &[], UnixTime::now()).is_ok());
		assert!(p.verify_server_cert(&other, &[], &name, &[], UnixTime::now()).is_err());
		let r = Recorder::new();
		assert!(r.verify_server_cert(&cert, &[], &name, &[], UnixTime::now()).is_err());
		assert_eq!(r.seen(), Some(fingerprint(cert.as_ref())));
	}
}

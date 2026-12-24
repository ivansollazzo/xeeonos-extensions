//! HTTPS as LocalSend does it: every device has a self-signed certificate,
//! and its fingerprint (SHA-256 of the certificate) is its identity. A client
//! accepts any certificate during the handshake and then compares the
//! fingerprint where it knows one. The server asks the sender for its
//! certificate too (optional, as LocalSend does): that proves the sender's
//! fingerprint, which is what a trusted device is known by.

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, ring};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    ClientConfig, DigitallySignedStruct, DistinguishedName, ServerConfig, SignatureScheme,
};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use sha2::{Digest, Sha256};
use std::io;
use std::path::Path;
use std::sync::Arc;

pub struct Identity {
    pub cert: CertificateDer<'static>,
    pub key_pem: String,
    pub fingerprint: String,
}

pub fn fingerprint(der: &[u8]) -> String {
    hex(&Sha256::digest(der))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

// ring keeps the build free of cmake and nasm; LocalSend peers use classic
// key exchange anyway, so the missing post-quantum groups change nothing.
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(ring::default_provider())
}

/// The certificate and key in `dir` (cert.pem, key.pem), made the first time.
pub fn identity(dir: &Path) -> io::Result<Identity> {
    let cert_path = dir.join("cert.pem");
    let key_path = dir.join("key.pem");
    if !cert_path.exists() || !key_path.exists() {
        let key = rcgen::KeyPair::generate().map_err(io::Error::other)?;
        let mut params =
            rcgen::CertificateParams::new(Vec::<String>::new()).map_err(io::Error::other)?;
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "xshare");
        params.not_before = rcgen::date_time_ymd(2024, 1, 1);
        params.not_after = rcgen::date_time_ymd(2124, 1, 1);
        let cert = params.self_signed(&key).map_err(io::Error::other)?;
        let tmp = dir.join("key.pem.new");
        write_private(&tmp, key.serialize_pem().as_bytes())?;
        std::fs::rename(&tmp, &key_path)?;
        std::fs::write(&cert_path, cert.pem())?;
    }
    let cert_pem = std::fs::read_to_string(&cert_path)?;
    let key_pem = std::fs::read_to_string(&key_path)?;
    let cert = pem_der(&cert_pem, "CERTIFICATE")?;
    Ok(Identity {
        fingerprint: fingerprint(&cert),
        cert: CertificateDer::from(cert),
        key_pem,
    })
}

fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(data)
}

/// The DER bytes of the first PEM block with this label.
fn pem_der(pem: &str, label: &str) -> io::Result<Vec<u8>> {
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let start = pem
        .find(&begin)
        .ok_or_else(|| io::Error::other("no PEM block"))?
        + begin.len();
    let stop = pem[start..]
        .find(&end)
        .ok_or_else(|| io::Error::other("bad PEM block"))?
        + start;
    let b64: String = pem[start..stop]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    base64_decode(&b64).ok_or_else(|| io::Error::other("bad base64"))
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let bytes: Vec<u8> = s.bytes().filter(|c| *c != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= val(*c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

pub fn server_config(id: &Identity) -> io::Result<Arc<ServerConfig>> {
    let key_der = pem_der(&id.key_pem, "PRIVATE KEY")?;
    let key = PrivateKeyDer::Pkcs8(key_der.into());
    let config = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_client_cert_verifier(Arc::new(AnyClientCertificate(provider())))
        .with_single_cert(vec![id.cert.clone()], key)
        .map_err(io::Error::other)?;
    Ok(Arc::new(config))
}

/// Accepts the self-signed certificate of any LocalSend device; the
/// signatures of the handshake are still checked.
#[derive(Debug)]
struct AnyCertificate(Arc<CryptoProvider>);

impl ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Asks the sender for its certificate, without requiring one (browsers and
/// older LocalSend versions have none), and accepts any self-signed one:
/// the handshake proves the sender holds its key, so the SHA-256 of the
/// certificate is a fingerprint it cannot fake. The daemon compares it with
/// the trusted devices.
#[derive(Debug)]
struct AnyClientCertificate(Arc<CryptoProvider>);

impl ClientCertVerifier for AnyClientCertificate {
    fn offer_client_auth(&self) -> bool {
        true
    }
    fn client_auth_mandatory(&self) -> bool {
        false
    }
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// The client side, towards other devices. It presents this device's own
/// certificate: LocalSend (iPhone and newer versions elsewhere) asks the
/// sender for one and checks that its SHA-256 is the fingerprint the sender
/// announced; without it the connection is refused (CertificateRequired).
pub fn client_config(id: &Identity) -> io::Result<Arc<ClientConfig>> {
    let p = provider();
    let key_der = pem_der(&id.key_pem, "PRIVATE KEY")?;
    let key = PrivateKeyDer::Pkcs8(key_der.into());
    let config = ClientConfig::builder_with_provider(p.clone())
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyCertificate(p)))
        .with_client_auth_cert(vec![id.cert.clone()], key)
        .map_err(io::Error::other)?;
    Ok(Arc::new(config))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_known_values() {
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("aGVsbG8gd29ybGQ=").unwrap(), b"hello world");
        assert_eq!(base64_decode("YWJj").unwrap(), b"abc");
    }

    #[test]
    fn identity_is_made_once_and_kept() {
        let dir = std::env::temp_dir().join(format!("xshare-tls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = identity(&dir).unwrap();
        let b = identity(&dir).unwrap();
        assert_eq!(a.fingerprint, b.fingerprint);
        assert_eq!(a.fingerprint.len(), 64);
        server_config(&a).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A client with its certificate: the server sees that certificate,
    /// so its fingerprint is proven; a client without one still connects.
    #[test]
    fn the_server_sees_the_senders_certificate() {
        use rustls::{ClientConnection, ServerConnection};
        let base = std::env::temp_dir().join(format!("xshare-tls-peer-{}", std::process::id()));
        let (a, b) = (base.join("server"), base.join("client"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let server_id = identity(&a).unwrap();
        let client_id = identity(&b).unwrap();

        let handshake = |client: Arc<ClientConfig>| {
            let mut server = ServerConnection::new(server_config(&server_id).unwrap()).unwrap();
            let name = ServerName::try_from("xshare").unwrap();
            let mut client = ClientConnection::new(client, name).unwrap();
            for _ in 0..10 {
                let mut buf = Vec::new();
                client.write_tls(&mut buf).unwrap();
                server.read_tls(&mut &buf[..]).unwrap();
                server.process_new_packets().unwrap();
                let mut buf = Vec::new();
                server.write_tls(&mut buf).unwrap();
                client.read_tls(&mut &buf[..]).unwrap();
                client.process_new_packets().unwrap();
                if !client.is_handshaking() && !server.is_handshaking() {
                    break;
                }
            }
            assert!(!server.is_handshaking());
            server
                .peer_certificates()
                .and_then(|c| c.first())
                .map(|c| fingerprint(c))
        };
        assert_eq!(
            handshake(client_config(&client_id).unwrap()),
            Some(client_id.fingerprint.clone())
        );
        let p = provider();
        let anonymous = ClientConfig::builder_with_provider(p.clone())
            .with_safe_default_protocol_versions()
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyCertificate(p)))
            .with_no_client_auth();
        assert_eq!(handshake(Arc::new(anonymous)), None);
        std::fs::remove_dir_all(&base).unwrap();
    }
}

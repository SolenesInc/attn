use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms, aws_lc_rs};
pub use rustls::pki_types::PrivatePkcs8KeyDer;
use rustls::pki_types::{CertificateDer, ServerName, SubjectPublicKeyInfoDer, UnixTime};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::time_provider::TimeProvider;
use rustls::{
    ClientConfig, ClientConnection, CommonState, DigitallySignedStruct, Error, PeerMisbehaved,
    ServerConfig, ServerConnection, SignatureScheme,
};

mod frame;
mod transport;

pub use transport::{Command, Event, MAX_FRAME, Side, Transport, WINDOWS, Windows};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod simulation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyKind {
    MlDsa65,
    Ed25519,
}

impl KeyKind {
    const ALL: [KeyKind; 2] = [KeyKind::MlDsa65, KeyKind::Ed25519];

    fn scheme(self) -> SignatureScheme {
        match self {
            KeyKind::MlDsa65 => SignatureScheme::ML_DSA_65,
            KeyKind::Ed25519 => SignatureScheme::ED25519,
        }
    }
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(CryptoProvider {
        cipher_suites: aws_lc_rs::DEFAULT_CIPHER_SUITES.to_vec(),
        kx_groups: vec![aws_lc_rs::kx_group::X25519MLKEM768],
        ..aws_lc_rs::default_provider()
    })
}

pub fn answering(keys: &[PrivatePkcs8KeyDer<'_>]) -> Result<Arc<ServerConfig>, Error> {
    let provider = provider();
    let mut held = Vec::with_capacity(keys.len());
    for key in keys {
        let signing = provider
            .key_provider
            .load_private_key(key.clone_key().into())?;
        let kind = KeyKind::ALL
            .into_iter()
            .find(|kind| signing.choose_scheme(&[kind.scheme()]).is_some())
            .ok_or_else(|| Error::General("a bridge host key is ML-DSA-65 or Ed25519".into()))?;
        let spki = signing
            .public_key()
            .ok_or_else(|| Error::General("the bridge host key gives no public key".into()))?
            .to_vec();
        held.push((
            kind,
            Arc::new(CertifiedKey::new(vec![CertificateDer::from(spki)], signing)),
        ));
    }
    answering_with(provider, Arc::new(HostKeys(held)))
}

fn answering_with(
    provider: Arc<CryptoProvider>,
    keys: Arc<dyn ResolvesServerCert>,
) -> Result<Arc<ServerConfig>, Error> {
    let mut config = ServerConfig::builder_with_details(provider, Arc::new(FixedTime))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_cert_resolver(keys);
    config.send_tls13_tickets = 0;
    Ok(Arc::new(config))
}

pub fn dialing(order: &[KeyKind]) -> Result<Arc<ClientConfig>, Error> {
    dialing_with(provider(), order).map(Arc::new)
}

fn dialing_with(provider: Arc<CryptoProvider>, order: &[KeyKind]) -> Result<ClientConfig, Error> {
    let verifier = ProofOfKey {
        order: order.iter().map(|kind| kind.scheme()).collect(),
        algorithms: provider.signature_verification_algorithms,
    };
    let mut config = ClientConfig::builder_with_details(provider, Arc::new(FixedTime))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    config.enable_sni = false;
    config.resumption = rustls::client::Resumption::disabled();
    Ok(config)
}

pub fn dial(config: Arc<ClientConfig>) -> Result<ClientConnection, Error> {
    ClientConnection::new(
        config,
        ServerName::try_from("attn-bridge").expect("a valid name"),
    )
}

pub fn answer(config: Arc<ServerConfig>) -> Result<ServerConnection, Error> {
    ServerConnection::new(config)
}

pub fn peer_key(connection: &CommonState) -> Option<&[u8]> {
    connection
        .peer_certificates()?
        .first()
        .map(|key| key.as_ref())
}

#[derive(Debug)]
struct FixedTime;

impl TimeProvider for FixedTime {
    fn current_time(&self) -> Option<UnixTime> {
        Some(UnixTime::since_unix_epoch(std::time::Duration::ZERO))
    }
}

#[derive(Debug)]
struct HostKeys(Vec<(KeyKind, Arc<CertifiedKey>)>);

impl ResolvesServerCert for HostKeys {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        hello.signature_schemes().iter().find_map(|&scheme| {
            self.0
                .iter()
                .find(|(kind, _)| kind.scheme() == scheme)
                .map(|(_, key)| key.clone())
        })
    }

    fn only_raw_public_keys(&self) -> bool {
        true
    }
}

#[derive(Debug)]
struct ProofOfKey {
    order: Vec<SignatureScheme>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for ProofOfKey {
    fn verify_server_cert(
        &self,
        _key: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _key: &CertificateDer<'_>,
        _signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(PeerMisbehaved::SignedHandshakeWithUnadvertisedSigScheme.into())
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        if !self.order.contains(&signature.scheme) {
            return Err(PeerMisbehaved::SignedHandshakeWithUnadvertisedSigScheme.into());
        }
        rustls::crypto::verify_tls13_signature_with_raw_key(
            message,
            &SubjectPublicKeyInfoDer::from(key.as_ref()),
            signature,
            &self.algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.order.clone()
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

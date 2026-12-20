use std::io::{Read, Write};

use rustls::pki_types::pem::PemObject;
use rustls::{CertificateError, NamedGroup, ProtocolVersion};

use super::*;

const MLDSA65: &[u8] = include_bytes!("../testdata/mldsa65-hostkeys.pem");
const OTHER_MLDSA65: &[u8] = include_bytes!("../testdata/other-mldsa65-hostkeys.pem");
const ED25519: &[u8] = include_bytes!("../testdata/ed25519.pem");

fn key(pem: &[u8]) -> PrivatePkcs8KeyDer<'static> {
    PrivatePkcs8KeyDer::from_pem_slice(pem).expect("a PKCS#8 PEM")
}

fn public_key(pem: &[u8]) -> Vec<u8> {
    provider()
        .key_provider
        .load_private_key(key(pem).into())
        .expect("a key aws-lc-rs loads")
        .public_key()
        .expect("a public key")
        .to_vec()
}

fn move_bytes(
    from: &mut impl std::ops::DerefMut<Target = rustls::ConnectionCommon<impl rustls::SideData>>,
    to: &mut impl std::ops::DerefMut<Target = rustls::ConnectionCommon<impl rustls::SideData>>,
) -> Result<usize, Error> {
    let mut wire = Vec::new();
    while from.wants_write() {
        from.write_tls(&mut wire).expect("writes to memory");
    }
    let mut rest = &wire[..];
    while !rest.is_empty() {
        to.read_tls(&mut rest).expect("reads from memory");
        to.process_new_packets()?;
    }
    Ok(wire.len())
}

fn handshake(client: &mut ClientConnection, server: &mut ServerConnection) -> Result<(), Error> {
    while client.is_handshaking() || server.is_handshaking() {
        let moved = move_bytes(client, server)? + move_bytes(server, client)?;
        assert!(moved > 0, "the handshake stalled");
    }
    Ok(())
}

fn connect(held: &[&[u8]], order: &[KeyKind]) -> (ClientConnection, ServerConnection) {
    let keys: Vec<_> = held.iter().map(|pem| key(pem)).collect();
    let mut client = dial(dialing(order).unwrap()).unwrap();
    let mut server = answer(answering(&keys).unwrap()).unwrap();
    handshake(&mut client, &mut server).expect("the handshake completes");
    (client, server)
}

fn assert_bridge_shape(client: &ClientConnection, server: &ServerConnection) {
    for side in [&**client as &CommonState, &**server] {
        assert_eq!(side.protocol_version(), Some(ProtocolVersion::TLSv1_3));
        assert_eq!(
            side.negotiated_key_exchange_group()
                .map(|group| group.name()),
            Some(NamedGroup::X25519MLKEM768)
        );
    }
}

fn assert_data_crosses(client: &mut ClientConnection, server: &mut ServerConnection) {
    client.writer().write_all(b"from the home").unwrap();
    move_bytes(client, server).unwrap();
    let mut got = [0; 13];
    server.reader().read_exact(&mut got).unwrap();
    assert_eq!(&got, b"from the home");
}

#[test]
fn an_ml_dsa_65_key_that_go_wrote_proves_itself() {
    let (mut client, mut server) = connect(&[MLDSA65], &[KeyKind::MlDsa65, KeyKind::Ed25519]);
    assert_bridge_shape(&client, &server);
    assert_eq!(peer_key(&client), Some(&public_key(MLDSA65)[..]));
    assert_data_crosses(&mut client, &mut server);
}

#[test]
fn an_ed25519_key_proves_itself() {
    let (mut client, mut server) = connect(&[ED25519], &[KeyKind::Ed25519, KeyKind::MlDsa65]);
    assert_bridge_shape(&client, &server);
    assert_eq!(peer_key(&client), Some(&public_key(ED25519)[..]));
    assert_data_crosses(&mut client, &mut server);
}

#[test]
fn the_answering_side_shows_the_key_the_dialing_side_asks_for_first() {
    for (order, shown) in [
        ([KeyKind::MlDsa65, KeyKind::Ed25519], MLDSA65),
        ([KeyKind::Ed25519, KeyKind::MlDsa65], ED25519),
    ] {
        let (client, _) = connect(&[MLDSA65, ED25519], &order);
        assert_eq!(
            peer_key(&client),
            Some(&public_key(shown)[..]),
            "asked for {order:?}"
        );
    }
}

fn shown_with(shown: &[u8], signed_by: &[u8]) -> HostKeys {
    let signing = provider()
        .key_provider
        .load_private_key(key(signed_by).into())
        .unwrap();
    let shown = CertificateDer::from(public_key(shown));
    HostKeys(vec![(
        KeyKind::MlDsa65,
        Arc::new(CertifiedKey::new(vec![shown], signing)),
    )])
}

#[test]
fn a_peer_outside_the_bridge_shape_is_refused() {
    let x25519_only = Arc::new(CryptoProvider {
        kx_groups: vec![aws_lc_rs::kx_group::X25519],
        ..(*provider()).clone()
    });
    let verifier = ProofOfKey {
        order: vec![SignatureScheme::ML_DSA_65],
        algorithms: x25519_only.signature_verification_algorithms,
    };
    let x25519_dialing = ClientConfig::builder_with_provider(x25519_only.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    let cases = [
        (
            "a dialing side offering only X25519",
            dial(Arc::new(x25519_dialing)).unwrap(),
            answer(answering(&[key(MLDSA65)]).unwrap()).unwrap(),
        ),
        (
            "an answering side offering only X25519",
            dial(dialing(&[KeyKind::MlDsa65]).unwrap()).unwrap(),
            answer(
                answering_with(x25519_only.clone(), Arc::new(shown_with(MLDSA65, MLDSA65)))
                    .unwrap(),
            )
            .unwrap(),
        ),
    ];
    for (peer, mut client, mut server) in cases {
        assert!(
            handshake(&mut client, &mut server).is_err(),
            "{peer} completed a handshake"
        );
        assert_eq!(peer_key(&client), None, "{peer}");
    }
}

#[test]
fn a_proof_made_with_another_key_is_refused() {
    let impostor = shown_with(MLDSA65, OTHER_MLDSA65);
    let mut client = dial(dialing(&[KeyKind::MlDsa65]).unwrap()).unwrap();
    let mut server = answer(answering_with(provider(), Arc::new(impostor)).unwrap()).unwrap();
    let refused =
        handshake(&mut client, &mut server).expect_err("the dialing side refuses the proof");
    assert_eq!(
        refused,
        Error::InvalidCertificate(CertificateError::BadSignature)
    );
    assert!(client.is_handshaking());
}

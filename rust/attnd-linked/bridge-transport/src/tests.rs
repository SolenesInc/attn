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

fn shuttle(from: &mut Transport, to: &mut Transport) -> usize {
    let mut buf = vec![0; 1 << 16];
    let n = from.wire(&mut buf);
    to.receive(&buf[..n]);
    n
}

fn events(transport: &mut Transport) -> Vec<Event> {
    std::iter::from_fn(|| transport.take_event()).collect()
}

fn transports() -> (Transport, Transport) {
    let dialing = Transport::dialing(dialing(&[KeyKind::MlDsa65]).unwrap(), WINDOWS).unwrap();
    let answering = Transport::answering(answering(&[key(MLDSA65)]).unwrap(), WINDOWS).unwrap();
    (dialing, answering)
}

fn until_the_key_is_shown(dialing: &mut Transport, answering: &mut Transport) -> Vec<u8> {
    loop {
        let moved = shuttle(dialing, answering) + shuttle(answering, dialing);
        if let Some(Event::PeerKey(key)) = dialing.take_event() {
            return key;
        }
        assert!(moved > 0, "the handshake stalled");
    }
}

#[test]
fn no_channel_byte_leaves_before_the_key_is_admitted() {
    let (mut dialing, mut answering) = transports();
    assert_eq!(
        until_the_key_is_shown(&mut dialing, &mut answering),
        public_key(MLDSA65)
    );
    assert!(!dialing.wants_wire());
    assert_eq!(
        shuttle(&mut dialing, &mut answering),
        0,
        "the dialing side sent its finish before the key was admitted"
    );

    dialing.apply(Command::Open {
        id: 0,
        kind: "attn-control".into(),
        header: b"hello".to_vec(),
    });
    assert!(
        matches!(&events(&mut dialing)[..], [Event::Failed(why)] if why.contains("before the peer's key was admitted"))
    );
    while shuttle(&mut dialing, &mut answering) + shuttle(&mut answering, &mut dialing) > 0 {}
    assert_eq!(events(&mut answering), vec![]);

    let (mut dialing, mut answering) = transports();
    until_the_key_is_shown(&mut dialing, &mut answering);
    dialing.apply(Command::Admit);
    dialing.apply(Command::Open {
        id: 0,
        kind: "attn-control".into(),
        header: b"hello".to_vec(),
    });
    dialing.apply(Command::Write {
        id: 0,
        data: b"the home's hello".to_vec(),
    });
    assert!(shuttle(&mut dialing, &mut answering) > 0);
    assert_eq!(
        events(&mut answering),
        vec![
            Event::Opened {
                id: 0,
                kind: "attn-control".into(),
                header: b"hello".to_vec()
            },
            Event::Data {
                id: 0,
                data: b"the home's hello".to_vec()
            },
        ]
    );
}

fn connected() -> (Transport, Transport) {
    let (mut dialing, mut answering) = transports();
    until_the_key_is_shown(&mut dialing, &mut answering);
    dialing.apply(Command::Admit);
    dialing.apply(Command::Open {
        id: 0,
        kind: "k".into(),
        header: vec![],
    });
    shuttle(&mut dialing, &mut answering);
    answering.apply(Command::Accept { id: 0 });
    shuttle(&mut answering, &mut dialing);
    assert!(
        events(&mut answering)
            .iter()
            .all(|event| !matches!(event, Event::Failed(_)))
    );
    assert_eq!(events(&mut dialing), vec![Event::Accepted { id: 0 }]);
    (dialing, answering)
}

fn raw_frame(tag: u8, id: u64, body: &[u8]) -> Vec<u8> {
    let mut out = ((body.len() + 9) as u32).to_le_bytes().to_vec();
    out.push(tag);
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(body);
    out
}

fn with_len(bytes: &[u8]) -> Vec<u8> {
    let mut out = (bytes.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(bytes);
    out
}

#[test]
fn garbage_frames_end_the_connection_without_a_panic() {
    let overrun = with_len(&vec![0; (WINDOWS.window + 1) as usize]);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "a frame longer than a frame may be",
            (MAX_FRAME as u32 + 1).to_le_bytes().to_vec(),
        ),
        ("an unknown kind", raw_frame(99, 0, &[])),
        ("a body cut short", raw_frame(4, 0, &[200, 0, 0, 0, 1])),
        ("bytes after the frame", raw_frame(2, 0, &[0])),
        ("a frame too short for its id", vec![3, 0, 0, 0, 2, 0, 0]),
        (
            "data for a channel that never opened",
            raw_frame(4, 6, &with_len(b"x")),
        ),
        ("data past the window", raw_frame(4, 0, &overrun)),
        (
            "an open out of turn",
            raw_frame(1, 4, &[with_len(b"k"), with_len(b"")].concat()),
        ),
        (
            "a kind that is not UTF-8",
            raw_frame(1, 0, &[with_len(&[0xff]), with_len(b"")].concat()),
        ),
        ("a flag that is neither", raw_frame(9, 0, &[7])),
        ("an accept of the peer's own open", raw_frame(2, 0, &[])),
        (
            "a window opened past its size",
            raw_frame(5, 0, &1u32.to_le_bytes()),
        ),
    ];
    for (what, garbage) in cases {
        let (mut dialing, mut answering) = connected();
        dialing.send_plaintext(&garbage);
        shuttle(&mut dialing, &mut answering);
        let seen = events(&mut answering);
        assert!(
            matches!(seen.last(), Some(Event::Failed(_))),
            "{what}: {seen:?}"
        );
    }

    let mut seed = 1u64;
    for _ in 0..2000 {
        let (mut dialing, mut answerer) = connected();
        let mut garbage = Vec::new();
        for _ in 0..(seed % 64) {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            garbage.push(seed as u8);
        }
        if seed.is_multiple_of(2) {
            garbage.splice(0..0, raw_frame((seed % 10) as u8, seed % 4, &[]));
        }
        dialing.send_plaintext(&garbage);
        shuttle(&mut dialing, &mut answerer);
        events(&mut answerer);

        let mut transport =
            Transport::answering(answering(&[key(MLDSA65)]).unwrap(), WINDOWS).unwrap();
        transport.receive(&garbage);
        let mut buf = vec![0; 1 << 16];
        transport.wire(&mut buf);
    }
}

#[test]
fn traffic_keys_are_refreshed_unasked_when_a_key_reaches_its_limit() {
    let base = rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_256_GCM_SHA384;
    let rustls::SupportedCipherSuite::Tls13(suite) = base;
    let limited: &'static rustls::Tls13CipherSuite =
        Box::leak(Box::new(rustls::Tls13CipherSuite {
            common: rustls::crypto::CipherSuiteCommon {
                suite: suite.common.suite,
                hash_provider: suite.common.hash_provider,
                confidentiality_limit: 16,
            },
            hkdf_provider: suite.hkdf_provider,
            aead_alg: suite.aead_alg,
            quic: suite.quic,
        }));
    let provider = Arc::new(CryptoProvider {
        cipher_suites: vec![rustls::SupportedCipherSuite::Tls13(limited)],
        ..(*provider()).clone()
    });
    let mut config = dialing_with(provider, &[KeyKind::MlDsa65]).unwrap();
    config.enable_secret_extraction = true;
    let mut dialing = Transport::dialing(Arc::new(config), WINDOWS).unwrap();
    let mut answering = Transport::answering(answering(&[key(MLDSA65)]).unwrap(), WINDOWS).unwrap();
    until_the_key_is_shown(&mut dialing, &mut answering);
    dialing.apply(Command::Admit);
    dialing.apply(Command::Open {
        id: 0,
        kind: "k".into(),
        header: vec![],
    });
    let mut sent = Vec::new();
    for record in 0..100u32 {
        let data = record.to_le_bytes().repeat(8);
        sent.extend_from_slice(&data);
        dialing.apply(Command::Write { id: 0, data });
        shuttle(&mut dialing, &mut answering);
        shuttle(&mut answering, &mut dialing);
    }
    let received: Vec<u8> = events(&mut answering)
        .into_iter()
        .filter_map(|event| match event {
            Event::Data { data, .. } => Some(data),
            Event::Failed(why) => panic!("{why}"),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(received, sent);
    let secrets = dialing.into_tls().dangerous_extract_secrets().unwrap();
    assert!(
        secrets.tx.0 < 16,
        "100 records went out under one key: sequence {}",
        secrets.tx.0
    );
}

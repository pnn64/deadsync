use super::*;

const X: Share<'static> = Share {
    group: X25519,
    key: &[8; 32],
};
const VERSION: &[u8] = &[0, 43, 0, 2, 3, 4];
const SHARE: &[u8] = &[
    0, 51, 0, 36, 0, 29, 0, 32, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

fn offer() -> ClientHello<'static> {
    static ALPN: std::sync::LazyLock<Protocols> =
        std::sync::LazyLock::new(|| Protocols::new(&[b"h2", b"http/1.1"]).unwrap());
    ClientHello {
        suites: &Suites::DEFAULT,
        random: &[7; 32],
        session: &[42; 32],
        seed: 1234,
        dns: Some("example.test"),
        alpn: &ALPN,
        shares: &[X],
        resume: Resume::Fresh,
        retry: None,
    }
}

fn server(suite: u16, extensions: &[&[u8]]) -> Vec<u8> {
    let mut m = vec![2, 0, 0, 0, 3, 3];
    m.extend([0; 32]);
    m.push(32);
    m.extend([42; 32]);
    m.extend(suite.to_be_bytes());
    m.push(0);
    let ext = extensions.concat();
    m.extend((ext.len() as u16).to_be_bytes());
    m.extend(ext);
    let n = (m.len() - 4) as u16;
    m[2..4].copy_from_slice(&n.to_be_bytes());
    m
}

#[test]
fn suite_subsets_match_the_encoded_offer() {
    let ids = [TLS13.as_slice(), TLS12.as_slice()].concat();
    for mask in 1..1usize << ids.len() {
        let suites: Vec<_> = ids
            .iter()
            .enumerate()
            .filter_map(|(i, &s)| (mask & (1 << i) != 0).then_some(s))
            .collect();
        let list = Suites::new(&suites).unwrap();
        assert_eq!(list.tls12, suites.iter().any(|id| TLS12.contains(id)));
        assert_eq!(list.tls13, suites.iter().any(|id| TLS13.contains(id)));
        for &id in &ids {
            assert_eq!(list.contains(id), suites.contains(&id));
        }
        assert!(!list.contains(255));
        let mut expected = suites;
        if list.tls12 {
            expected.push(255);
        }
        let mut bytes = [0; 2048];
        let msg = ClientHello {
            suites: &list,
            ..offer()
        }
        .encode(&mut bytes)
        .unwrap();
        let pos = 39 + usize::from(msg[38]);
        assert_eq!(
            &msg[pos..pos + 2],
            ((expected.len() * 2) as u16).to_be_bytes()
        );
        assert_eq!(
            &msg[pos + 2..pos + 2 + expected.len() * 2],
            expected
                .into_iter()
                .flat_map(u16::to_be_bytes)
                .collect::<Vec<_>>()
        );
    }
    assert_eq!(Suites::new(&ids).unwrap().wire, Suites::DEFAULT.wire);
}

#[test]
fn tls12_only_accepts_a_dual_version_peers_downgrade_marker() {
    let list = Suites::new(&[0xc02b]).unwrap();
    let mut reply = server(0xc02b, &[]);
    reply[30..38].copy_from_slice(b"DOWNGRD\x01");
    assert_eq!(offer().server(&reply), Err(Error::Downgrade));
    let c = ClientHello {
        suites: &list,
        session: &[],
        ..offer()
    };
    assert!(matches!(
        c.server(&reply),
        Ok(Reply::Tls12 { suite: 0xc02b, .. })
    ));
    assert_eq!(
        c.server(&server(0x1301, &[VERSION, SHARE])),
        Err(Error::DisabledVersion)
    );
}

#[test]
fn encode_boundaries() {
    let mut out = [0u8; 2048];
    let mut c = offer();
    let n = c.encode(&mut out).unwrap().len();
    for size in 0..n {
        assert_eq!(c.encode(&mut out[..size]), Err(Error::ShortBuffer));
    }
    let mut second = [0; 2048];
    assert_eq!(
        c.encode(&mut out[..n]).unwrap(),
        c.encode(&mut second).unwrap()
    );
    c.shares = &[X, X];
    assert_eq!(c.encode(&mut out), Err(Error::Group));
    c.shares = &[X];
    assert!(matches!(Protocols::new(&[&[1; 256]]), Err(Error::Length)));
    let none = Protocols::default();
    c.alpn = &none;
    c.resume = Resume::Tls12(&[1; 65535]);
    assert_eq!(c.encode(&mut vec![0; 70000]), Err(Error::Length));
}

#[test]
fn resumption_binder_is_last_and_covers_final_lengths() {
    let mut c = offer();
    let mut out = [0; 2048];
    assert_eq!(c.encode_resuming(&mut out, |_| [0; 32]), Err(Error::Psk));
    c.resume = Resume::Tls13 {
        ticket: b"ticket",
        age: 0xabcdef98,
        suite: 0x1302,
        binder: &[0; 48],
    };
    assert_eq!(c.encode_resuming(&mut out, |_| [0; 32]), Err(Error::Psk));
    let msg = c
        .encode_resuming(&mut out, |prefix| {
            assert_eq!(
                prefix.len() + 51,
                4 + u16::from_be_bytes([prefix[2], prefix[3]]) as usize
            );
            assert!(prefix.ends_with(b"ticket\xab\xcd\xef\x98"));
            [8; 48]
        })
        .unwrap();
    assert_eq!(&msg[msg.len() - 51..msg.len() - 48], &[0, 49, 48]);
    assert!(msg.ends_with(&[8; 48]));
    let psk = &[0, 41, 0, 2, 0, 0];
    assert_eq!(
        c.server(&server(0x1301, &[VERSION, SHARE, psk])),
        Err(Error::IncompatiblePsk)
    );
    assert!(matches!(
        c.server(&server(0x1302, &[VERSION, SHARE, psk])),
        Ok(Reply::Tls13 { resumed: true, .. })
    ));
}

#[test]
fn ticket_selection_uses_the_current_offer_and_hash() {
    let zero = &[0, 41, 0, 2, 0, 0][..];
    let one = &[0, 41, 0, 2, 0, 1][..];
    let mut c = offer();
    let selected = server(0x1303, &[VERSION, SHARE, zero]);
    for resume in [Resume::Fresh, Resume::Tls12(b"ticket")] {
        c.resume = resume;
        assert_eq!(c.server(&selected), Err(Error::UnsolicitedPsk));
        assert_eq!(
            c.server(&server(0x1303, &[VERSION, one, zero])),
            Err(Error::DuplicateExtension(41))
        );
    }

    c.resume = Resume::Tls13 {
        ticket: b"ticket",
        age: 0,
        suite: 0x1301,
        binder: &[0; 32],
    };
    // AES-128-GCM and ChaCha20-Poly1305 both use SHA-256.
    assert!(matches!(
        c.server(&selected),
        Ok(Reply::Tls13 { resumed: true, .. })
    ));
    assert_eq!(
        c.server(&server(0x1303, &[VERSION, one, SHARE])),
        Err(Error::InvalidPskIndex)
    );
    assert_eq!(
        c.server(&server(0x1302, &[VERSION, one, SHARE])),
        Err(Error::IncompatiblePsk)
    );
    assert_eq!(
        c.server(&server(0x1303, &[VERSION, one])),
        Err(Error::KeyShare(KeyShareError::MissingShare))
    );
    c.retry = Some(Retry {
        suite: 0x1302,
        group: Some(X25519),
        cookie: None,
    });
    assert_eq!(
        c.server(&server(0x1302, &[VERSION, SHARE, zero])),
        Err(Error::UnsolicitedPsk)
    );
    assert!(matches!(
        c.server(&server(0x1302, &[VERSION, SHARE])),
        Ok(Reply::Tls13 { resumed: false, .. })
    ));
}

#[test]
fn check_framing_and_negotiated_fields() {
    let c = offer();
    let mut m = server(0x1301, &[SHARE, VERSION]);
    assert!(matches!(
        c.server(&m),
        Ok(Reply::Tls13 { resumed: false, .. })
    ));
    for i in 0..m.len() {
        assert!(c.server(&m[..i]).is_err());
    }
    m.push(1);
    assert_eq!(split_message(&m).unwrap().1, &[1]);
    assert_eq!(c.server(&m), Err(Error::Length));
    m.pop();
    for i in [0, 4, 5, 38, 71, 73, 74, 75, 78, 79, 80, 81, 82, 83] {
        m[i] ^= 128;
        assert!(c.server(&m).is_err(), "offset {i}");
        m[i] ^= 128;
    }
    for bad in [
        &[0, 41, 0, 2, 0, 0][..],
        &[0, 0, 0, 0],
        &[0xff, 0xff, 0, 0],
        SHARE,
        VERSION,
    ] {
        assert!(c.server(&server(0x1301, &[VERSION, SHARE, bad])).is_err());
    }
    assert_eq!(
        c.server(&server(0x1301, &[VERSION])),
        Err(Error::KeyShare(KeyShareError::MissingShare))
    );
    assert_eq!(
        c.server(&server(0x1301, &[SHARE])),
        Err(Error::SuiteVersionMismatch)
    );
}

#[test]
fn share_framing_precedes_group_selection() {
    let c = offer();
    let wrong = &[0, 51, 0, 5, 0, 24, 0, 1, 4][..];
    let truncated = &[0, 51, 0, 2, 0][..];
    let empty = &[0, 51, 0, 4, 0, 24, 0, 0][..];
    for (fields, expected) in [
        (vec![wrong], Error::KeyShare(KeyShareError::WrongGroup)),
        (vec![empty], Error::EmptyValue),
        (vec![wrong, SHARE], Error::DuplicateExtension(51)),
        (vec![wrong, truncated], Error::MessageTooShort),
    ] {
        let mut extensions = vec![VERSION];
        extensions.extend(fields);
        assert_eq!(c.server(&server(0x1301, &extensions)), Err(expected));
    }
}

#[test]
fn retry_replaces_the_original_share() {
    let mut c = offer();
    let mut msg = server(0x1301, &[VERSION, &[0, 51, 0, 2, 0, 23]]);
    msg[6..38].copy_from_slice(&deadlib_hash::Sha256::digest(b"HelloRetryRequest"));
    let Reply::Retry(retry) = c.server(&msg).unwrap() else {
        panic!()
    };
    c.retry = Some(retry);
    c.shares = &[Share {
        group: P256,
        key: &[4; 65],
    }];
    assert_eq!(
        c.server(&server(0x1301, &[VERSION, SHARE])),
        Err(Error::KeyShare(KeyShareError::WrongGroup))
    );
    // The parser borrows the key. Point validation happens during agreement.
    let next = server(0x1301, &[VERSION, &[0, 51, 0, 5, 0, 23, 0, 1, 4]]);
    assert!(matches!(
        c.server(&next),
        Ok(Reply::Tls13 {
            share: Share {
                group: P256,
                key: [4]
            },
            ..
        })
    ));
}

#[test]
fn retry_requires_a_cookie_or_a_new_group() {
    let c = offer();
    let retry = |fields: &[&[u8]]| {
        let mut msg = server(0x1301, fields);
        msg[6..38].copy_from_slice(&deadlib_hash::Sha256::digest(b"HelloRetryRequest"));
        msg
    };
    let cookie = &[0, 44, 0, 5, 0, 3, 0, 255, 0][..];
    let same = &[0, 51, 0, 2, 0, 29][..];
    let new = &[0, 51, 0, 2, 0, 23][..];
    let msg = retry(&[VERSION, new, cookie]);
    let Reply::Retry(hrr) = c.server(&msg).unwrap() else {
        panic!()
    };
    assert_eq!(hrr.group, Some(P256));
    let bytes = hrr.cookie.unwrap();
    assert_eq!(bytes, [0, 255, 0]);
    assert!(std::ptr::eq(bytes, &msg[msg.len() - 3..]));
    for fields in [[VERSION, same, cookie], [cookie, VERSION, same]] {
        let msg = retry(&fields);
        let Reply::Retry(hrr) = c.server(&msg).unwrap() else {
            panic!()
        };
        assert_eq!(hrr.group, Some(X25519));
        assert_eq!(hrr.cookie, Some(&[0, 255, 0][..]));
    }
    assert_eq!(
        c.server(&retry(&[VERSION, same])),
        Err(Error::Retry(RetryError::OfferedGroup))
    );
    assert_eq!(
        c.server(&retry(&[VERSION, cookie, cookie])),
        Err(Error::DuplicateExtension(44))
    );
    assert_eq!(
        c.server(&retry(&[VERSION, &[0, 44, 0, 2, 0, 0]])),
        Err(Error::EmptyValue)
    );
    assert_eq!(
        c.server(&retry(&[VERSION, &[0, 44, 0, 3, 0, 2, 1]])),
        Err(Error::MessageTooShort)
    );
}

#[test]
fn retry_validates_version_and_suite_before_the_selected_share() {
    let mut c = offer();
    c.retry = Some(Retry {
        suite: 0x1301,
        group: None,
        cookie: Some(&[1]),
    });
    for (suite, fields, expected) in [
        (0x1302, VERSION, Error::Retry(RetryError::ChangedSuite)),
        (0x1303, VERSION, Error::Retry(RetryError::ChangedSuite)),
        (0xc02f, VERSION, Error::SuiteVersionMismatch),
        (0xffff, VERSION, Error::Suite),
        (0x1301, &[0, 43, 0, 2, 3, 3], Error::LegacyVersionExtension),
        (0x1302, &[0, 43, 0, 1, 3], Error::MissingVersion),
    ] {
        assert_eq!(c.server(&server(suite, &[fields])), Err(expected));
    }
}

#[test]
fn retry_requires_a_change_and_locks_the_suite() {
    let mut c = offer();
    let retry = |ext: &[&[u8]]| {
        let mut msg = server(0x1301, ext);
        msg[6..38].copy_from_slice(&deadlib_hash::Sha256::digest(b"HelloRetryRequest"));
        msg
    };
    let same = &[0, 51, 0, 2, 0, 29];
    let other = &[0, 51, 0, 2, 0, 23];
    let empty = &[0, 44, 0, 2, 0, 0];
    let cookie = &[0, 44, 0, 4, 0, 2, 5, 6];
    for msg in [
        retry(&[VERSION]),
        retry(&[VERSION, same]),
        retry(&[VERSION, empty]),
        retry(&[other]),
    ] {
        assert!(c.server(&msg).is_err());
    }
    let mut wrong_id = retry(&[VERSION, cookie]);
    wrong_id[39] ^= 1;
    assert_eq!(
        c.server(&wrong_id),
        Err(Error::Retry(RetryError::WrongSession))
    );
    let msg = retry(&[VERSION, cookie]);
    let Reply::Retry(hrr) = c.server(&msg).unwrap() else {
        panic!()
    };
    assert_eq!(hrr.cookie, Some(&[5, 6][..]));
    c.retry = Some(hrr);
    let mut buf = [0; 2048];
    assert!(
        c.encode(&mut buf)
            .unwrap()
            .windows(cookie.len())
            .any(|x| x == cookie)
    );
    assert_eq!(c.server(&msg), Err(Error::Retry(RetryError::Unexpected)));
    assert_eq!(
        c.server(&server(0x1302, &[SHARE, VERSION])),
        Err(Error::Retry(RetryError::ChangedSuite))
    );
}

#[test]
fn server_hello_decodes_before_negotiating() {
    use Error::Server;
    use ServerError::*;
    let c = offer();
    let mut msg = server(0xc02f, &[VERSION]);
    assert_eq!(c.server(&msg), Err(Error::SuiteVersionMismatch));
    msg[73] = 1; // compression
    assert_eq!(c.server(&msg), Err(Error::Compression));
    msg[5] = 2; // unsupported legacy_version
    assert_eq!(c.server(&msg), Err(Error::Version));
    msg[75] += 1; // malformed extension framing wins over both
    assert_eq!(c.server(&msg), Err(Error::MessageTooShort));

    let mut msg = server(0x1302, &[]);
    msg[38] = 33;
    msg.truncate(39);
    msg[3] = 35;
    assert_eq!(c.server(&msg), Err(Error::LongSession));
    msg[38] = 32;
    assert_eq!(c.server(&msg), Err(Server(MissingSession)));
    let points = &[0, 11, 0, 2, 1, 1];
    assert_eq!(
        c.server(&server(0xc02f, &[points])),
        Err(Server(NoUncompressed))
    );
    assert_eq!(
        c.server(&server(0x1302, &[VERSION, &[0, 5, 0, 0]])),
        Err(Server(Cleartext))
    );
}

#[test]
fn server_hello_tracks_high_and_low_extension_ids() {
    let c = offer();
    let first = &[0, 64, 0, 0][..];
    let last = &[255, 255, 0, 0][..];
    for (field, kind) in [(first, 64), (last, 65535), (VERSION, 43)] {
        let msg = server(0x1301, &[VERSION, first, last, field]);
        assert_eq!(c.server(&msg), Err(Error::DuplicateExtension(kind)));
    }
    let truncated = &[255, 255, 0, 1];
    assert_eq!(
        c.server(&server(0x1301, &[VERSION, first, last, truncated])),
        Err(Error::MessageTooShort)
    );
}

#[test]
fn ticket_acknowledgement_depends_on_resumption_policy() {
    let mut c = offer();
    let mut msg = server(0xc02f, &[&[0, 35, 0, 0]]);
    msg[39] ^= 1; // The server assigns a new ID.
    assert!(matches!(c.server(&msg),Ok(Reply::Tls12 {extensions,..}) if extensions.ticket));
    c.resume = Resume::Disabled;
    assert_eq!(c.server(&msg), Err(Error::Server(ServerError::Unsolicited)));
    assert_eq!(c.server(&server(0xc02f, &[])), Err(Error::Session));
}

#[test]
fn tls12_session_and_downgrade() {
    let mut c = offer();
    let mut m = server(0xc02f, &[&[0, 23, 0, 0], &[0, 11, 0, 2, 1, 0]]);
    assert_eq!(c.server(&m), Err(Error::Session));
    c.resume = Resume::Tls12(&[]);
    let Reply::Tls12 { extensions, .. } = c.server(&m).unwrap() else {
        panic!()
    };
    assert!(extensions.extended_master_secret);
    m[30..38].copy_from_slice(b"DOWNGRD\x01");
    assert_eq!(c.server(&m), Err(Error::Downgrade));
}

#[test]
fn protocol_offsets_cover_the_whole_valid_offer() {
    let mut names = vec![&[1; 255][..]; 255];
    names.extend_from_slice(&[&[2; 250][..], &[0xff][..]]);
    let list = Protocols::new(&names).unwrap();
    assert_eq!(list.wire().len(), 65533);
    assert_eq!(list.get(list.select(&[1; 255])), Some(names[0]));
    let last = list.select(&[0xff]);
    assert_eq!(list.clone().get(last), Some(names[256]));
    assert_eq!(list.select(&[1; 254]), None);
    assert_eq!(list.get(None), None);
    assert_eq!(Protocols::default().get(last), None);
}

#[test]
fn encrypted_extensions_are_scoped_to_the_offer() {
    let mut c = offer();
    let msg = [8, 0, 0, 11, 0, 9, 0, 16, 0, 5, 0, 3, 2, b'h', b'2'];
    assert_eq!(
        c.alpn.get(c.encrypted(&msg).unwrap().alpn),
        Some(&b"h2"[..])
    );
    let only_http = Protocols::new(&[b"http/1.1"]).unwrap();
    c.alpn = &only_http;
    assert_eq!(c.encrypted(&msg), Err(Error::Protocol));
    for kind in [11, 23, 35, 41, 42, 43, 51, 99] {
        assert!(c.encrypted(&[8, 0, 0, 6, 0, 4, 0, kind, 0, 0]).is_err());
    }
    let none = Protocols::default();
    c.alpn = &none;
    assert_eq!(
        c.encrypted(&msg),
        Err(Error::Server(ServerError::UnsolicitedEncrypted))
    );
    c.resume = Resume::Tls12(&[]);
    let field = &msg[6..];
    assert_eq!(
        c.server(&server(0xc02f, &[field])),
        Err(Error::Alpn(AlpnError::UnsolicitedHello))
    );
    // Decode the complete extension list before checking the offer.
    assert_eq!(
        c.server(&server(0xc02f, &[field, field])),
        Err(Error::DuplicateExtension(16))
    );
    assert_eq!(
        c.encrypted(&[8, 0, 0, 9, 0, 7, 0, 16, 0, 3, 0, 1, 0]),
        Err(Error::EmptyValue)
    );
    c.dns = None;
    assert!(c.encrypted(&[8, 0, 0, 6, 0, 4, 0, 0, 0, 0]).is_err());
}

fn encrypted_message(fields: &[&[u8]]) -> Vec<u8> {
    let list = fields.concat();
    let mut msg = vec![
        8,
        0,
        0,
        u8::try_from(list.len() + 2).unwrap(),
        0,
        list.len() as u8,
    ];
    msg.extend(list);
    msg
}

#[test]
fn encrypted_extensions_check_framing_before_offer_and_placement() {
    use Error::Server;
    use ServerError::*;
    let c = offer();
    let forbidden = &[0, 43, 0, 2, 3, 4][..];
    let unknown = &[0xfe, 0xfe, 0, 0][..];
    let malformed = &[0, 5, 0, 1, 1][..];
    let bad_alpn = &[0, 16, 0, 4, 0, 2, 1, b'x'][..];
    for (fields, expected) in [
        (vec![forbidden], Server(DisallowedEncrypted)),
        (vec![forbidden, bad_alpn], Server(DisallowedEncrypted)),
        (vec![forbidden, unknown], Server(UnsolicitedEncrypted)),
        (vec![unknown, forbidden], Server(UnsolicitedEncrypted)),
        (vec![unknown, malformed], Server(TrailingEmpty)),
        (vec![unknown, unknown], Error::DuplicateExtension(0xfefe)),
    ] {
        assert_eq!(c.encrypted(&encrypted_message(&fields)), Err(expected));
    }
    assert_eq!(c.encrypted(&[8, 0, 0, 0]), Err(Error::MissingLength));
    assert_eq!(
        c.encrypted(&[8, 0, 0, 3, 0, 0, 1]),
        Err(Error::TrailingHandshake)
    );
}

#[test]
fn encrypted_extensions_use_the_last_client_hello() {
    use Error::Server;
    use ServerError::*;
    let mut c = offer();
    let ticket = encrypted_message(&[&[0, 35, 0, 0]]);
    let psk = encrypted_message(&[&[0, 41, 0, 2, 0, 0]]);
    assert_eq!(c.encrypted(&ticket), Err(Server(DisallowedEncrypted)));
    c.resume = Resume::Disabled;
    assert_eq!(c.encrypted(&ticket), Err(Server(UnsolicitedEncrypted)));
    c.resume = Resume::Tls13 {
        ticket: b"ticket",
        age: 0,
        suite: 0x1301,
        binder: &[0; 32],
    };
    let first = c.encrypted_offer();
    c.retry = Some(Retry {
        suite: 0x1302,
        group: None,
        cookie: Some(b"cookie"),
    });
    assert_eq!(first.read(c.alpn, &psk), Err(Server(DisallowedEncrypted)));
    assert_eq!(c.encrypted(&psk), Err(Server(UnsolicitedEncrypted)));
    assert_eq!(c.encrypted(&ticket), Err(Server(UnsolicitedEncrypted)));
}

#[test]
fn common_encrypted_layouts_match_general_decoding() {
    let sni = &[0, 0, 0, 0][..];
    let opaque = &[0, 10, 0, 0][..];
    let mut c = offer();
    for size in 1..=255 {
        // Binary names ending in four zeros must not be mistaken for SNI.
        let name = vec![0; size];
        let protocols = Protocols::new(&[&name]).unwrap();
        let mut alpn = vec![0, 16];
        alpn.extend(((size + 3) as u16).to_be_bytes());
        alpn.extend(((size + 1) as u16).to_be_bytes());
        alpn.push(size as u8);
        alpn.extend(&name);
        let c = ClientHello {
            alpn: &protocols,
            ..c
        };
        for fields in [vec![alpn.as_slice()], vec![sni, &alpn], vec![&alpn, sni]] {
            let build = |tail: &[u8]| {
                let mut m = vec![8, 0, 0, 0, 0, 0];
                m.extend(fields.concat());
                m.extend(tail);
                let n = m.len();
                m[2..4].copy_from_slice(&((n - 4) as u16).to_be_bytes());
                m[4..6].copy_from_slice(&((n - 6) as u16).to_be_bytes());
                m
            };
            let decoded = c.encrypted(&build(&[])).unwrap();
            assert_eq!(decoded.sni, fields.len() == 2);
            assert_eq!(protocols.get(decoded.alpn), Some(name.as_slice()));
            assert_eq!(c.encrypted(&build(opaque)).unwrap(), decoded);
        }
    }
    assert_eq!(
        c.encrypted(&encrypted_message(&[])).unwrap(),
        Default::default()
    );
    assert!(c.encrypted(&encrypted_message(&[sni])).unwrap().sni);
    assert_eq!(
        c.encrypted(&encrypted_message(&[sni, sni])),
        Err(Error::DuplicateExtension(0))
    );
    c.dns = None;
    assert_eq!(
        c.encrypted(&encrypted_message(&[sni])),
        Err(Error::Server(ServerError::UnsolicitedEncrypted))
    );
}

#[test]
fn encrypted_extensions_keep_valid_acknowledgements_and_alpn() {
    let c = offer();
    let msg = encrypted_message(&[
        &[0, 0, 0, 0],
        &[0, 5, 0, 0],
        &[0, 10, 0, 1, 7],
        &[0, 13, 0, 0],
        &[0, 45, 0, 0],
        &[0, 16, 0, 5, 0, 3, 2, b'h', b'2'],
    ]);
    let e = c.encrypted(&msg).unwrap();
    assert!(e.sni && e.status);
    assert_eq!(c.alpn.get(e.alpn), Some(&b"h2"[..]));
}

#[test]
fn retry_drops_ticket_with_incompatible_hash() {
    let mut c = offer();
    c.resume = Resume::Tls13 {
        ticket: b"opaque ticket",
        age: 0,
        suite: 0x1302,
        binder: &[0; 48],
    };
    c.retry = Some(Retry {
        suite: 0x1301,
        group: None,
        cookie: Some(b"cookie"),
    });
    let mut out = [0; 1024];
    let encoded = c
        .encode_resuming(&mut out, |_| -> [u8; 48] { panic!("unexpected binder") })
        .unwrap();
    assert!(!encoded.windows(13).any(|p| p == b"opaque ticket"));
    assert!(encoded.windows(6).any(|p| p == b"cookie"));
}

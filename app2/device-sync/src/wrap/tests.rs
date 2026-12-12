use crate::*;

const CATEGORIES: Categories = Categories {
    language: true,
    pins: true,
    smart_playlists: false,
};

fn devices() -> (Identity, Identity) {
    (
        Identity::from_seed([3; 16], &[1; 32]).unwrap(),
        Identity::from_seed([4; 16], &[2; 32]).unwrap(),
    )
}

fn paired<'a>(a: &'a Identity, b: &'a Identity) -> (Confirmed<'a>, Confirmed<'a>) {
    let (a, invitation) = Owner::invite(a, CATEGORIES).unwrap();
    let (b, reply) = Guest::join(
        b,
        invitation,
        Categories {
            pins: false,
            ..CATEGORIES
        },
    )
    .unwrap();
    let (a, response) = a.respond(reply).unwrap();
    let b = b.receive(response).unwrap();
    assert_eq!(a.display_code(), b.display_code());
    let (a, accept_a) = a.confirm_match().unwrap();
    let (b, accept_b) = b.confirm_match().unwrap();
    (a.receive(accept_b).unwrap(), b.receive(accept_a).unwrap())
}

#[test]
fn mutual_confirmation_binds_the_registry_and_encrypted_master() {
    let (a, b) = devices();
    let (owner, guest) = paired(&a, &b);
    let (source, packet) = owner.issue().unwrap();
    let installed = guest.open(packet).unwrap();
    assert_eq!(source.registry, installed.registry);
    assert_eq!(source.space_id, installed.space_id);
    assert_eq!(source.transcript_hash, installed.transcript_hash);
    assert!(source.master == installed.master);
    let (owner, guest) = paired(&a, &b);
    let (_, mut packet) = owner.issue().unwrap();
    packet.ciphertext[0] ^= 1;
    assert!(matches!(guest.open(packet), Err(Error::Invalid)));
    let (owner, guest) = paired(&a, &b);
    let (_, packet) = owner.issue().unwrap();
    let (_, other) = paired(&a, &b);
    assert!(matches!(other.open(packet), Err(Error::Invalid)));
    assert!(matches!(guest.issue(), Err(Error::Invalid)));
}

#[test]
fn invitation_rejects_wrong_code_scope_expiration_and_reflected_consent() {
    let (a, b) = devices();
    let (owner, mut invite) = Owner::invite(&a, CATEGORIES).unwrap();
    invite.code[0] ^= 1;
    let (_, reply) = Guest::join(&b, invite, CATEGORIES).unwrap();
    assert!(matches!(owner.respond(reply), Err(Error::Invalid)));
    let (_, invite) = Owner::invite(&a, CATEGORIES).unwrap();
    let extended = Categories {
        smart_playlists: true,
        ..CATEGORIES
    };
    assert!(matches!(
        Guest::join(&b, invite, extended),
        Err(Error::Invalid)
    ));
    let (mut owner, invite) = Owner::invite(&a, CATEGORIES).unwrap();
    let (_, reply) = Guest::join(&b, invite, CATEGORIES).unwrap();
    owner.0.deadline = Instant::now();
    assert!(matches!(owner.respond(reply), Err(Error::Expired)));
    let (owner, invite) = Owner::invite(&a, CATEGORIES).unwrap();
    let (_, reply) = Guest::join(&b, invite, CATEGORIES).unwrap();
    let (owner, _) = owner.respond(reply).unwrap();
    let (owner, accept) = owner.confirm_match().unwrap();
    assert!(matches!(owner.receive(accept), Err(Error::Invalid)));
}

fn hex<const N: usize>(value: &str) -> [u8; N] {
    assert_eq!(value.len(), 2 * N);
    std::array::from_fn(|i| u8::from_str_radix(&value[2 * i..2 * i + 2], 16).unwrap())
}

#[test]
fn sodium_and_sha256_interoperability_vector() {
    let (a, b) = devices();
    let offer = Offer {
        space: [5; 16],
        invite: [6; 16],
        owner: Peer {
            id: a.id,
            signing: a.signing.public_key().as_ref().try_into().unwrap(),
            ephemeral: hex("13be4feaeaf204c7fd3358fc9c00721881d174278128227ec674f37f7fe97b6d"),
        },
        categories: CATEGORIES,
    };
    let choice = Choice {
        invite: offer.invite,
        guest: Peer {
            id: b.id,
            signing: b.signing.public_key().as_ref().try_into().unwrap(),
            ephemeral: hex("31d4ab6aceec961137917037936e60716fac573afe94d9da84a8020448dfc112"),
        },
        nonce: [9; 32],
        categories: CATEGORIES,
    };
    let t = Transcript::new(offer, choice).unwrap();
    assert_eq!(
        t.hash,
        hex("6daeae4901f020898ad5aa36df76e0754ac6c36398629116465b6a7e357edb7c")
    );
    let proof: Key = t
        .proof(b"proof-B", &[10; 32])
        .finalize()
        .into_bytes()
        .into();
    assert_eq!(
        proof,
        hex("f245d7149b520731e2b787227aca1fe293d59667ab4a324244d90adff4d1bd2e")
    );
    let shared: Key = hex("9daa9cba496a70050526f6caf2a6a06efc5542b5cd7357c80695720dec8c3519");
    let keys = t.derive(&shared, &[10; 32]).unwrap();
    assert_eq!(keys.sas, hex("7b853830"));
    assert_eq!(
        *keys.wrap,
        hex("47182a988102beeaeba5b9b75571748555e09590eb102fa0c658ea7358b8049b")
    );
    let owner = Confirmed(Comparison {
        identity: &a,
        transcript: t,
        keys,
        role: Role::A,
        deadline: Instant::now() + LIFETIME,
    });
    let (source, packet) = owner.seal(Zeroizing::new([12; 32]), [11; 24]).unwrap();
    let hash: Key = Sha256::digest(source.registry).into();
    assert_eq!(
        hash,
        hex("d8f4353ea05aa5e222b4428c5bdde15d32f456adedbaa941dbf46c9ddf2e8b47")
    );
    assert_eq!(
        packet.ciphertext,
        hex(
            "78d5b4fcd3fa0182ab3b693298289666555332aeb86895784fff21c745f0129e0ee671c2de7c2a5734d75e7adb647794"
        )
    );
    assert_eq!(
        packet.signature,
        hex(
            "6c12a6b19b1266323ab6ed990d1b494492589b424c0ad66e47a7e0b3413771d8c5a9912daf2839cb961e97ea4e1c3ef4e3b09a13a73b93cc9b2dcf22624a970d"
        )
    );
}

#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use ring::{
    agreement::{EphemeralPrivateKey, UnparsedPublicKey, X25519, agree_ephemeral},
    rand::{SecureRandom, SystemRandom},
    signature::{self, Ed25519KeyPair, KeyPair},
};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

mod wrap;
pub use wrap::{InstalledKey, WrappedKey};

type Id = [u8; 16];
type Key = [u8; 32];
type Signature = [u8; 64];
type Secret = Zeroizing<Key>;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Expired,
    Random,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Categories {
    pub language: bool,
    pub pins: bool,
    pub smart_playlists: bool,
}

impl Categories {
    fn encoded(self) -> Vec<u8> {
        let mut fields: Vec<&[u8]> = Vec::new();
        if self.language {
            fields.push(b"interface_language");
        }
        if self.pins {
            fields.push(b"pinned_object");
        }
        if self.smart_playlists {
            fields.push(b"smart_playlist");
        }
        tuple(&fields)
    }

    fn permits(self, choice: Self) -> bool {
        (choice.language || choice.pins || choice.smart_playlists)
            && (!choice.language || self.language)
            && (!choice.pins || self.pins)
            && (!choice.smart_playlists || self.smart_playlists)
    }
}

fn tuple(fields: &[&[u8]]) -> Vec<u8> {
    let mut bytes = (fields.len() as u32).to_be_bytes().to_vec();
    for field in fields {
        bytes.extend_from_slice(&(field.len() as u32).to_be_bytes());
        bytes.extend_from_slice(field);
    }
    bytes
}

fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| Error::Random)?;
    Ok(bytes)
}

pub struct Identity {
    id: Id,
    signing: Ed25519KeyPair,
}

impl Identity {
    pub fn from_seed(id: Id, seed: &Key) -> Result<Self, Error> {
        let signing = Ed25519KeyPair::from_seed_unchecked(seed).map_err(|_| Error::Invalid)?;
        Ok(Self { id, signing })
    }

    fn sign(&self, message: &[u8]) -> Signature {
        self.signing.sign(message).as_ref().try_into().unwrap()
    }

    fn ephemeral(&self) -> Result<(Peer, EphemeralPrivateKey), Error> {
        let secret = EphemeralPrivateKey::generate(&X25519, &SystemRandom::new())
            .map_err(|_| Error::Random)?;
        let public = secret.compute_public_key().map_err(|_| Error::Random)?;
        Ok((
            Peer {
                id: self.id,
                signing: self.signing.public_key().as_ref().try_into().unwrap(),
                ephemeral: public.as_ref().try_into().unwrap(),
            },
            secret,
        ))
    }
}

#[derive(Clone, Copy)]
struct Peer {
    id: Id,
    signing: Key,
    ephemeral: Key,
}

impl Peer {
    fn check(&self, message: &[u8], signature: &Signature) -> Result<(), Error> {
        signature::UnparsedPublicKey::new(&signature::ED25519, self.signing)
            .verify(message, signature)
            .map_err(|_| Error::Invalid)
    }
}

#[derive(Clone, Copy)]
struct Offer {
    space: Id,
    invite: Id,
    owner: Peer,
    categories: Categories,
}

pub struct Invitation {
    offer: Offer,
    code: Secret,
}

#[derive(Clone, Copy)]
struct Choice {
    invite: Id,
    guest: Peer,
    nonce: Key,
    categories: Categories,
}

struct Transcript {
    offer: Offer,
    choice: Choice,
    hash: Key,
}

impl Transcript {
    fn new(offer: Offer, choice: Choice) -> Result<Self, Error> {
        let a = offer.owner;
        let b = choice.guest;
        if offer.invite != choice.invite
            || !offer.categories.permits(choice.categories)
            || a.id == b.id
            || a.signing == b.signing
            || a.ephemeral == b.ephemeral
        {
            return Err(Error::Invalid);
        }
        let invitation = tuple(&[
            &1_u64.to_be_bytes(),
            &offer.space,
            &offer.invite,
            &a.id,
            &a.signing,
            &a.ephemeral,
            &offer.categories.encoded(),
        ]);
        let answer = tuple(&[
            &choice.invite,
            &b.id,
            &b.signing,
            &b.ephemeral,
            &choice.nonce,
            &choice.categories.encoded(),
        ]);
        let hash = Sha256::digest(tuple(&[&invitation, &answer])).into();
        Ok(Self {
            offer,
            choice,
            hash,
        })
    }

    fn proof(&self, label: &[u8], code: &Key) -> Hmac<Sha256> {
        let mut mac = Hmac::new_from_slice(code).unwrap();
        mac.update(&tuple(&[label, &self.hash]));
        mac
    }

    fn derive(&self, shared: &[u8], code: &Key) -> Result<Keys, Error> {
        let mut ikm = Zeroizing::new([0; 64]);
        ikm[..32].copy_from_slice(shared);
        ikm[32..].copy_from_slice(code);
        let hkdf = Hkdf::<Sha256>::new(Some(&self.hash), ikm.as_ref());
        let mut sas = [0; 4];
        let mut wrap = Zeroizing::new([0; 32]);
        hkdf.expand(&tuple(&[b"sas", &self.hash]), &mut sas)
            .map_err(|_| Error::Invalid)?;
        hkdf.expand(&tuple(&[b"wrap", &self.hash]), wrap.as_mut())
            .map_err(|_| Error::Invalid)?;
        Ok(Keys { sas, wrap })
    }
}

struct Keys {
    sas: [u8; 4],
    wrap: Secret,
}

struct Attempt<'a> {
    identity: &'a Identity,
    invitation: Invitation,
    secret: EphemeralPrivateKey,
    deadline: Instant,
}

impl<'a> Attempt<'a> {
    fn compare(self, transcript: Transcript, role: Role) -> Result<Comparison<'a>, Error> {
        check_deadline(self.deadline)?;
        let peer = role.other().peer(&transcript);
        let public = UnparsedPublicKey::new(&X25519, peer.ephemeral);
        let keys = agree_ephemeral(self.secret, &public, |shared| {
            transcript.derive(shared, &self.invitation.code)
        })
        .map_err(|_| Error::Invalid)??;
        Ok(Comparison {
            identity: self.identity,
            transcript,
            keys,
            role,
            deadline: self.deadline,
        })
    }
}

fn check_deadline(deadline: Instant) -> Result<(), Error> {
    if Instant::now() >= deadline {
        Err(Error::Expired)
    } else {
        Ok(())
    }
}

const LIFETIME: Duration = Duration::from_secs(300);

pub struct Owner<'a>(Attempt<'a>);
pub struct Guest<'a>(Attempt<'a>, Transcript);
pub struct Reply(Choice, Signature, Key);
pub struct Response(Signature, Key);

impl<'a> Owner<'a> {
    pub fn invite(
        identity: &'a Identity,
        categories: Categories,
    ) -> Result<(Self, Invitation), Error> {
        if !categories.permits(categories) {
            return Err(Error::Invalid);
        }
        let (owner, secret) = identity.ephemeral()?;
        let offer = Offer {
            space: random()?,
            invite: random()?,
            owner,
            categories,
        };
        let code = Zeroizing::new(random()?);
        let invitation = Invitation {
            offer,
            code: code.clone(),
        };
        Ok((
            Self(Attempt {
                identity,
                invitation,
                secret,
                deadline: Instant::now() + LIFETIME,
            }),
            Invitation { offer, code },
        ))
    }

    pub fn respond(self, reply: Reply) -> Result<(Comparison<'a>, Response), Error> {
        check_deadline(self.0.deadline)?;
        let t = Transcript::new(self.0.invitation.offer, reply.0)?;
        let code = &self.0.invitation.code;
        reply
            .0
            .guest
            .check(&tuple(&[b"reply", &t.hash]), &reply.1)?;
        t.proof(b"proof-B", code)
            .verify_slice(&reply.2)
            .map_err(|_| Error::Invalid)?;
        let response = Response(
            self.0.identity.sign(&tuple(&[b"reply-A", &t.hash])),
            t.proof(b"proof-A", code).finalize().into_bytes().into(),
        );
        Ok((self.0.compare(t, Role::A)?, response))
    }
}

impl<'a> Guest<'a> {
    pub fn join(
        identity: &'a Identity,
        invitation: Invitation,
        categories: Categories,
    ) -> Result<(Self, Reply), Error> {
        let (guest, secret) = identity.ephemeral()?;
        let choice = Choice {
            invite: invitation.offer.invite,
            guest,
            nonce: random()?,
            categories,
        };
        let t = Transcript::new(invitation.offer, choice)?;
        let reply = Reply(
            choice,
            identity.sign(&tuple(&[b"reply", &t.hash])),
            t.proof(b"proof-B", &invitation.code)
                .finalize()
                .into_bytes()
                .into(),
        );
        Ok((
            Self(
                Attempt {
                    identity,
                    invitation,
                    secret,
                    deadline: Instant::now() + LIFETIME,
                },
                t,
            ),
            reply,
        ))
    }

    pub fn receive(self, response: Response) -> Result<Comparison<'a>, Error> {
        let Self(attempt, t) = self;
        t.offer
            .owner
            .check(&tuple(&[b"reply-A", &t.hash]), &response.0)?;
        t.proof(b"proof-A", &attempt.invitation.code)
            .verify_slice(&response.1)
            .map_err(|_| Error::Invalid)?;
        attempt.compare(t, Role::B)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    A,
    B,
}

impl Role {
    fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }

    fn peer(self, t: &Transcript) -> Peer {
        match self {
            Self::A => t.offer.owner,
            Self::B => t.choice.guest,
        }
    }

    fn acceptance(self, hash: &Key) -> Vec<u8> {
        tuple(&[b"accept", if self == Self::A { b"A" } else { b"B" }, hash])
    }
}

pub struct Comparison<'a> {
    identity: &'a Identity,
    transcript: Transcript,
    role: Role,
    keys: Keys,
    deadline: Instant,
}

pub struct Acceptance(Signature);
pub struct Confirming<'a>(Comparison<'a>);
pub struct Confirmed<'a>(Comparison<'a>);

impl<'a> Comparison<'a> {
    pub fn display_code(&self) -> String {
        format!("{:08X}", u32::from_be_bytes(self.keys.sas))
    }

    pub fn confirm_match(self) -> Result<(Confirming<'a>, Acceptance), Error> {
        check_deadline(self.deadline)?;
        let signed = self
            .identity
            .sign(&self.role.acceptance(&self.transcript.hash));
        Ok((Confirming(self), Acceptance(signed)))
    }
}

impl<'a> Confirming<'a> {
    pub fn receive(self, peer: Acceptance) -> Result<Confirmed<'a>, Error> {
        let c = self.0;
        check_deadline(c.deadline)?;
        let other = c.role.other();
        other
            .peer(&c.transcript)
            .check(&other.acceptance(&c.transcript.hash), &peer.0)?;
        Ok(Confirmed(c))
    }
}

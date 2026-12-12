use super::{Confirmed, Error, Key, Role, Secret, Signature, Transcript, random, tuple};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305,
    aead::{Aead, Payload},
};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

#[cfg(test)]
mod tests;

pub struct WrappedKey {
    registry_signature: Signature,
    nonce: [u8; 24],
    ciphertext: [u8; 48],
    signature: Signature,
}

pub struct InstalledKey {
    pub space_id: [u8; 16],
    pub transcript_hash: Key,
    pub registry: Vec<u8>,
    pub registry_signature: Signature,
    pub master: Secret,
}

impl Transcript {
    fn registry(&self) -> Vec<u8> {
        let a = self.offer.owner;
        let b = self.choice.guest;
        let owner = tuple(&[b"A", &a.id, &a.signing, b"active"]);
        let guest = tuple(&[b"B", &b.id, &b.signing, b"active"]);
        let one = 1_u64.to_be_bytes();
        tuple(&[
            &self.offer.space,
            &one,
            &one,
            &[0; 32],
            &tuple(&[&owner, &guest]),
            &self.choice.categories.encoded(),
        ])
    }

    fn aad(&self, registry: &[u8]) -> Vec<u8> {
        let one = 1_u64.to_be_bytes();
        tuple(&[b"wrap", &one, &self.hash, &one, &Sha256::digest(registry)])
    }

    fn installation(
        &self,
        registry: Vec<u8>,
        registry_signature: Signature,
        master: Secret,
    ) -> InstalledKey {
        InstalledKey {
            space_id: self.offer.space,
            transcript_hash: self.hash,
            registry,
            registry_signature,
            master,
        }
    }
}

impl Confirmed<'_> {
    pub fn issue(self) -> Result<(InstalledKey, WrappedKey), Error> {
        self.seal(Zeroizing::new(random()?), random()?)
    }

    fn seal(self, master: Secret, nonce: [u8; 24]) -> Result<(InstalledKey, WrappedKey), Error> {
        let c = self.0;
        if c.role != Role::A {
            return Err(Error::Invalid);
        }
        let t = &c.transcript;
        let registry = t.registry();
        let registry_signature = c.identity.sign(&registry);
        let aad = t.aad(&registry);
        let cipher = XChaCha20Poly1305::new((&*c.keys.wrap).into());
        let ciphertext: [u8; 48] = cipher
            .encrypt(
                (&nonce).into(),
                Payload {
                    msg: master.as_ref(),
                    aad: &aad,
                },
            )
            .map_err(|_| Error::Invalid)?
            .try_into()
            .map_err(|_| Error::Invalid)?;
        let signature = c.identity.sign(&tuple(&[&aad, &nonce, &ciphertext]));
        Ok((
            t.installation(registry, registry_signature, master),
            WrappedKey {
                registry_signature,
                nonce,
                ciphertext,
                signature,
            },
        ))
    }

    pub fn open(self, packet: WrappedKey) -> Result<InstalledKey, Error> {
        let c = self.0;
        if c.role != Role::B {
            return Err(Error::Invalid);
        }
        let t = &c.transcript;
        let registry = t.registry();
        let aad = t.aad(&registry);
        t.offer.owner.check(&registry, &packet.registry_signature)?;
        t.offer.owner.check(
            &tuple(&[&aad, &packet.nonce, &packet.ciphertext]),
            &packet.signature,
        )?;
        let cipher = XChaCha20Poly1305::new((&*c.keys.wrap).into());
        let bytes = Zeroizing::new(
            cipher
                .decrypt(
                    (&packet.nonce).into(),
                    Payload {
                        msg: &packet.ciphertext,
                        aad: &aad,
                    },
                )
                .map_err(|_| Error::Invalid)?,
        );
        let master = Zeroizing::new(bytes.as_slice().try_into().map_err(|_| Error::Invalid)?);
        Ok(t.installation(registry, packet.registry_signature, master))
    }
}

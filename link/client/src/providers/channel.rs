//! A channel transports one provider document. The two local confirmation
//! screens compare the same short authentication string. No account token
//! or persistent device key is used to encrypt providers.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::{aead, agreement, hkdf, rand::SystemRandom};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

const MAX: usize = 96 * 1024 - 16;
pub(super) struct Invite(agreement::EphemeralPrivateKey, pub String);
pub(super) struct Channel {
    key: aead::LessSafeKey,
    aad: [u8; 32],
    pub code: String,
}
impl Invite {
    pub fn new() -> Option<Self> {
        let key =
            agreement::EphemeralPrivateKey::generate(&agreement::X25519, &SystemRandom::new())
                .ok()?;
        let public = key.compute_public_key().ok()?;
        Some(Self(
            key,
            public.as_ref().iter().map(|v| format!("{v:02x}")).collect(),
        ))
    }
    pub fn connect(
        self,
        peer: &str,
        id: &str,
        source: &str,
        destination: &str,
        replace: bool,
        import: bool,
    ) -> Option<Channel> {
        if peer.len() != 64 || !peer.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut bytes = [0u8; 32];
        for (chunk, byte) in peer.as_bytes().as_chunks::<2>().0.iter().zip(&mut bytes) {
            *byte = u8::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()?;
        }
        let (a, b) = if import {
            (peer, self.1.as_str())
        } else {
            (self.1.as_str(), peer)
        };
        let transcript = serde_json::to_vec(&(
            "codex-link/providers/v1",
            id,
            source,
            destination,
            replace,
            a,
            b,
        ))
        .ok()?;
        let aad: [u8; 32] = Sha256::digest(transcript).into();
        let other = agreement::UnparsedPublicKey::new(&agreement::X25519, bytes);
        agreement::agree_ephemeral(self.0, &other, |secret| {
            let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, &aad).extract(secret);
            let key = prk
                .expand(&[b"provider-document"], &aead::AES_256_GCM)
                .ok()?;
            let mut auth = [0u8; 32];
            prk.expand(&[b"display-code"], hkdf::HKDF_SHA256)
                .ok()?
                .fill(&mut auth)
                .ok()?;
            let number = u32::from_be_bytes(auth[..4].try_into().ok()?) % 100_000_000;
            auth.zeroize();
            Some(Channel {
                key: aead::LessSafeKey::new(key.into()),
                aad,
                code: format!("{:04} {:04}", number / 10_000, number % 10_000),
            })
        })
        .ok()?
    }
}
impl Channel {
    // Consuming self enforces a single use per agreed key. The nonce is
    // fixed for this single record. Both roles bind the full transcript.
    pub fn seal(self, document: Zeroizing<String>) -> Option<String> {
        if document.is_empty() || document.len() > MAX {
            return None;
        }
        let mut bytes = Zeroizing::new(document.as_bytes().to_vec());
        self.key
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key([0; 12]),
                aead::Aad::from(self.aad),
                &mut *bytes,
            )
            .ok()?;
        Some(STANDARD.encode(bytes.as_slice()))
    }
    pub fn open(self, text: &str) -> Option<Zeroizing<String>> {
        if text.len() > 131072 {
            return None;
        }
        let mut bytes = Zeroizing::new(STANDARD.decode(text).ok()?);
        let doc = self
            .key
            .open_in_place(
                aead::Nonce::assume_unique_for_key([0; 12]),
                aead::Aad::from(self.aad),
                &mut bytes,
            )
            .ok()?;
        Some(Zeroizing::new(std::str::from_utf8(doc).ok()?.to_owned()))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn pair(change: &str) -> (Channel, Channel) {
        let a = Invite::new().unwrap();
        let b = Invite::new().unwrap();
        let key = a.1.clone();
        let source = a.connect(&b.1, "id", "a", "b", true, false).unwrap();
        let target = b
            .connect(
                &key,
                if change == "id" { "x" } else { "id" },
                if change == "user" { "other" } else { "a" },
                "b",
                change != "mode",
                true,
            )
            .unwrap();
        (source, target)
    }
    #[test]
    fn confirmation_and_ciphertext_are_bound_to_both_peers_transfer_and_mode() {
        for change in ["", "mode", "id", "user", "byte"] {
            let (a, b) = pair(change);
            if change.is_empty() {
                assert_eq!(a.code, b.code)
            }
            let mut payload = a
                .seal(Zeroizing::new("fixture: secret".to_owned()))
                .unwrap();
            if change == "byte" {
                payload.replace_range(..1, if payload.starts_with('A') { "B" } else { "A" });
            }
            let result = b.open(&payload);
            if change.is_empty() {
                assert_eq!(&*result.unwrap(), "fixture: secret")
            } else {
                assert!(result.is_none())
            }
        }
        for bad in ["zz".to_string(), "0".repeat(64), "é".repeat(32)] {
            assert!(
                Invite::new()
                    .unwrap()
                    .connect(&bad, "id", "a", "b", false, true)
                    .is_none()
            );
        }
    }
}

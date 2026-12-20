//! The keys of a tunnel are made here, on the user's machine. Only their verifiers leave it at creation.
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sha2::{Digest, Sha256};

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|_| "The system gave no random bytes.".to_string())?;
    Ok(bytes)
}

/// 32 random bytes as 43 base64url characters. Never printed and never logged.
pub fn secret() -> Result<String, String> {
    Ok(URL_SAFE_NO_PAD.encode(random::<32>()?))
}

/// What the service keeps of a key: the SHA-256 of its text, as 64 hex characters.
pub fn verifier(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

/// A new id for one wanted tunnel, so a lost answer can be asked for again without making a second one.
pub fn request_id() -> Result<String, String> {
    Ok(hex(&random::<16>()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_43_characters_and_differ() {
        let (a, b) = (secret().unwrap(), secret().unwrap());
        assert_eq!(a.len(), 43);
        assert!(a.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
        assert_ne!(a, b);
        assert_eq!(request_id().unwrap().len(), 32);
    }

    #[test]
    fn the_verifier_is_the_sha256_of_the_text() {
        // The example of FIPS 180 for SHA-256.
        assert_eq!(verifier("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}

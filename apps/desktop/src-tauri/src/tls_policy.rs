//! One process-wide TLS provider, initialized before any native transport.
use rustls::{crypto::CryptoProvider, NamedGroup};

fn provider() -> CryptoProvider {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    // Prefer hybrid exchange even if dependency feature defaults change.
    // Keep the remaining supported groups for classical-only peers.
    let index = provider
        .kx_groups
        .iter()
        .position(|group| group.name() == NamedGroup::X25519MLKEM768)
        .expect("Hybrid TLS key exchange unavailable");
    provider.kx_groups.swap(0, index);
    provider
}

pub(crate) fn initialize() {
    assert!(
        provider().install_default().is_ok(),
        "Cannot initialize TLS provider"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_is_preferred_and_classical_fallback_remains_available() {
        let provider = provider();
        assert_eq!(provider.kx_groups[0].name(), NamedGroup::X25519MLKEM768);
        assert!(provider
            .kx_groups
            .iter()
            .any(|group| group.name() == NamedGroup::X25519));
    }

    #[test]
    fn hybrid_and_classical_key_exchange_agree() {
        let provider = provider();
        for name in [NamedGroup::X25519MLKEM768, NamedGroup::X25519] {
            let group = provider
                .kx_groups
                .iter()
                .find(|group| group.name() == name)
                .unwrap();
            let client = group.start().unwrap();
            let server = group.start_and_complete(client.pub_key()).unwrap();
            let client_secret = client.complete(&server.pub_key).unwrap();
            // Never print derived shared secrets, even if a test fails.
            assert!(client_secret.secret_bytes() == server.secret.secret_bytes());
        }
    }
}

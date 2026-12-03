//! TLS for web research, search providers and model downloads.
use ureq::tls::TlsConfig;

pub(crate) fn tls_config() -> TlsConfig {
    TlsConfig::builder()
        .unversioned_rustls_crypto_provider(rustls::crypto::aws_lc_rs::default_provider().into())
        .build()
}

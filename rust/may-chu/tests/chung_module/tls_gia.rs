//! Chứng chỉ tự ký dựng ngay lúc chạy test: kho công khai không chứa khoá riêng nào, kể cả khoá thử.

use std::sync::Arc;

use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::sign::{CertifiedKey, SingleCertAndKey};
use tokio_rustls::TlsAcceptor;

fn der(the: u8, phan: &[&[u8]]) -> Vec<u8> {
    let than = phan.concat();
    let mut ra = vec![the];
    match than.len() {
        n @ 0..128 => ra.push(n as u8),
        n @ 128..256 => ra.extend([0x81, n as u8]),
        n => ra.extend([0x82, (n >> 8) as u8, n as u8]),
    }
    ra.extend(than);
    ra
}

/// Máy chủ TLS với một chứng chỉ mới tinh; mỗi lượt gọi là một vân tay khác.
pub fn nhan_tls() -> (TlsAcceptor, Vec<u8>) {
    dung(None)
}

/// Kẻ giả mạo: trình đúng chứng chỉ công khai `cert` nhưng ký bằng khoá của mình.
pub fn nhan_tls_chep(cert: &[u8]) -> TlsAcceptor {
    dung(Some(cert)).0
}

fn dung(chep: Option<&[u8]>) -> (TlsAcceptor, Vec<u8>) {
    const ECDSA_SHA256: &[u8] = &[0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
    const EC_P256: &[u8] = &[0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).expect("khoá");
    let khoa = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).expect("khoá");
    let thuat_toan = der(0x30, &[ECDSA_SHA256]);
    let ten = der(0x30, &[&der(0x31, &[&der(0x30, &[&[0x06, 0x03, 0x55, 0x04, 0x03], &der(0x0C, &[b"router-gia"])])])]);
    let han = der(0x30, &[&der(0x17, &[b"200101000000Z"]), &der(0x17, &[b"400101000000Z"])]);
    let spki = der(0x30, &[&der(0x30, &[EC_P256]), &der(0x03, &[&[0], khoa.public_key().as_ref()])]);
    let tbs = der(0x30, &[&[0xA0, 3, 2, 1, 2], &[2, 1, 1], &thuat_toan, &ten, &han, &ten, &spki]);
    let ky = khoa.sign(&rng, &tbs).expect("ký");
    let cert = der(0x30, &[&tbs, &thuat_toan, &der(0x03, &[&[0], ky.as_ref()])]);
    let cert = chep.map_or(cert, <[u8]>::to_vec);
    #[allow(deprecated)]
    let nha = rustls::crypto::ring::default_provider();
    let khoa = nha.key_provider.load_private_key(PrivatePkcs8KeyDer::from(pkcs8.as_ref().to_vec()).into()).expect("khoá");
    // Không dùng `with_single_cert`: nó tự từ chối cặp chứng chỉ – khoá không khớp.
    let cap = SingleCertAndKey::from(CertifiedKey::new(vec![CertificateDer::from(cert.clone())], khoa));
    let ch = ServerConfig::builder_with_provider(Arc::new(nha))
        .with_safe_default_protocol_versions()
        .expect("phiên bản")
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(cap));
    (TlsAcceptor::from(Arc::new(ch)), cert)
}

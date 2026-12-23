//! Nối TLS tới thiết bị trong mạng nhà dùng chứng chỉ TỰ KÝ: tin theo vân tay SHA-256 của chứng chỉ, không theo nhà cấp.
//!
//! Vân tay sai thì bắt tay hỏng NGAY trong bước kiểm chứng chỉ, trước khi có byte ứng dụng nào đi ra — mật khẩu không bao giờ
//! tới tay thiết bị giả mạo. Chữ ký bắt tay vẫn được kiểm: chép lại chứng chỉ công khai mà không có khoá riêng thì không qua.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{WebPkiSupportedAlgorithms, ring, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, Error, SignatureScheme};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VanTay([u8; 32]);

impl VanTay {
    /// Nhận hex liền hoặc cách bằng dấu hai chấm (dạng các trang quản trị hay hiện).
    pub fn doc(s: &str) -> Option<Self> {
        let s: Vec<u8> = s.bytes().filter(|b| *b != b':' && !b.is_ascii_whitespace()).collect();
        if s.len() != 64 {
            return None;
        }
        let mut ra = [0; 32];
        for (o, cap) in ra.iter_mut().zip(s.chunks_exact(2)) {
            let so = |b: u8| char::from(b).to_digit(16);
            *o = u8::try_from(so(cap[0])? << 4 | so(cap[1])?).ok()?;
        }
        Some(Self(ra))
    }

    pub fn hex(self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Dạng hiện cho người dùng: 8 ký tự đầu và cuối.
    pub fn mat_na(self) -> String {
        let h = self.hex();
        format!("{}…{}", &h[..8], &h[56..])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoiNoi {
    KhongNoiDuoc,
    BatTay,
    /// Chứng chỉ khác bản đã ghim; kèm vân tay vừa thấy.
    ChungChiDoi(VanTay),
}

/// Người kiểm chứng chỉ của một [`cau_hinh`]; giữ lại vân tay vừa thấy.
#[derive(Debug)]
pub struct Kiem {
    ghim: Option<VanTay>,
    thay: Mutex<Option<VanTay>>,
    thuat_toan: WebPkiSupportedAlgorithms,
}

impl Kiem {
    pub fn thay(&self) -> Option<VanTay> {
        *self.thay.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Vân tay lạ ở lượt bắt tay gần nhất, khi nó khác bản đã ghim.
    pub fn doi(&self) -> Option<VanTay> {
        self.thay().filter(|vt| self.ghim.is_some_and(|g| g != *vt))
    }
}

impl ServerCertVerifier for Kiem {
    fn verify_server_cert(
        &self,
        la: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let vt = VanTay(Sha256::digest(la).into());
        *self.thay.lock().unwrap_or_else(PoisonError::into_inner) = Some(vt);
        if self.ghim.is_some_and(|g| g != vt) {
            return Err(CertificateError::ApplicationVerificationFailure.into());
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(m, c, d, &self.thuat_toan)
    }

    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(m, c, d, &self.thuat_toan)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.thuat_toan.supported_schemes()
    }
}

/// Cấu hình TLS ghim chứng chỉ. `ghim` là `None` thì nhận chứng chỉ nào cũng được và ghi lại vân tay của nó: chỉ dùng cho lượt cài
/// đầu tiên hoặc khi quản trị đã tắt kiểm chứng chỉ.
pub fn cau_hinh(ghim: Option<VanTay>) -> Result<(ClientConfig, Arc<Kiem>), Error> {
    // Bị đánh dấu lỗi thời chỉ vì không có trao đổi khoá hậu lượng tử, thứ mà thiết bị nhà cũng không có. `reqwest` ở đây cũng
    // dùng `ring`; đổi riêng chỗ này là kéo thêm một thư viện C.
    #[allow(deprecated)]
    let nha = Arc::new(ring::default_provider());
    let kiem = Arc::new(Kiem { ghim, thay: Mutex::default(), thuat_toan: nha.signature_verification_algorithms });
    let ch = ClientConfig::builder_with_provider(nha)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(kiem.clone())
        .with_no_client_auth();
    Ok((ch, kiem))
}

/// Nối và bắt tay, chưa gửi gì. Nơi gọi lo hết giờ và lo địa chỉ nằm trong mạng nhà.
pub async fn noi(dia_chi: SocketAddr, ghim: Option<VanTay>) -> Result<(TlsStream<TcpStream>, VanTay), LoiNoi> {
    let tcp = TcpStream::connect(dia_chi).await.map_err(|_| LoiNoi::KhongNoiDuoc)?;
    let (ch, kiem) = cau_hinh(ghim).map_err(|_| LoiNoi::BatTay)?;
    let kq = TlsConnector::from(Arc::new(ch)).connect(ServerName::IpAddress(dia_chi.ip().into()), tcp).await;
    match (kq, kiem.thay()) {
        (Ok(s), Some(vt)) => Ok((s, vt)),
        _ => Err(kiem.doi().map_or(LoiNoi::BatTay, LoiNoi::ChungChiDoi)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn van_tay_doc_va_che() {
        let h = "0123456789abcdef".repeat(4);
        let vt = VanTay::doc(&h).expect("vân tay");
        assert_eq!(vt.hex(), h);
        assert_eq!(vt.mat_na(), "01234567…89abcdef");
        let cham = h.to_uppercase().as_bytes().chunks(2).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(":");
        assert_eq!(VanTay::doc(&cham), Some(vt));
        for sai in ["", "ab", &"g".repeat(64), &"é".repeat(32)] {
            assert_eq!(VanTay::doc(sai), None);
        }
    }
}

//! Read the Windows certificate produced by the original application.
//! No key container or certificate is installed. A failed import must never
//! generate a replacement identity: paired phones pin this exact DER.
use super::*;
use std::ptr::null;
#[cfg(test)]
use std::ptr::null_mut;
use windows_sys::Win32::Security::Cryptography::*;
use zeroize::Zeroizing;

const BAD: &str = "旧版配对证书无法验证，原资料已保留。";
struct CertStore(HCERTSTORE);
impl Drop for CertStore {
    fn drop(&mut self) {
        unsafe {
            CertCloseStore(self.0, 0);
        }
    }
}
struct Cert(*const CERT_CONTEXT);
impl Drop for Cert {
    fn drop(&mut self) {
        unsafe {
            CertFreeCertificateContext(self.0);
        }
    }
}
#[cfg(test)]
struct Key(usize);
#[cfg(test)]
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            NCryptFreeObject(self.0);
        }
    }
}

use rustls::{
    sign::{CertifiedKey, Signer, SigningKey, SingleCertAndKey},
    SignatureAlgorithm, SignatureScheme as Scheme,
};
struct NativeHandle {
    // Windows permits sharing certificate contexts and NCrypt handles
    // across handshake threads. The key dies with its certificate.
    cert: Cert,
    _store: CertStore,
    handle: usize,
}
unsafe impl Send for NativeHandle {}
unsafe impl Sync for NativeHandle {}
#[derive(Clone)]
struct NativeKey(Arc<NativeHandle>);
impl std::fmt::Debug for NativeKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MoriWindowsKey")
    }
}
#[derive(Debug)]
struct Signature(NativeKey, Scheme);
impl SigningKey for NativeKey {
    fn algorithm(&self) -> SignatureAlgorithm {
        SignatureAlgorithm::RSA
    }
    fn choose_scheme(&self, offered: &[Scheme]) -> Option<Box<dyn Signer>> {
        let scheme = [Scheme::RSA_PSS_SHA256, Scheme::RSA_PKCS1_SHA256]
            .into_iter()
            .find(|s| offered.contains(s))?;
        Some(Box::new(Signature(self.clone(), scheme)))
    }
}
impl Signer for Signature {
    fn scheme(&self) -> Scheme {
        self.1
    }
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        let digest = ring::digest::digest(&ring::digest::SHA256, message);
        let pss = BCRYPT_PSS_PADDING_INFO {
            pszAlgId: BCRYPT_SHA256_ALGORITHM,
            cbSalt: 32,
        };
        let pkcs = BCRYPT_PKCS1_PADDING_INFO {
            pszAlgId: BCRYPT_SHA256_ALGORITHM,
        };
        let (padding, flags) = if self.1 == Scheme::RSA_PSS_SHA256 {
            (
                (&pss as *const BCRYPT_PSS_PADDING_INFO).cast(),
                NCRYPT_PAD_PSS_FLAG,
            )
        } else {
            (
                (&pkcs as *const BCRYPT_PKCS1_PADDING_INFO).cast(),
                NCRYPT_PAD_PKCS1_FLAG,
            )
        };
        let mut buf = vec![0; 1024];
        let mut size = 0;
        if unsafe {
            NCryptSignHash(
                self.0 .0.handle,
                padding,
                digest.as_ref().as_ptr(),
                32,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut size,
                flags | NCRYPT_SILENT_FLAG,
            )
        } != 0
            || !(256..=1024).contains(&size)
        {
            return Err(rustls::Error::General(
                "Windows pairing identity unavailable".into(),
            ));
        }
        buf.truncate(size as usize);
        Ok(buf)
    }
}
fn open(sealed: &[u8]) -> Result<(Vec<u8>, NativeKey), &'static str> {
    let mut pfx = Zeroizing::new(protect(&mut sealed.to_vec(), false).map_err(|_| BAD)?);
    if pfx.is_empty() || pfx.len() > 65536 {
        return Err(BAD);
    }
    let blob = CRYPT_INTEGER_BLOB {
        cbData: pfx.len() as u32,
        pbData: pfx.as_mut_ptr(),
    };
    unsafe {
        let raw = PFXImportCertStore(&blob, null(), PKCS12_NO_PERSIST_KEY | PKCS12_ALWAYS_CNG_KSP);
        if raw.is_null() {
            return Err(BAD);
        }
        let store = CertStore(raw);
        let ptr = CertEnumCertificatesInStore(store.0, null());
        if ptr.is_null() {
            return Err(BAD);
        }
        let cert = Cert(ptr);
        let mut context: CERT_KEY_CONTEXT = std::mem::zeroed();
        let mut bytes = std::mem::size_of::<CERT_KEY_CONTEXT>() as u32;
        if CertGetCertificateContextProperty(
            cert.0,
            CERT_KEY_CONTEXT_PROP_ID,
            (&mut context as *mut CERT_KEY_CONTEXT).cast(),
            &mut bytes,
        ) == 0
            || context.dwKeySpec != CERT_NCRYPT_KEY_SPEC
            || context.Anonymous.hNCryptKey == 0
        {
            return Err(BAD);
        }
        let ctx = &*cert.0;
        if ctx.pbCertEncoded.is_null()
            || ctx.pCertInfo.is_null()
            || !(1..=32768).contains(&ctx.cbCertEncoded)
        {
            return Err(BAD);
        }
        let certificate =
            std::slice::from_raw_parts(ctx.pbCertEncoded, ctx.cbCertEncoded as usize).to_vec();
        let key = NativeKey(Arc::new(NativeHandle {
            cert,
            _store: store,
            handle: context.Anonymous.hNCryptKey,
        }));
        let public = &(*(*key.0.cert.0).pCertInfo).SubjectPublicKeyInfo.PublicKey;
        if public.pbData.is_null() || public.cbData > 16384 {
            return Err(BAD);
        }
        let public = std::slice::from_raw_parts(public.pbData, public.cbData as usize);
        let data = b"Mori local certificate validation";
        let sig = Signature(key.clone(), Scheme::RSA_PSS_SHA256)
            .sign(data)
            .map_err(|_| "Windows 无法使用旧版配对证书签名。")?;
        ring::signature::UnparsedPublicKey::new(&ring::signature::RSA_PSS_2048_8192_SHA256, public)
            .verify(data, &sig)
            .map_err(|_| "配对证书与密钥不匹配。")?;
        Ok((certificate, key))
    }
}
pub(super) fn resolver(
    cert: &[u8],
    sealed: &[u8],
) -> Result<Arc<dyn rustls::server::ResolvesServerCert>, &'static str> {
    let (der, key) = open(sealed)?;
    if der != cert {
        return Err(BAD);
    }
    let certified = CertifiedKey::new(vec![CertificateDer::from(der)], Arc::new(key));
    Ok(Arc::new(SingleCertAndKey::from(certified)))
}
pub(in super::super) struct Pairing {
    certificate: Vec<u8>,
    sealed: Vec<u8>,
}
impl Pairing {
    pub fn read(sealed: &[u8]) -> Result<Self, &'static str> {
        let (certificate, _) = open(sealed)?;
        Ok(Self {
            certificate,
            sealed: sealed.to_vec(),
        })
    }
    fn identity(&self, token: &str) -> Identity {
        Identity {
            pfx: true,
            cert: self.certificate.clone(),
            key: self.sealed.clone(),
            token: token.into(),
            port: 32641,
        }
    }
    pub fn install(&self, root: &Path, token: &str) -> Result<(), &'static str> {
        let file = root.join("companion.bin");
        if token.len() != 64
            || !token.bytes().all(|v| v.is_ascii_hexdigit())
            || file.try_exists().map_err(|_| BAD)?
        {
            return Err("旧版配对凭据不完整，未导入。");
        }
        self.identity(token).save(root)?;
        let next = Identity::load(root)?;
        if next.port != 32641
            || next.cert != self.certificate
            || !bool::from(token.as_bytes().ct_eq(next.token.as_bytes()))
        {
            return Err("旧版配对凭据不完整，未导入。");
        }
        next.tls()?;
        Ok(())
    }
}

#[cfg(test)]
pub(in super::super) fn fixture() -> (Vec<u8>, String) {
    // Null key name creates an ephemeral key. This fixture does not access
    // the user's certificate stores or emit a private key to disk.
    unsafe {
        let mut prov = 0;
        assert_eq!(
            NCryptOpenStorageProvider(&mut prov, MS_KEY_STORAGE_PROVIDER, 0),
            0
        );
        let provider = Key(prov);
        let mut h = 0;
        assert_eq!(
            NCryptCreatePersistedKey(provider.0, &mut h, BCRYPT_RSA_ALGORITHM, null(), 0, 0),
            0
        );
        let key = Key(h);
        // Match the RSA-2048 certificate created by the old Windows app.
        assert_eq!(
            NCryptSetProperty(
                key.0,
                NCRYPT_LENGTH_PROPERTY,
                2048u32.to_le_bytes().as_ptr(),
                4,
                0
            ),
            0
        );
        let export = NCRYPT_ALLOW_EXPORT_FLAG | NCRYPT_ALLOW_PLAINTEXT_EXPORT_FLAG;
        assert_eq!(
            NCryptSetProperty(
                key.0,
                NCRYPT_EXPORT_POLICY_PROPERTY,
                export.to_le_bytes().as_ptr(),
                4,
                0
            ),
            0
        );
        assert_eq!(NCryptFinalizeKey(key.0, 0), 0);
        let mut cn = vec![
            0x30u8, 15, 49, 13, 48, 11, 6, 3, 85, 4, 3, 12, 4, b'M', b'o', b'r', b'i',
        ];
        let subject = CRYPT_INTEGER_BLOB {
            cbData: cn.len() as u32,
            pbData: cn.as_mut_ptr(),
        };
        let algorithm = CRYPT_ALGORITHM_IDENTIFIER {
            pszObjId: szOID_RSA_SHA256RSA.cast_mut(),
            Parameters: std::mem::zeroed(),
        };
        let p = CertCreateSelfSignCertificate(
            key.0,
            &subject,
            CERT_CREATE_SELFSIGN_NO_KEY_INFO,
            null(),
            &algorithm,
            null(),
            null(),
            null(),
        );
        assert!(!p.is_null());
        let cert = Cert(p);
        let ctx = &*p;
        let pin = digest(std::slice::from_raw_parts(
            ctx.pbCertEncoded,
            ctx.cbCertEncoded as usize,
        ))
        .unwrap()
        .to_ascii_uppercase();
        let context = CERT_KEY_CONTEXT {
            cbSize: std::mem::size_of::<CERT_KEY_CONTEXT>() as u32,
            Anonymous: CERT_KEY_CONTEXT_0 { hNCryptKey: key.0 },
            dwKeySpec: CERT_NCRYPT_KEY_SPEC,
        };
        let store = CertStore(CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, null()));
        assert!(!store.0.is_null());
        let mut inserted = null_mut();
        assert_ne!(
            CertAddCertificateContextToStore(store.0, cert.0, CERT_STORE_ADD_ALWAYS, &mut inserted),
            0
        );
        let stored = Cert(inserted);
        assert_ne!(
            CertSetCertificateContextProperty(
                stored.0,
                CERT_KEY_CONTEXT_PROP_ID,
                CERT_STORE_NO_CRYPT_RELEASE_FLAG,
                (&context as *const CERT_KEY_CONTEXT).cast()
            ),
            0
        );
        let flags = EXPORT_PRIVATE_KEYS | REPORT_NOT_ABLE_TO_EXPORT_PRIVATE_KEY;
        let mut blob: CRYPT_INTEGER_BLOB = std::mem::zeroed();
        assert_ne!(
            PFXExportCertStoreEx(store.0, &mut blob, null(), null(), flags),
            0
        );
        let mut bytes = Zeroizing::new(vec![0; blob.cbData as usize]);
        blob.pbData = bytes.as_mut_ptr();
        assert_ne!(
            PFXExportCertStoreEx(store.0, &mut blob, null(), null(), flags),
            0
        );
        (
            protect(&mut bytes[..blob.cbData as usize], true).unwrap(),
            pin,
        )
    }
}

#[test]
fn ephemeral_pfx_keeps_android_pin_and_rejects_corruption() {
    let (mut encrypted, pin) = fixture();
    let pair = Pairing::read(&mut encrypted).unwrap();
    assert_eq!(digest(&pair.certificate).unwrap().to_ascii_uppercase(), pin);
    encrypted.truncate(24);
    assert!(Pairing::read(&mut encrypted).is_err());
}

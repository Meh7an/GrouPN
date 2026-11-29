//! Keys made in memory for the unit tests, and security-key signatures built by hand, since
//! the `ssh-key` crate cannot sign with an sk key.

use shared::api::SshSignature;
use ssh_key::{
    Algorithm, HashAlg, LineEnding, Mpint, PrivateKey, PublicKey, Signature, SigningKey, SshSig,
    public::{KeyData, RsaPublicKey, SkEd25519},
    rand_core::OsRng,
    sha2::{Digest, Sha256},
};

use crate::AdminKeys;

/// The application string `ssh-keygen -t ed25519-sk` registers by default.
const SK_APPLICATION: &str = "ssh:";

/// A plain ed25519 key, as `ssh-keygen -t ed25519` makes one.
pub struct Ed25519Key(PrivateKey);

impl Ed25519Key {
    pub fn new(comment: &str) -> Self {
        let mut key = PrivateKey::random(&mut OsRng, Algorithm::Ed25519).unwrap();
        key.set_comment(comment);
        Self(key)
    }

    pub fn public(&self) -> String {
        self.0.public_key().to_openssh().unwrap()
    }

    pub fn fingerprint(&self) -> String {
        self.0.public_key().fingerprint(HashAlg::Sha256).to_string()
    }

    pub fn sign(&self, namespace: &str, message: &[u8]) -> SshSignature {
        armored(&self.0.sign(namespace, HashAlg::Sha512, message).unwrap())
    }
}

/// A security key, simulated: an ed25519 key that signs the way the FIDO token does.
pub struct SkKey {
    signer: Ed25519Key,
    public: PublicKey,
}

impl SkKey {
    pub fn new(comment: &str) -> Self {
        let signer = Ed25519Key::new(comment);
        let ed25519 = *signer.0.public_key().key_data().ed25519().unwrap();
        let sk = SkEd25519::new(ed25519, SK_APPLICATION);
        Self {
            public: PublicKey::new(KeyData::SkEd25519(sk), comment),
            signer,
        }
    }

    pub fn public(&self) -> String {
        self.public.to_openssh().unwrap()
    }

    /// Signs over sha256(application) || flags || counter || sha256(SSHSIG data), then appends
    /// the flags and the counter, as PROTOCOL.u2f lays out an sk-ssh-ed25519 signature.
    pub fn sign(&self, namespace: &str, message: &[u8], flags: u8) -> SshSignature {
        let counter = 7_u32.to_be_bytes();
        let data = SshSig::signed_data(namespace, HashAlg::Sha512, message).unwrap();
        let mut signed = Sha256::digest(SK_APPLICATION).to_vec();
        signed.push(flags);
        signed.extend(counter);
        signed.extend(Sha256::digest(&data));
        let mut bytes = raw_sign(&self.signer.0, &signed).as_bytes().to_vec();
        bytes.push(flags);
        bytes.extend(counter);
        let signature = Signature::new(Algorithm::SkEd25519, bytes).unwrap();
        let sig = SshSig::new(
            self.public.key_data().clone(),
            namespace,
            HashAlg::Sha512,
            signature,
        )
        .unwrap();
        armored(&sig)
    }
}

/// An RSA public key line; its numbers are not a real key, which a key list never checks.
pub fn rsa_public() -> String {
    let rsa = RsaPublicKey {
        e: Mpint::from_positive_bytes(&[1, 0, 1]).unwrap(),
        n: Mpint::from_positive_bytes(&[0xc5; 256]).unwrap(),
    };
    PublicKey::new(KeyData::Rsa(rsa), "rsa@test")
        .to_openssh()
        .unwrap()
}

pub fn admin_keys(lines: &[String]) -> AdminKeys {
    AdminKeys::from_openssh_lines(&lines.join("\n")).unwrap()
}

fn raw_sign<S: SigningKey>(key: &S, data: &[u8]) -> Signature {
    key.try_sign(data).unwrap()
}

fn armored(sig: &SshSig) -> SshSignature {
    sig.to_pem(LineEnding::LF).unwrap().parse().unwrap()
}

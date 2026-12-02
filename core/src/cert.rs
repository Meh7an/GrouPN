//! The CDN origin's self-signed certificate, as `sing-box generate tls-keypair DOMAIN -m 120`
//! makes it: RSA-2048, SHA-256 with RSA, valid from an hour ago for 120 months, CN and one DNS
//! SAN, not a CA. Cloudflare's "Full" mode accepts it without checking the chain.

use std::{
    fmt::Display,
    str::FromStr,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use getrandom::SysRng;
use rsa::{
    PrivateKey,
    pkcs1v15::{Signature, SigningKey},
    pkcs8::{EncodePrivateKey, LineEnding},
};
use sha2::Sha256;
use shared::{CertificatePem, DomainName, TlsPrivateKeyPem};
use x509_cert::{
    TbsCertificate,
    builder::{Builder, CertificateBuilder, profile::BuilderProfile},
    der::{DateTime, EncodePem, asn1::Ia5String, oid::db::rfc5280::ID_KP_SERVER_AUTH},
    ext::{
        Extension, ToExtension,
        pkix::{
            BasicConstraints, ExtendedKeyUsage, KeyUsage, KeyUsages, SubjectAltName,
            name::GeneralName,
        },
    },
    name::Name,
    serial_number::SerialNumber,
    spki::{SubjectPublicKeyInfoOwned, SubjectPublicKeyInfoRef},
    time::{Time, Validity},
};

use crate::error::Error;

/// How long the CDN certificate is valid: gen.py's `-m 120`, ten years.
pub const CDN_CERT_MONTHS: u32 = 120;

const RSA_BITS: usize = 2048;

/// Go's crypto/x509 backdates by an hour so a slow clock on the other side still accepts it.
const BACKDATE: Duration = Duration::from_secs(3600);

/// Makes a new key and self-signed certificate for the CDN origin, in gen.py's PEM forms.
///
/// # Errors
/// [`Error::Certificate`] if the key or the certificate cannot be made.
pub fn cdn_certificate(domain: &DomainName) -> Result<(TlsPrivateKeyPem, CertificatePem), Error> {
    certificate_at(domain, SystemTime::now())
}

fn failed(error: impl Display) -> Error {
    Error::Certificate(error.to_string())
}

pub(crate) fn certificate_at(
    domain: &DomainName,
    now: SystemTime,
) -> Result<(TlsPrivateKeyPem, CertificatePem), Error> {
    let key = PrivateKey::new(&mut SysRng, RSA_BITS).map_err(failed)?;
    let public_key = SubjectPublicKeyInfoOwned::from_key(&key.to_public_key()).map_err(failed)?;

    let mut serial = [0u8; 16];
    getrandom::fill(&mut serial).map_err(Error::Random)?;
    let serial = SerialNumber::new(&serial).map_err(failed)?;

    let not_before = Time::try_from(now - BACKDATE).map_err(failed)?;
    let not_after = Time::from(add_months(now, CDN_CERT_MONTHS)?);
    let profile = CdnProfile {
        name: Name::from_str(&format!("CN={domain}")).map_err(failed)?,
        domain: Ia5String::new(domain.as_str()).map_err(failed)?,
    };
    let builder = CertificateBuilder::new(
        profile,
        serial,
        Validity::new(not_before, not_after),
        public_key,
    )
    .map_err(failed)?;
    let signer = SigningKey::<Sha256>::new(key.clone());
    let certificate = builder.build::<_, Signature>(&signer).map_err(failed)?;

    let key_pem = key.to_pkcs8_pem(LineEnding::LF).map_err(failed)?;
    let certificate_pem = certificate.to_pem(LineEnding::LF).map_err(failed)?;
    Ok((key_pem.parse()?, certificate_pem.parse()?))
}

/// Adds calendar months the way Go's `AddDate` does in UTC: a day past the end of the month
/// rolls into the next one, so February 29 plus ten years is March 1 outside leap years.
fn add_months(time: SystemTime, months: u32) -> Result<DateTime, Error> {
    let since_epoch = time.duration_since(UNIX_EPOCH).map_err(failed)?;
    let start = DateTime::from_unix_duration(since_epoch).map_err(failed)?;
    let total = u32::from(start.month()) - 1 + months;
    let mut year = start.year() + u16::try_from(total / 12).map_err(failed)?;
    let mut month = u8::try_from(total % 12).map_err(failed)? + 1;
    let mut day = start.day();
    let length = days_in_month(year, month);
    if day > length {
        day -= length;
        month += 1;
        if month > 12 {
            month = 1;
            year += 1;
        }
    }
    DateTime::new(
        year,
        month,
        day,
        start.hour(),
        start.minutes(),
        start.seconds(),
    )
    .map_err(failed)
}

fn days_in_month(year: u16, month: u8) -> u8 {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Self-signed with sing-box's extensions: key usage, server auth, CA:FALSE and the DNS name.
#[derive(Debug)]
struct CdnProfile {
    name: Name,
    domain: Ia5String,
}

impl BuilderProfile for CdnProfile {
    fn get_issuer(&self, subject: &Name) -> Name {
        subject.clone()
    }

    fn get_subject(&self) -> Name {
        self.name.clone()
    }

    fn build_extensions(
        &self,
        _spk: SubjectPublicKeyInfoRef<'_>,
        _issuer_spk: SubjectPublicKeyInfoRef<'_>,
        tbs: &TbsCertificate,
    ) -> x509_cert::builder::Result<Vec<Extension>> {
        let subject = tbs.subject();
        let mut extensions = Vec::new();
        let key_usage = KeyUsage(KeyUsages::DigitalSignature | KeyUsages::KeyEncipherment);
        extensions.push(key_usage.to_extension(subject, &extensions)?);
        let server_auth = ExtendedKeyUsage(vec![ID_KP_SERVER_AUTH]);
        extensions.push(server_auth.to_extension(subject, &extensions)?);
        let not_ca = BasicConstraints {
            ca: false,
            path_len_constraint: None,
        };
        extensions.push(not_ca.to_extension(subject, &extensions)?);
        let names = SubjectAltName(vec![GeneralName::DnsName(self.domain.clone())]);
        extensions.push(names.to_extension(subject, &extensions)?);
        Ok(extensions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(date: &str) -> SystemTime {
        let (year, rest) = date.split_once('-').unwrap();
        let (month, day) = rest.split_once('-').unwrap();
        let time = DateTime::new(
            year.parse().unwrap(),
            month.parse().unwrap(),
            day.parse().unwrap(),
            12,
            30,
            15,
        )
        .unwrap();
        UNIX_EPOCH + time.unix_duration()
    }

    fn date(time: DateTime) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            time.year(),
            time.month(),
            time.day(),
            time.hour(),
            time.minutes(),
            time.seconds()
        )
    }

    #[test]
    fn test_add_months_keeps_day_and_time_across_ten_years() {
        let end = add_months(at("2026-12-02"), CDN_CERT_MONTHS).unwrap();

        assert_eq!(date(end), "2036-12-02 12:30:15");
    }

    #[test]
    fn test_add_months_rolls_feb_29_into_march_like_go() {
        assert_eq!(
            date(add_months(at("2028-02-29"), 120).unwrap()),
            "2038-03-01 12:30:15"
        );
        assert_eq!(
            date(add_months(at("2028-02-29"), 48).unwrap()),
            "2032-02-29 12:30:15"
        );
        assert_eq!(
            date(add_months(at("2025-01-31"), 1).unwrap()),
            "2025-03-03 12:30:15"
        );
        assert_eq!(
            date(add_months(at("2025-11-30"), 3).unwrap()),
            "2026-03-02 12:30:15"
        );
    }
}

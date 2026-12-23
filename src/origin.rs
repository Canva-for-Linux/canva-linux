//! Proves who signed the application: checks the certificate chain of its code signature up to Apple's root.
//!
//! Not checked: whether Apple has revoked a certificate since (that needs a request to Apple for every installation),
//! and the time stamp of the signature.
use anyhow::{bail, ensure, Context, Result};
use aws_lc_rs::signature::{UnparsedPublicKey, RSA_PKCS1_2048_8192_SHA256};
use cms::cert::CertificateChoices;
use cms::content_info::ContentInfo;
use cms::signed_data::{SignedData, SignerIdentifier};
use sha2::{Digest, Sha256};
use x509_cert::der::asn1::OctetString;
use x509_cert::der::oid::ObjectIdentifier;
use x509_cert::der::{Decode, Encode};
use x509_cert::ext::pkix::BasicConstraints;
use x509_cert::Certificate;

/// SHA-256 of "Apple Root CA", as published on https://www.apple.com/certificateauthority/
pub const APPLE_ROOT: &str = "b0b1730ecbc7ff4505142c49f1295e6eda6bcaed7e2c68c5be91b5a11001f024";

const SIGNED_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.2");
const DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.1");
const CONTENT_TYPE: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.3");
const MESSAGE_DIGEST: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.4");
const SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.1");
const RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const RSA_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.11");
const ORGANIZATIONAL_UNIT: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.4.11");
const BASIC_CONSTRAINTS: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.29.19");
/// Apple's marks for "Developer ID Application" and for the authority that issues it.
const DEVELOPER_ID: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113635.100.6.1.13");
const DEVELOPER_ID_CA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113635.100.6.2.6");

/// Copies the first element of `data` with every length written out, and returns how many bytes it took. Apple's tools
/// leave the lengths of the outer elements open, which the parser does not take. The signed parts are not affected.
fn close_lengths(data: &[u8], depth: u8, out: &mut Vec<u8>) -> Result<usize> {
    ensure!(depth < 32, "malformed signature");
    let (tag, first) = (*data.first().context("malformed signature")?, *data.get(1).context("malformed signature")?);
    ensure!(tag & 0x1f != 0x1f, "malformed signature");
    if first != 0x80 {
        let more = if first < 0x80 { 0 } else { (first & 0x7f) as usize };
        ensure!(more <= 4, "malformed signature");
        let digits = data.get(2..2 + more).context("malformed signature")?;
        let len = if more == 0 { first as usize } else { digits.iter().fold(0, |n, b| n << 8 | *b as usize) };
        let end = len.checked_add(2 + more).filter(|e| *e <= data.len()).context("malformed signature")?;
        out.extend(&data[..end]);
        return Ok(end);
    }
    ensure!(tag & 0x20 != 0, "malformed signature");
    let (mut at, mut body) = (2, Vec::new());
    loop {
        let rest = data.get(at..).context("malformed signature")?;
        if rest.starts_with(&[0, 0]) {
            break;
        }
        at += close_lengths(rest, depth + 1, &mut body)?;
    }
    out.push(tag);
    if body.len() < 0x80 {
        out.push(body.len() as u8);
    } else {
        let digits = u32::try_from(body.len())?.to_be_bytes();
        let digits = &digits[digits.iter().take_while(|b| **b == 0).count()..];
        out.push(0x80 | digits.len() as u8);
        out.extend(digits);
    }
    out.extend(body);
    Ok(at + 2)
}

fn has_extension(c: &Certificate, oid: ObjectIdentifier) -> bool {
    c.tbs_certificate.extensions.iter().flatten().any(|e| e.extn_id == oid)
}

fn is_ca(c: &Certificate) -> bool {
    c.tbs_certificate
        .extensions
        .iter()
        .flatten()
        .filter(|e| e.extn_id == BASIC_CONSTRAINTS)
        .any(|e| BasicConstraints::from_der(e.extn_value.as_bytes()).is_ok_and(|b| b.ca))
}

fn check_rsa(signer: &Certificate, message: &[u8], signature: &[u8]) -> Result<()> {
    let key = &signer.tbs_certificate.subject_public_key_info;
    ensure!(key.algorithm.oid == RSA, "unexpected kind of key");
    let key = key.subject_public_key.as_bytes().context("malformed key")?;
    UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, key).verify(message, signature).ok().context("a signature is wrong")
}

/// Checks that `issuer` signed `cert`.
fn check_issued(cert: &Certificate, issuer: &Certificate) -> Result<()> {
    ensure!(is_ca(issuer), "a certificate was issued by one that must not do so");
    ensure!(cert.tbs_certificate.issuer == issuer.tbs_certificate.subject, "the certificates do not belong together");
    ensure!(cert.signature_algorithm.oid == RSA_SHA256, "unexpected signature algorithm");
    ensure!(cert.tbs_certificate.signature == cert.signature_algorithm, "malformed certificate");
    check_rsa(issuer, &cert.tbs_certificate.to_der()?, cert.signature.as_bytes().context("malformed signature")?)
}

/// The team that signed `content` (a code directory) with a Developer ID certificate, proven up to the certificate whose
/// SHA-256 is `root`.
pub fn team(cms: &[u8], content: &[u8], root: &str) -> Result<String> {
    let mut der = Vec::with_capacity(cms.len());
    close_lengths(cms, 0, &mut der)?;
    let info = ContentInfo::from_der(&der).context("malformed signature")?;
    ensure!(info.content_type == SIGNED_DATA, "malformed signature");
    let signed: SignedData = info.content.decode_as().context("malformed signature")?;
    ensure!(signed.encap_content_info.econtent_type == DATA && signed.encap_content_info.econtent.is_none(), "malformed signature");
    let certs: Vec<&Certificate> = signed
        .certificates
        .iter()
        .flat_map(|c| c.0.iter())
        .filter_map(|c| if let CertificateChoices::Certificate(c) = c { Some(c) } else { None })
        .collect();
    let [signer] = signed.signer_infos.0.as_slice() else { bail!("expected one signer") };
    let SignerIdentifier::IssuerAndSerialNumber(id) = &signer.sid else { bail!("unknown kind of signer") };
    let leaf = certs
        .iter()
        .find(|c| c.tbs_certificate.issuer == id.issuer && c.tbs_certificate.serial_number == id.serial_number)
        .context("the signer's certificate is missing")?;

    // The signature covers the attributes, and one of them holds the hash of the content.
    ensure!(signer.digest_alg.oid == SHA256, "unexpected hash algorithm");
    ensure!([RSA, RSA_SHA256].contains(&signer.signature_algorithm.oid), "unexpected signature algorithm");
    let attributes = signer.signed_attrs.as_ref().context("the signature has no attributes")?;
    let value = |oid| {
        let mut found = attributes.iter().filter(|a| a.oid == oid);
        match (found.next(), found.next()) {
            (Some(a), None) if a.values.len() == 1 => a.values.get(0),
            _ => None,
        }
    };
    let kind: ObjectIdentifier = value(CONTENT_TYPE).context("malformed signature")?.decode_as()?;
    ensure!(kind == DATA, "malformed signature");
    let digest: OctetString = value(MESSAGE_DIGEST).context("malformed signature")?.decode_as()?;
    ensure!(digest.as_bytes() == Sha256::digest(content).as_slice(), "the signature belongs to other code");
    check_rsa(leaf, &attributes.to_der()?, signer.signature.as_bytes())?;

    // Developer ID: leaf, one authority, Apple's root. Only the root's hash is known here, so nothing else is trusted.
    let issuer_of = |c: &Certificate| certs.iter().copied().find(|i| i.tbs_certificate.subject == c.tbs_certificate.issuer);
    let middle = issuer_of(leaf).context("the certificate chain is incomplete")?;
    let top = certs
        .iter()
        .copied()
        .find(|c| c.to_der().is_ok_and(|d| hex::encode(Sha256::digest(d)) == root))
        .context("the signature does not lead to Apple's root certificate")?;
    check_issued(leaf, middle)?;
    check_issued(middle, top)?;
    ensure!(
        has_extension(leaf, DEVELOPER_ID) && has_extension(middle, DEVELOPER_ID_CA),
        "the certificate is not one for applications outside the App Store"
    );
    let units: Vec<String> = leaf
        .tbs_certificate
        .subject
        .0
        .iter()
        .flat_map(|r| r.0.iter())
        .filter(|a| a.oid == ORGANIZATIONAL_UNIT)
        .filter_map(|a| std::str::from_utf8(a.value.value()).ok().map(Into::into))
        .collect();
    let [team] = units.as_slice() else { bail!("the certificate names no team") };
    Ok(team.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made by tests/fixtures/make-certificates.sh; none of these certificates is Apple's.
    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/signatures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }
    fn root() -> String {
        hex::encode(Sha256::digest(fixture("root.der")))
    }

    /// Leaves the lengths of the outer elements open, as Apple's tools do.
    fn open_lengths(der: &[u8]) -> Vec<u8> {
        // SEQUENCE { OID, [0] { SEQUENCE { ... } } }, each with a two byte length
        let (oid, inner) = (&der[4..15], &der[23..]);
        [&[0x30, 0x80], oid, &[0xa0, 0x80, 0x30, 0x80], inner, &[0; 6]].concat()
    }

    #[test]
    fn a_complete_chain_names_the_team() {
        let good = fixture("good.cms");
        for cms in [open_lengths(&good), good] {
            assert_eq!(team(&cms, b"code directory\n", &root()).unwrap(), "TESTTEAM01");
        }
    }

    #[test]
    fn anything_else_is_refused() {
        let good = fixture("good.cms");
        for (cms, content, root, why) in [
            (good.clone(), "other code\n", root(), "other code"),
            (good.clone(), "code directory\n", APPLE_ROOT.into(), "Apple's root"),
            (fixture("foreign-root.cms"), "code directory\n", root(), "Apple's root"),
            (fixture("false-middle.cms"), "code directory\n", root(), "a signature is wrong"),
            (fixture("not-developer-id.cms"), "code directory\n", root(), "not one for applications"),
            (fixture("issued-by-leaf.cms"), "code directory\n", root(), "must not do so"),
            (Vec::new(), "code directory\n", root(), "malformed"),
        ] {
            let e = format!("{:#}", team(&cms, content.as_bytes(), &root).unwrap_err());
            assert!(e.contains(why), "{e} / {why}");
        }
    }

    #[test]
    fn no_changed_byte_goes_unnoticed_in_what_is_signed() {
        // Bytes outside the signed parts, such as unused certificate fields, may change. The team never may.
        let good = fixture("good.cms");
        for good in [open_lengths(&good), good] {
            for i in 0..good.len() {
                for change in [0x55, 0x80] {
                    let mut bad = good.clone();
                    bad[i] ^= change;
                    if let Ok(t) = team(&bad, b"code directory\n", &root()) {
                        assert_eq!(t, "TESTTEAM01", "byte {i}");
                    }
                }
                assert!(team(&good[..i], b"code directory\n", &root()).is_err(), "cut at {i}");
            }
        }
    }
}

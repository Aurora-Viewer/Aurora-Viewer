// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llcorehttp/httpoptions.cpp
//     Copyright (C) 2012-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llsechandler_basic.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Certificate checks of the simulator side: capabilities, assets, the LSL
//! bridge's requests and the release notes capability (everything reached
//! after login; the login itself keeps the platform verifier, lib.rs).
//!
//! Like the Legacy Viewer's llcorehttp (`HttpOptions::mVerifyHost = false`,
//! indra/llcorehttp/httpoptions.cpp, originally LGPL 2.1), a certificate
//! signed by Linden Lab's own authority (lindenlab.pem) is accepted whatever
//! name it carries: simulators answer under host names their certificates do
//! not hold. Unlike it, a certificate from a public authority must be valid
//! for the host that was asked for, as a browser requires: public
//! authorities hand certificates to anyone for their own domains, so a valid
//! chain alone says nothing about who answers.
//!
//! One tolerance stays, for Linden's hosts only: a Linden host whose public
//! certificate is valid for another Linden name (a wildcard one level up, a
//! certificate shared between services) is accepted, since nobody but
//! Linden Lab can get a public certificate for its domains. Other grids
//! (OpenSim) get the browser rule: a public chain and their own host name.
//!
//! Extra trust anchors (`proxy.extra_ca_pem` in the settings, installed
//! once at startup by `install_extra_anchors`) are for a local companion
//! proxy that terminates the simulator's TLS, as the users of the Second Life
//! viewer and Firestorm add such an authority to their ca-bundle.crt, which
//! then trusts it for every host they contact; here it is stricter on purpose:
//!
//! - only the clients of the simulator's capability traffic take them
//!   (`client_config`): the capabilities (the voice provisioning and
//!   signalling ones, the postcard and legacy materials ones included), the
//!   event queue, the asset downloads (ViewerAsset and the bake service the
//!   simulator names), the LSL bridge and the release notes capability;
//! - every other use of this verifier (`web_client_config`: the map tiles,
//!   the OpenID cookie of the login, the media type probes of arbitrary web
//!   addresses) has an empty extra store, so an extra anchor never vouches
//!   for a web host, and the login, the voice and audio streams, the web
//!   browser and the media players keep their own roots;
//! - a chain to one must be valid for the exact host asked for, the browser
//!   rule: neither of the Linden tolerances above extends to them, whatever
//!   their subject, since both rest on nobody but Linden Lab holding Linden's
//!   authority or a public certificate for Linden's domains, and a local
//!   authority can sign any name;
//! - they only ever add trust: a chain that also reaches a public root keeps
//!   the public rules;
//! - whoever holds one answers these requests in the simulator's place, so
//!   what a capability's answer decides is theirs to decide: the address
//!   voice then connects to (the voice provisioning answer carries it),
//!   and the address a redirect of a capability or an asset names, which
//!   these clients follow under the same rules, the extra anchors and the
//!   exact host name included.
//!   That is what the setting grants, and why the log and the Preferences
//!   say so; the Second Life viewer and Firestorm grant as much to an
//!   authority added to their bundle, and for every host;
//! - a certificate is checked as an authority when the value is read, in the
//!   way of the store of the Second Life viewer and Firestorm
//!   (`LLBasicCertificateStore::validate`
//!   with `VALIDATION_POLICY_SSL`, and `load_from_file`, which drops what is
//!   outside its validity; indra/newview/llsechandler_basic.cpp): one with a
//!   basicConstraints extension without CA:TRUE, or a keyUsage extension
//!   without keyCertSign, is refused (one with neither, a v1 certificate, is
//!   taken; one whose extension cannot be read is refused), and so is one
//!   that has expired or is not valid yet. The dates are checked at each
//!   connection, since webpki never reads a trust anchor's: an authority
//!   that expires during a session stops being trusted then, one that
//!   becomes valid starts then, and the Preferences, which check them when
//!   they show the list, agree with the verifier at any moment. A client
//!   that takes extra anchors resumes no TLS session (`config`): a resumed
//!   session would skip the verifier, and these dates with it. Aurora is
//!   stricter in two ways: it checks keyUsage on every extra anchor, where the
//!   Second Life viewer and Firestorm check it only for an anchor the server
//!   sends in its chain,
//!   and it enforces the anchor's own pathLenConstraint, which webpki ignores
//!   for an anchor. It reads it as RFC 5280 does: N intermediates at most,
//!   the self-issued ones (a key rollover) not counted, so 0 means no other
//!   intermediate between the anchor and the server's certificate (the
//!   Second Life viewer and Firestorm read 0 as unlimited).
//!
//! The log says once per host which rule accepted it, and once per host and
//! reason why a certificate was refused (host and certificate names only,
//! never a URL path: capability paths are secrets).
//!
//! The bundle now holds Linden Lab's authority alone. It expired in 2025 but
//! stays the anchor simulator certificates chain to: webpki checks the
//! validity of the chain, not of a trust anchor, so an expired anchor keeps
//! working. It must be replaced when Linden Lab publishes a new authority;
//! the test `the_bundle_holds_one_current_authority` pins the file, and any
//! other certificate added to it must be current.

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::pem::{Error as PemError, PemObject};
use rustls::pki_types::{CertificateDer, ServerName, TrustAnchor, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::{CertificateError, DigitallySignedStruct, Error, RootCertStore, SignatureScheme};
use x509_parser::certificate::X509Certificate;
use x509_parser::x509::AttributeTypeAndValue;

/// Linden Lab's domains: their hosts, and only theirs, may present a public
/// certificate of another Linden name (bridge.rs checks the same list).
pub(crate) const LINDEN_DOMAINS: [&str; 3] = ["secondlife.com", "secondlife.io", "lindenlab.com"];

/// The bundle shipped with the viewer: Linden Lab's authority alone, which
/// simulators chain to. The older GeoTrust certificates it used to carry are
/// long expired and were removed (they were still trusted as anchors); see
/// the file's header for when the authority itself must be replaced.
const LINDEN_BUNDLE: &[u8] = include_bytes!("../lindenlab.pem");

/// Text of the subject of Linden Lab's own authority in the bundle.
const LINDEN_AUTHORITY: &[u8] = b"Linden Lab Certificate Authority";

/// Distinct hosts and reasons kept for the log; past it the set restarts
/// (a long session crosses many simulators).
const SEEN_MAX: usize = 4096;

/// `host` is one of Linden Lab's domains or below one.
pub(crate) fn is_linden_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    LINDEN_DOMAINS
        .iter()
        .any(|domain| host == *domain || host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.')))
}

/// A reqwest client configuration with the simulator rules, extra trust
/// anchors included, for `ClientBuilder::tls_backend_preconfigured`. For the
/// clients of the simulator's capability traffic only (see the top of this
/// file). HTTP/1.1 only, as the clients it replaces (reqwest is built
/// without HTTP/2 here).
pub(crate) fn client_config() -> Result<rustls::ClientConfig, Error> {
    config(verifier())
}

/// The same rules without extra trust anchors, for what is not capability
/// traffic: web hosts the simulator or the login names (map tiles, the OpenID
/// cookie) and addresses chosen by whoever set a parcel's media.
pub(crate) fn web_client_config() -> Result<rustls::ClientConfig, Error> {
    config(web_verifier())
}

fn config(verifier: Arc<SimulatorVerifier>) -> Result<rustls::ClientConfig, Error> {
    let provider = provider();
    // A resumed session keeps the trust of the handshake it resumes: rustls
    // does not call the verifier again. An extra anchor is trusted only
    // while its dates contain the time of the connection, so a client that
    // takes any resumes nothing, and each of its connections is verified.
    // Without extra anchors the sessions are resumed as before.
    let resumes = verifier.extra.is_empty();
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    if !resumes {
        config.resumption = rustls::client::Resumption::disabled();
    }
    Ok(config)
}

/// The process's crypto provider if one was installed, else aws-lc-rs, the
/// one reqwest itself falls back on.
fn provider() -> Arc<CryptoProvider> {
    CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
}

/// One verifier for every capability client, so that the log names each
/// host once per session whichever client reached it.
static VERIFIER: OnceLock<Arc<SimulatorVerifier>> = OnceLock::new();

/// The verifier of the clients that must never take an extra anchor.
static WEB_VERIFIER: OnceLock<Arc<SimulatorVerifier>> = OnceLock::new();

/// The extra trust anchors, set once by `install_extra_anchors`; the first
/// verifier fixes it to empty when nothing was installed before it.
static EXTRA: OnceLock<ExtraStore> = OnceLock::new();

/// The value the anchors of `EXTRA` were read from, when it gave any
/// (`installed_extra_anchors`).
static EXTRA_VALUE: OnceLock<String> = OnceLock::new();

fn verifier() -> Arc<SimulatorVerifier> {
    VERIFIER
        .get_or_init(|| {
            let (linden, public) = bundled_roots();
            Arc::new(SimulatorVerifier::new(
                linden,
                public,
                extra_for_verifier(&EXTRA),
                provider().signature_verification_algorithms,
            ))
        })
        .clone()
}

fn web_verifier() -> Arc<SimulatorVerifier> {
    WEB_VERIFIER.get_or_init(|| Arc::new(new_web_verifier())).clone()
}

/// A verifier with the shipped roots and an empty extra store, whatever was
/// installed.
fn new_web_verifier() -> SimulatorVerifier {
    let (linden, public) = bundled_roots();
    SimulatorVerifier::new(linden, public, ExtraStore::default(), provider().signature_verification_algorithms)
}

/// The extra anchors the verifier takes: what was installed, else empty
/// for good, so that an install that comes too late cannot change a verifier
/// already in use (it fails closed: no extra trust).
fn extra_for_verifier(slot: &OnceLock<ExtraStore>) -> ExtraStore {
    slot.get_or_init(ExtraStore::default).clone()
}

/// The extra trust anchors a verifier holds: the store webpki takes, and what
/// webpki does not read for an anchor: the pathLenConstraint of the anchors
/// that have one, and the dates of every one.
#[derive(Debug, Clone)]
pub(crate) struct ExtraStore {
    roots: RootCertStore,
    /// The pathLenConstraint of each anchor that has one, in the order of
    /// `roots.roots` (`path_limit_at`).
    path_len: Vec<Option<u32>>,
    /// The dates of each anchor, in the order of `roots.roots`: checked when
    /// a chain is verified, so that an authority that expires during a
    /// session stops being trusted then, and one that becomes valid starts
    /// then, as the Preferences show it at that moment.
    validity: Vec<Validity>,
    /// When the value was installed: the time the limit of
    /// `EXTRA_MAX_ANCHORS` was counted at, which the Preferences count it
    /// at too (`describe_extra_anchors`). None for the empty store of a
    /// verifier made before any install.
    counted_at: Option<UnixTime>,
}

impl Default for ExtraStore {
    fn default() -> Self {
        ExtraStore {
            roots: RootCertStore::empty(),
            path_len: Vec::new(),
            validity: Vec::new(),
            counted_at: None,
        }
    }
}

impl ExtraStore {
    fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.roots.len()
    }

    /// Whether `anchor`, one of `roots.roots` as webpki hands it to the path
    /// callback, may be trusted at `now`, or the error of a chain to it.
    /// Each certificate is judged by its own dates, not by those of another
    /// certificate of the same subject and key: an anchor carries its own
    /// nameConstraints, so a copy outside its dates must not lend its looser
    /// constraints to the dates of a stricter copy. webpki tries every anchor
    /// and goes on past a refusal here, so two true copies of an authority
    /// (one renewed with the same key, the old certificate left in the value)
    /// still serve while either is within its dates, as the Preferences list
    /// that one as in use. An anchor this store does not hold is not trusted.
    fn usable_at(&self, anchor: &TrustAnchor<'_>, now: UnixTime) -> Result<(), webpki::Error> {
        let Some(validity) = self
            .roots
            .roots
            .iter()
            .position(|a| std::ptr::eq(a, anchor))
            .and_then(|at| self.validity.get(at))
        else {
            return Err(webpki::Error::UnknownIssuer);
        };
        let unix = |at: i64| UnixTime::since_unix_epoch(std::time::Duration::from_secs(u64::try_from(at).unwrap_or(0)));
        match validity.outside(now) {
            None => Ok(()),
            Some(_) if unix_secs(now) < validity.not_before => Err(webpki::Error::CertNotValidYet {
                time: now,
                not_before: unix(validity.not_before),
            }),
            Some(_) => Err(webpki::Error::CertExpired {
                time: now,
                not_after: unix(validity.not_after),
            }),
        }
    }

    /// The most intermediates a chain to `anchor` may have at `now`, if
    /// there is a limit. Two certificates can share a subject and a key:
    /// webpki reaches the chain through either, so the strictest limit among
    /// those within their dates counts, and one without a limit never lifts
    /// another's. A certificate outside its dates sets no limit, as it lends
    /// nothing else (`usable_at`): the old certificate of a renewed
    /// authority, left in the value, does not hold the new one to its limit.
    fn path_limit_at(&self, anchor: &TrustAnchor<'_>, now: UnixTime) -> Option<u32> {
        let same = |a: &TrustAnchor<'_>| {
            a.subject.as_ref() == anchor.subject.as_ref() && a.subject_public_key_info.as_ref() == anchor.subject_public_key_info.as_ref()
        };
        self.roots
            .roots
            .iter()
            .zip(&self.validity)
            .zip(&self.path_len)
            .filter(|((a, validity), _)| same(a) && validity.outside(now).is_none())
            .filter_map(|(_, limit)| *limit)
            .min()
    }
}

/// A certificate's notBefore and notAfter, in seconds since 1970 (negative
/// before it), both included as RFC 5280 reads them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Validity {
    not_before: i64,
    not_after: i64,
}

impl Validity {
    fn of(cert: &X509Certificate<'_>) -> Validity {
        let validity = cert.validity();
        Validity {
            not_before: validity.not_before.timestamp(),
            not_after: validity.not_after.timestamp(),
        }
    }

    /// Why the certificate cannot be used at `now`.
    fn outside(&self, now: UnixTime) -> Option<&'static str> {
        let now = unix_secs(now);
        if now < self.not_before {
            Some("is not valid yet")
        } else if now > self.not_after {
            Some("has expired")
        } else {
            None
        }
    }

    /// Whether the certificate's end had passed at `at`.
    fn ended_by(&self, at: UnixTime) -> bool {
        unix_secs(at) > self.not_after
    }

    /// The first second after `now` at which `outside` answers otherwise.
    fn next_change(&self, now: UnixTime) -> Option<i64> {
        let now = unix_secs(now);
        if now < self.not_before {
            Some(self.not_before)
        } else if now <= self.not_after {
            self.not_after.checked_add(1)
        } else {
            None
        }
    }
}

fn unix_secs(now: UnixTime) -> i64 {
    i64::try_from(now.as_secs()).unwrap_or(i64::MAX)
}

/// A webpki refusal as the error of a handshake: the path length limit this
/// module sets (an error webpki's own search cannot raise for an anchor) by
/// its own error, the usual ones as rustls names them (an anchor outside its
/// dates among them, `ExtraStore::usable_at`), anything else by
/// webpki's own words, so that the log says the real reason. A chain is never
/// accepted by this conversion.
fn webpki_error(e: webpki::Error) -> Error {
    use webpki::Error as W;
    let cert = |e: CertificateError| Error::InvalidCertificate(e);
    match e {
        W::PathLenConstraintViolated => cert(CertificateError::Other(rustls::OtherError(Arc::new(PathLenExceeded)))),
        W::BadDer | W::BadDerTime | W::TrailingData(_) => cert(CertificateError::BadEncoding),
        W::CertNotValidYet { time, not_before } => cert(CertificateError::NotValidYetContext { time, not_before }),
        W::CertExpired { time, not_after } => cert(CertificateError::ExpiredContext { time, not_after }),
        W::InvalidCertValidity => cert(CertificateError::Expired),
        W::UnknownIssuer => cert(CertificateError::UnknownIssuer),
        W::InvalidSignatureForPublicKey => cert(CertificateError::BadSignature),
        other => cert(CertificateError::Other(rustls::OtherError(Arc::new(WebpkiRefusal(
            other.to_string(),
        ))))),
    }
}

/// A webpki refusal this module has no rustls name for.
#[derive(Debug)]
struct WebpkiRefusal(String);

impl std::fmt::Display for WebpkiRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for WebpkiRefusal {}

/// The error of a chain that has more intermediates than its anchor allows.
#[derive(Debug)]
struct PathLenExceeded;

impl std::fmt::Display for PathLenExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("more intermediate certificates than the extra trust anchor's pathLenConstraint allows")
    }
}

impl std::error::Error for PathLenExceeded {}

/// Larger than any sensible bundle of a few authorities: the value is
/// refused whole past it, so a damaged settings file costs nothing.
const EXTRA_MAX_BYTES: usize = 256 * 1024;

/// Distinct authorities kept at most, those that had already expired when
/// the value was installed left out of the count: the rest are refused. An
/// expired one takes no place, so that a value full of old certificates
/// does not push a current one out; it is kept all the same, within
/// `EXTRA_MAX_BLOCKS`, and its dates keep it untrusted.
const EXTRA_MAX_ANCHORS: usize = 16;

/// PEM blocks examined at most, broken ones included.
const EXTRA_MAX_BLOCKS: usize = 64;

/// Refusal reasons listed at most; the rest are counted in one more line,
/// so a damaged value cannot flood the log.
const EXTRA_MAX_REASONS: usize = 8;

/// Characters of a subject shown in the log and the Preferences.
const SUBJECT_MAX_CHARS: usize = 200;

/// The subject of an extra trust anchor, as far as it can be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnchorSubject {
    /// "CN=…, O=…, OU=…", bounded and without control or invisible
    /// characters.
    Named(String),
    /// A readable subject with none of these attributes.
    NoName,
    /// A subject this reader does not understand.
    Unreadable,
}

/// The English form, for the log only: the interface words `NoName` and
/// `Unreadable` itself, in the user's language.
impl std::fmt::Display for AnchorSubject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AnchorSubject::Named(name) => f.write_str(name),
            AnchorSubject::NoName => f.write_str("(no name)"),
            AnchorSubject::Unreadable => f.write_str("(unreadable subject)"),
        }
    }
}

/// One extra trust anchor that can be used.
#[derive(Clone, PartialEq, Eq)]
pub struct ExtraAnchor {
    /// The certificate's subject, for the log and the Preferences.
    pub subject: AnchorSubject,
    /// SHA-256 of the certificate, uppercase hexadecimal pairs joined by
    /// colons (as certificate viewers show it).
    pub sha256: String,
    anchor: TrustAnchor<'static>,
    /// The certificate's pathLenConstraint, if it has one.
    path_len: Option<u32>,
    validity: Validity,
}

impl std::fmt::Debug for ExtraAnchor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // names it without dumping the certificate
        f.debug_struct("ExtraAnchor")
            .field("subject", &self.subject)
            .field("sha256", &self.sha256)
            .finish_non_exhaustive()
    }
}

/// One part of a value of `proxy.extra_ca_pem` that was ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Why, for the log; never any of the value's text.
    pub reason: String,
    /// The entries it stands for: 1 for a block or a whole value, more for a
    /// line that sums up several (blocks past a limit, reasons not listed).
    pub entries: usize,
}

/// What a value of `proxy.extra_ca_pem` holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtraAnchors {
    /// The anchors usable at the time the value was described, each
    /// certificate once.
    pub anchors: Vec<ExtraAnchor>,
    /// What was ignored, for the log: at most `EXTRA_MAX_REASONS` blocks
    /// each, then one line for the others examined, then one for the
    /// certificate blocks past a limit. Blocks that are not certificates (a
    /// private key, say) are not entries. An authority outside its dates is
    /// one of them, though the verifier keeps it for when it is within them.
    pub refused: Vec<Refusal>,
    /// The first second (since 1970) at which an authority of the value
    /// enters or leaves its dates, after the time it was described.
    changes_at: Option<i64>,
    /// The second the dates were checked at, when the value has an authority
    /// with dates to check.
    described_at: Option<i64>,
    /// The authorities kept that were outside their dates at the
    /// description ([`ExtraAnchors::outside_dates`]).
    outside_dates: usize,
}

impl ExtraAnchors {
    /// How many entries of the value were ignored: the certificate blocks
    /// refused, every one past a limit, or 1 for a value refused whole (too
    /// large, or text with no certificate). Duplicates are not counted: they
    /// load once.
    pub fn refused_entries(&self) -> usize {
        self.refused.iter().map(|r| r.entries).sum()
    }

    /// The entries the verifier ignores for good: [`refused_entries`]
    /// without the authorities it keeps outside their dates
    /// ([`outside_dates`]), each of which is one refused entry. Those are
    /// not ignored: one is trusted as soon as its dates hold, so the
    /// Preferences count them apart.
    ///
    /// [`refused_entries`]: Self::refused_entries
    /// [`outside_dates`]: Self::outside_dates
    pub fn ignored_entries(&self) -> usize {
        self.refused_entries().saturating_sub(self.outside_dates)
    }

    /// How many authorities of the value the verifier keeps without
    /// trusting them at the time of the description: those outside their
    /// dates, not valid yet or expired. They are not in `anchors`, but once
    /// the value is installed the verifier holds them until the viewer
    /// closes: it trusts one again as soon as its dates contain the time of
    /// a connection (a start date reached, a clock corrected), and the
    /// connections one secured while within them are not closed. Whether
    /// one served is not known from its dates (the clock may have been
    /// corrected since), so the Preferences show an installed value while it
    /// has any. An entry that is not kept (a damaged block, one that is no
    /// authority, one past a limit) is not counted.
    pub fn outside_dates(&self) -> usize {
        self.outside_dates
    }

    /// Whether an authority may have entered or left its dates since the
    /// value was described: the verifier checks them at each connection, so
    /// a description kept for display is redone then to agree with it. Also
    /// when the clock was set back past the time of the description: an
    /// authority that had expired may be within its dates again.
    pub fn outdated(&self) -> bool {
        self.outdated_at(UnixTime::now())
    }

    fn outdated_at(&self, now: UnixTime) -> bool {
        let now = unix_secs(now);
        self.changes_at.is_some_and(|at| now >= at) || self.described_at.is_some_and(|at| now < at)
    }
}

/// The refusals of one value, the listed ones bounded so that a damaged
/// value cannot flood the log.
#[derive(Default)]
struct Refusals {
    listed: Vec<Refusal>,
    unlisted: usize,
}

impl Refusals {
    fn add(&mut self, reason: impl Into<String>) {
        if self.listed.len() < EXTRA_MAX_REASONS {
            self.listed.push(Refusal {
                reason: reason.into(),
                entries: 1,
            });
        } else {
            self.unlisted += 1;
        }
    }

    fn into_list(mut self) -> Vec<Refusal> {
        if self.unlisted > 0 {
            self.listed.push(Refusal {
                reason: format!("{} more entries ignored", self.unlisted),
                entries: self.unlisted,
            });
        }
        self.listed
    }
}

/// The value cut before each line that starts a PEM block, so that a block
/// whose end line is missing costs only itself: the PEM reader takes a
/// second start line inside an open block as a new label and keeps the text
/// read so far, which would swallow the next block. Text before the first
/// block holds no block and is left out.
fn pem_segments(pem: &str) -> Vec<&str> {
    const START: &str = "-----BEGIN ";
    let bytes = pem.as_bytes();
    // a line starts at 0 or after '\n' or '\r', where the PEM reader cuts
    let starts: Vec<usize> = pem
        .match_indices(START)
        .map(|(at, _)| at)
        .filter(|&at| at == 0 || matches!(bytes.get(at - 1), Some(b'\n' | b'\r')))
        .collect();
    starts
        .iter()
        .enumerate()
        .filter_map(|(i, &start)| pem.get(start..starts.get(i + 1).copied().unwrap_or(pem.len())))
        .collect()
}

/// Whether a segment of `pem_segments` is a CERTIFICATE block, a damaged one
/// included: its start line says so. Blocks of another kind (a private key
/// pasted beside the certificate, say) are none of this reader's business.
fn is_certificate_block(segment: &str) -> bool {
    segment
        .lines()
        .next()
        .and_then(|line| line.trim_end().strip_prefix("-----BEGIN CERTIFICATE"))
        .is_some_and(|rest| rest.starts_with('-'))
}

/// Reads the extra trust anchors of `pem`: the CERTIFICATE blocks of PEM
/// text, anything outside them (comment lines) ignored. A certificate is
/// refused as an authority when it has a basicConstraints extension without
/// CA:TRUE or a keyUsage extension without keyCertSign (one with neither, a v1
/// certificate, is taken), and when it has expired or is not valid yet: the
/// checks of the Second Life viewer and Firestorm
/// (`LLBasicCertificateStore::validate`,
/// `load_from_file`, indra/newview/llsechandler_basic.cpp), with the keyUsage
/// one on every anchor. The host name is checked all the same. Never fails:
/// what cannot be used is described in `refused`. The dates are those of
/// now, as the verifier checks them at each connection (`outdated` says when
/// they no longer are); the limit of `EXTRA_MAX_ANCHORS` is counted as the
/// install counted it, so that the list is the verifier's.
pub fn describe_extra_anchors(pem: &str) -> ExtraAnchors {
    let now = UnixTime::now();
    let counted_at = EXTRA.get().and_then(|installed| installed.counted_at).unwrap_or(now);
    read_extra_anchors(pem, counted_at, Some(now))
}

/// `describe_extra_anchors` as of `now`, which the validity of the
/// certificates is checked against, for a value installed then.
#[cfg(test)]
fn describe_extra_anchors_at(pem: &str, now: UnixTime) -> ExtraAnchors {
    read_extra_anchors(pem, now, Some(now))
}

/// The authorities of `pem` as the verifier keeps them when it is installed
/// at `now`: every one that passes the authority checks, whatever its dates,
/// which the verifier checks at each connection (`ExtraStore::usable_at`).
fn extra_authorities(pem: &str, now: UnixTime) -> ExtraAnchors {
    read_extra_anchors(pem, now, None)
}

/// `describe_extra_anchors` for a value installed at `counted_at`, with the
/// dates checked as of `dates`, or not at all. Both readings keep the same
/// authorities: the limit of `EXTRA_MAX_ANCHORS` is counted at `counted_at`
/// in both, so that what the Preferences show and what the verifier holds
/// never differ but by the dates.
fn read_extra_anchors(pem: &str, counted_at: UnixTime, dates: Option<UnixTime>) -> ExtraAnchors {
    let mut out = ExtraAnchors::default();
    if pem.len() > EXTRA_MAX_BYTES {
        out.refused.push(Refusal {
            reason: format!("the value is larger than {} KiB", EXTRA_MAX_BYTES / 1024),
            entries: 1,
        });
        return out;
    }
    let mut refusals = Refusals::default();
    let mut limit = None;
    let mut certificates = 0usize;
    // the fingerprints of the authorities kept, in or out of their dates
    let mut kept: Vec<String> = Vec::new();
    // those of them that count against `EXTRA_MAX_ANCHORS`
    let mut counted = 0usize;
    let segments = pem_segments(pem);
    // the certificate blocks from `index` on, which a limit leaves unread
    let left = |index: usize| segments[index..].iter().filter(|segment| is_certificate_block(segment)).count();
    for (index, segment) in segments.iter().enumerate() {
        if index == EXTRA_MAX_BLOCKS {
            limit = Some((format!("more than {EXTRA_MAX_BLOCKS} blocks: the rest ignored"), left(index)));
            break;
        }
        if !is_certificate_block(segment) {
            continue;
        }
        certificates += 1;
        // one start line per segment: one certificate or one error
        let der = match CertificateDer::pem_slice_iter(segment.as_bytes()).next() {
            Some(Ok(der)) => der,
            Some(Err(e)) => {
                refusals.add(pem_error_reason(&e));
                continue;
            }
            None => {
                refusals.add("a certificate block is not readable");
                continue;
            }
        };
        let Ok(anchor) = webpki::anchor_from_trusted_cert(&der) else {
            refusals.add("a certificate block is not usable as a trust anchor");
            continue;
        };
        let Ok((_, cert)) = x509_parser::parse_x509_certificate(&der) else {
            refusals.add("a certificate block cannot be read");
            continue;
        };
        let sha256 = fingerprint(der.as_ref());
        let subject = subject_of(&cert);
        if let Some(why) = not_an_authority(&cert) {
            // named, so that a user can tell which entry it was; the
            // subject is bounded and clean, the fingerprint hexadecimal
            refusals.add(format!("{subject} (SHA-256 {sha256}) is not an authority: {why}"));
            continue;
        }
        if kept.contains(&sha256) {
            continue;
        }
        let validity = Validity::of(&cert);
        // one that had expired at the install takes no place: sixteen old
        // certificates before a current one must not push it out
        if !validity.ended_by(counted_at) {
            if counted >= EXTRA_MAX_ANCHORS {
                limit = Some((
                    format!("more than {EXTRA_MAX_ANCHORS} authorities that had not expired at startup: the rest ignored"),
                    left(index),
                ));
                break;
            }
            counted += 1;
        }
        kept.push(sha256.clone());
        if let Some(now) = dates {
            out.described_at = Some(unix_secs(now));
            if let Some(at) = validity.next_change(now) {
                out.changes_at = Some(out.changes_at.map_or(at, |first| first.min(at)));
            }
            if let Some(why) = validity.outside(now) {
                out.outside_dates += 1;
                refusals.add(format!("{subject} (SHA-256 {sha256}) {why}"));
                continue;
            }
        }
        let path_len = cert.basic_constraints().ok().flatten().and_then(|b| b.value.path_len_constraint);
        out.anchors.push(ExtraAnchor {
            subject,
            sha256,
            anchor: anchor.to_owned(),
            path_len,
            validity,
        });
    }
    out.refused = refusals.into_list();
    if let Some((reason, entries)) = limit.filter(|(_, entries)| *entries > 0) {
        out.refused.push(Refusal { reason, entries });
    }
    if certificates == 0 && out.refused.is_empty() {
        // lines end at '\n' or '\r', as for `pem_segments`: `lines()` keeps
        // a lone '\r' inside a line, so text after it would pass for part of
        // a comment and the value would show no row to remove it from
        let has_text = pem
            .split(['\r', '\n'])
            .map(str::trim)
            .any(|line| !line.is_empty() && !line.starts_with('#'));
        if has_text {
            out.refused.push(Refusal {
                reason: "no certificate found".to_owned(),
                entries: 1,
            });
        }
    }
    out
}

/// Why a certificate is no authority, by the checks of the Second Life viewer and Firestorm for an
/// issuer: an extension that is there must allow signing certificates. An
/// extension that cannot be read counts against it.
fn not_an_authority(cert: &X509Certificate<'_>) -> Option<&'static str> {
    use x509_parser::extensions::{BasicConstraints, KeyUsage};
    use x509_parser::oid_registry::{OID_X509_EXT_BASIC_CONSTRAINTS, OID_X509_EXT_KEY_USAGE};
    use x509_parser::prelude::FromDer;
    // Each of the two extensions is read again here, and must be read to the
    // end of its value. x509-parser keeps a certificate whose extension it
    // cannot parse, and its basic_constraints() then answers "none" as for a
    // v1 certificate: a malformed basicConstraints must not pass for an
    // absent one (its key_usage() already answers an error there, in
    // x509-parser 0.18.1). It also takes an extension it could read the
    // start of, whatever follows in the value: what this check has not read
    // must not be part of an authority. Both hold for the two extensions
    // alike, so that a change of the library opens neither hole
    for ext in cert.extensions() {
        let (rest, why) = if ext.oid == OID_X509_EXT_BASIC_CONSTRAINTS {
            (
                BasicConstraints::from_der(ext.value).map(|(rest, _)| rest),
                "basicConstraints cannot be read",
            )
        } else if ext.oid == OID_X509_EXT_KEY_USAGE {
            (KeyUsage::from_der(ext.value).map(|(rest, _)| rest), "keyUsage cannot be read")
        } else {
            continue;
        };
        if !rest.is_ok_and(<[u8]>::is_empty) {
            return Some(why);
        }
    }
    match cert.basic_constraints() {
        Ok(Some(constraints)) if !constraints.value.ca => return Some("basicConstraints is not CA:TRUE"),
        Ok(_) => {}
        Err(_) => return Some("basicConstraints cannot be read"),
    }
    match cert.key_usage() {
        Ok(Some(usage)) if !usage.value.key_cert_sign() => Some("keyUsage lacks keyCertSign"),
        Ok(_) => None,
        Err(_) => Some("keyUsage cannot be read"),
    }
}

/// A reason for a PEM error, without the text that caused it (the error's
/// own message can quote a line of the value).
fn pem_error_reason(e: &PemError) -> &'static str {
    match e {
        PemError::MissingSectionEnd { .. } => "a certificate block has no end line",
        PemError::IllegalSectionStart { .. } => "a block's start line is malformed",
        PemError::Base64Decode(_) => "a certificate block is not valid base64",
        PemError::SectionTooLarge => "a certificate block is too large",
        _ => "the value is not readable PEM",
    }
}

/// The store the simulator verifier trusts under the browser rule: the
/// anchors as `extra_authorities` parsed them (RootCertStore::add would only
/// parse them again), with their path length limits and their dates.
fn extra_store(described: &ExtraAnchors) -> ExtraStore {
    ExtraStore {
        roots: RootCertStore {
            roots: described.anchors.iter().map(|a| a.anchor.clone()).collect(),
        },
        path_len: described.anchors.iter().map(|a| a.path_len).collect(),
        validity: described.anchors.iter().map(|a| a.validity).collect(),
        counted_at: None,
    }
}

/// Installs the extra trust anchors of `pem` (`proxy.extra_ca_pem`) for the
/// simulator clients. Called once at startup, before the first simulator
/// client: once that client has built the verifier, or after a first call,
/// it only logs a warning (a change applies at the next start). A value that
/// cannot be used is logged and ignored; it never stops the viewer.
pub fn install_extra_anchors(pem: &str) {
    install_with_value(&EXTRA, &EXTRA_VALUE, pem, UnixTime::now());
}

/// `install_into`, keeping in `value` the text an install that gave the
/// verifier an anchor was read from. Not for a value that gave none, nor for
/// an install that came too late: the verifier trusts nothing of those.
fn install_with_value(slot: &OnceLock<ExtraStore>, value: &OnceLock<String>, pem: &str, now: UnixTime) {
    if install_into(slot, pem, now) && slot.get().is_some_and(|installed| !installed.is_empty()) {
        let _ = value.set(pem.to_owned());
    }
}

/// The value whose anchors this process trusts (`describe_extra_anchors`
/// lists them), empty when it installed none: what `install_extra_anchors`
/// was given at startup, whatever the settings hold since. The Preferences
/// show it when the two differ (anchors removed in this session, or a
/// settings file that could not be read after the install), so that an
/// authority in use is never out of sight.
pub fn installed_extra_anchors() -> &'static str {
    EXTRA_VALUE.get().map_or("", String::as_str)
}

/// `install_extra_anchors` on a given slot; whether it was installed.
fn install_into(slot: &OnceLock<ExtraStore>, pem: &str, now: UnixTime) -> bool {
    let kept = extra_authorities(pem, now);
    let store = ExtraStore {
        counted_at: Some(now),
        ..extra_store(&kept)
    };
    if slot.set(store).is_err() {
        log::warn!("simulator TLS: extra trust anchors not installed: the simulator client was already set up");
        return false;
    }
    for (level, line) in install_report(&kept, now) {
        log::log!(level, "{line}");
    }
    true
}

/// The log lines of an install at `now`: each authority kept, in or out of
/// its dates, each entry ignored, and what the setting costs: every
/// authority kept, and how many of them are within their dates now (the
/// others are trusted only once they are: the verifier checks the dates at
/// each connection).
fn install_report(kept: &ExtraAnchors, now: UnixTime) -> Vec<(log::Level, String)> {
    let mut lines = Vec::new();
    let mut active = 0usize;
    for anchor in &kept.anchors {
        let named = format!("{}, SHA-256 {}", anchor.subject, anchor.sha256);
        match anchor.validity.outside(now) {
            None => {
                active += 1;
                lines.push((log::Level::Info, format!("simulator TLS: extra trust anchor loaded: {named}")));
            }
            Some(why) => lines.push((
                log::Level::Warn,
                format!("simulator TLS: extra trust anchor not valid now ({why}): {named}; kept, and trusted only while within its dates"),
            )),
        }
    }
    for refusal in &kept.refused {
        lines.push((
            log::Level::Warn,
            format!("simulator TLS: extra trust anchor ignored: {}", refusal.reason),
        ));
    }
    if !kept.anchors.is_empty() {
        // one line a session that says what the setting costs, apart from
        // the per-anchor lines above; also when none is within its dates
        // now, since one may become valid during the session
        lines.push((
            log::Level::Warn,
            format!(
                "simulator TLS: {} extra trust anchor(s) installed ({active} within their dates now) (proxy.extra_ca_pem); whoever holds them can read simulator traffic and answer in the simulator's place",
                kept.anchors.len()
            ),
        ));
    }
    lines
}

/// Uppercase hexadecimal pairs joined by colons.
fn fingerprint(der: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(der).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

/// "CN=…, O=…, OU=…" of a certificate's subject; other attributes are left
/// out. A name x509-parser cannot read as text (it reads the UTF-8,
/// printable, IA5 and numeric strings) gives `Unreadable`: the bytes come
/// from a file the user (or another program) wrote.
fn subject_of(cert: &X509Certificate<'_>) -> AnchorSubject {
    let name = cert.subject();
    let mut parts = Vec::new();
    let read = push_attributes(&mut parts, "CN", name.iter_common_name())
        && push_attributes(&mut parts, "O", name.iter_organization())
        && push_attributes(&mut parts, "OU", name.iter_organizational_unit());
    if !read {
        return AnchorSubject::Unreadable;
    }
    if parts.is_empty() {
        return AnchorSubject::NoName;
    }
    let text: String = parts.join(", ").chars().filter(|&c| shown(c)).collect();
    if text.chars().count() > SUBJECT_MAX_CHARS {
        let mut cut: String = text.chars().take(SUBJECT_MAX_CHARS).collect();
        cut.push('…');
        AnchorSubject::Named(cut)
    } else {
        AnchorSubject::Named(text)
    }
}

/// Adds "key=value" for each attribute; false when one is not text.
fn push_attributes<'a>(parts: &mut Vec<String>, key: &str, attributes: impl Iterator<Item = &'a AttributeTypeAndValue<'a>>) -> bool {
    for attribute in attributes {
        let Ok(value) = attribute.as_str() else {
            return false;
        };
        parts.push(format!("{key}={value}"));
    }
    true
}

/// Whether a character of a subject is shown: control characters, and the
/// invisible ones that could hide or reorder text in the log or the
/// Preferences (soft hyphen, bidi marks and overrides, zero-width
/// characters, line and paragraph separators, word joiners and invisible
/// operators, the byte order mark, interlinear annotations, the blank Hangul
/// fillers, the combining grapheme joiner, variation selectors and tags),
/// are dropped.
fn shown(c: char) -> bool {
    !c.is_control()
        && !matches!(
            c,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{061C}'
                | '\u{115F}'
                | '\u{1160}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E007F}'
                | '\u{E0100}'..='\u{E01EF}'
        )
}

/// Linden Lab's authority alone, and the public roots with the rest of the
/// bundle (trusted as before, but under the public rule now).
fn bundled_roots() -> (RootCertStore, RootCertStore) {
    let mut linden = RootCertStore::empty();
    let mut public = RootCertStore::empty();
    for cert in webpki_root_certs::TLS_SERVER_ROOT_CERTS {
        if public.add(cert.clone()).is_err() {
            log::debug!("simulator TLS: a public root was not usable");
        }
    }
    for cert in CertificateDer::pem_slice_iter(LINDEN_BUNDLE).flatten() {
        let is_linden = webpki::anchor_from_trusted_cert(&cert).is_ok_and(|anchor| contains(anchor.subject.as_ref(), LINDEN_AUTHORITY));
        // Only Linden's authority is shipped now; the public store stays a
        // safety net for a certificate added later, which is checked for
        // validity by the bundle test. Never widen the public roots here.
        let store = if is_linden { &mut linden } else { &mut public };
        if store.add(cert).is_err() {
            log::warn!("simulator TLS: a certificate of lindenlab.pem was not usable");
        }
    }
    if linden.is_empty() {
        log::warn!("simulator TLS: Linden Lab's authority missing from lindenlab.pem");
    }
    (linden, public)
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// Which rule accepted a certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Accepted {
    /// Signed by Linden Lab's authority (any name, as the Legacy Viewer).
    LindenAuthority,
    /// A public chain, valid for the host asked for.
    PublicName,
    /// A public chain for another Linden name, on a Linden host.
    LindenName,
    /// A chain to an extra trust anchor, valid for the host asked for.
    ExtraAnchor,
}

impl Accepted {
    fn label(self) -> &'static str {
        match self {
            Accepted::LindenAuthority => "Linden Lab authority",
            Accepted::PublicName => "public authority, host name checked",
            Accepted::LindenName => "public authority, certificate of another Linden name",
            Accepted::ExtraAnchor => "extra trust anchor, host name checked",
        }
    }
}

#[derive(Debug)]
pub(crate) struct SimulatorVerifier {
    linden: RootCertStore,
    public: RootCertStore,
    /// The user's extra anchors: the browser rule only, never Linden's.
    extra: ExtraStore,
    algorithms: WebPkiSupportedAlgorithms,
    /// (host, rule or reason) already logged
    seen: Mutex<HashSet<(String, String)>>,
}

impl SimulatorVerifier {
    pub(crate) fn new(linden: RootCertStore, public: RootCertStore, extra: ExtraStore, algorithms: WebPkiSupportedAlgorithms) -> Self {
        SimulatorVerifier {
            linden,
            public,
            extra,
            algorithms,
            seen: Mutex::new(HashSet::new()),
        }
    }

    /// The rule that accepts `end_entity` for `server_name`, or the error.
    pub(crate) fn decide(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        now: UnixTime,
    ) -> Result<Accepted, Error> {
        let cert = ParsedCertificate::try_from(end_entity)?;
        let signed_by = |roots: &RootCertStore| {
            rustls::client::verify_server_cert_signed_by_trust_anchor(&cert, roots, intermediates, now, self.algorithms.all)
        };
        if !self.linden.is_empty() && signed_by(&self.linden).is_ok() {
            return Ok(Accepted::LindenAuthority);
        }
        // An extra anchor accepts the exact name only: the Linden-name
        // tolerance below rests on who can get a public certificate, which
        // says nothing of a local authority. It only ever widens trust: a
        // chain that also reaches a public root still gets the public rules
        // (a user may paste a whole public bundle).
        let mut extra_error = None;
        if !self.extra.is_empty() {
            match self.extra_chain(&cert, end_entity, intermediates, now) {
                Ok(()) => match rustls::client::verify_server_name(&cert, server_name) {
                    Ok(()) => return Ok(Accepted::ExtraAnchor),
                    Err(e) => extra_error = Some(e),
                },
                // not a chain to an extra anchor: the public rules decide
                Err(Error::InvalidCertificate(CertificateError::UnknownIssuer)) => {}
                // a chain to one that fails for another reason (expired, a
                // bad signature...): that reason, not "unknown issuer"
                Err(e) => extra_error = Some(e),
            }
        }
        if let Err(public_error) = signed_by(&self.public) {
            return Err(extra_error.unwrap_or(public_error));
        }
        let name_error = match rustls::client::verify_server_name(&cert, server_name) {
            Ok(()) => return Ok(Accepted::PublicName),
            Err(e) => e,
        };
        let linden_host = matches!(server_name, ServerName::DnsName(host) if is_linden_host(host.as_ref()));
        if linden_host
            && cert_names(end_entity)
                .iter()
                .any(|name| is_linden_host(name.trim_start_matches("*.")))
        {
            return Ok(Accepted::LindenName);
        }
        Err(name_error)
    }

    /// Whether `cert` chains to an extra anchor, with what webpki does not
    /// check for an anchor checked on the path it finds: the anchor's dates
    /// at `now` (`ExtraStore::usable_at`), and its own pathLenConstraint
    /// (`ExtraStore::path_limit_at`; webpki enforces the intermediates' own
    /// only). RFC 5280 reading: N
    /// intermediates at most, self-issued ones left out, 0 meaning the anchor
    /// signs the server's certificate itself (stricter than the Second Life
    /// viewer and Firestorm, which treat 0 as unlimited). A path refused here
    /// is not the only one webpki tries: another path to another anchor may
    /// still do.
    fn extra_chain(
        &self,
        cert: &ParsedCertificate<'_>,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<(), Error> {
        rustls::client::verify_server_cert_signed_by_trust_anchor(cert, &self.extra.roots, intermediates, now, self.algorithms.all)?;
        let end_entity =
            webpki::EndEntityCert::try_from(end_entity).map_err(|_| Error::InvalidCertificate(CertificateError::BadEncoding))?;
        let anchor_allows = |path: &webpki::VerifiedPath<'_>| {
            self.extra.usable_at(path.anchor(), now)?;
            // RFC 5280 6.1.4(l): a self-issued intermediate (its subject is
            // its issuer, as in a key rollover) does not count
            let counted = path.intermediate_certificates().filter(|c| c.subject() != c.issuer()).count();
            match self.extra.path_limit_at(path.anchor(), now) {
                Some(limit) if counted > limit as usize => Err(webpki::Error::PathLenConstraintViolated),
                _ => Ok(()),
            }
        };
        end_entity
            .verify_for_usage(
                self.algorithms.all,
                &self.extra.roots.roots,
                intermediates,
                now,
                webpki::KeyUsage::server_auth(),
                None,
                Some(&anchor_allows),
            )
            .map(|_| ())
            .map_err(webpki_error)
    }

    /// Log `what` for `host` the first time only.
    fn log_once(&self, host: &str, what: &str, refused: bool, names: impl FnOnce() -> String) {
        let mut seen = self.seen.lock();
        if seen.len() >= SEEN_MAX {
            seen.clear();
        }
        if seen.insert((host.to_owned(), what.to_owned())) {
            if refused {
                log::warn!("simulator TLS: {host} refused ({what}); certificate names: {}", names());
            } else {
                log::info!("simulator TLS: {host} accepted ({what})");
            }
        }
    }
}

/// The DNS names a certificate holds, for the log and the Linden-name rule
/// (never to check a host name: verify_server_name does that).
fn cert_names(end_entity: &CertificateDer<'_>) -> Vec<String> {
    webpki::EndEntityCert::try_from(end_entity)
        .map(|cert| cert.valid_dns_names().map(str::to_owned).collect())
        .unwrap_or_default()
}

fn host_of(server_name: &ServerName<'_>) -> String {
    match server_name {
        ServerName::DnsName(host) => host.as_ref().to_owned(),
        ServerName::IpAddress(ip) => format!("{:?}", std::net::IpAddr::from(*ip)),
        _ => "(unknown host)".to_owned(),
    }
}

impl ServerCertVerifier for SimulatorVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let host = host_of(server_name);
        match self.decide(end_entity, intermediates, server_name, now) {
            Ok(rule) => {
                self.log_once(&host, rule.label(), false, String::new);
                Ok(ServerCertVerified::assertion())
            }
            Err(e) => {
                let reason = match &e {
                    Error::InvalidCertificate(CertificateError::NotValidForName)
                    | Error::InvalidCertificate(CertificateError::NotValidForNameContext { .. }) => {
                        "certificate not valid for this host".to_owned()
                    }
                    other => other.to_string(),
                };
                self.log_once(&host, &reason, true, || {
                    let names = cert_names(end_entity);
                    if names.is_empty() { "none".to_owned() } else { names.join(", ") }
                });
                Err(e)
            }
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, DistinguishedName, DnType, DnValue, IsCa, KeyPair, KeyUsagePurpose};

    struct Ca {
        issuer: CertifiedIssuer<'static, KeyPair>,
    }

    impl Ca {
        fn new(name: &str) -> Ca {
            let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
            params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            params.distinguished_name.push(DnType::CommonName, name);
            Ca {
                issuer: CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap(),
            }
        }

        fn store(&self) -> RootCertStore {
            let mut store = RootCertStore::empty();
            store.add(self.issuer.der().clone()).unwrap();
            store
        }

        fn leaf(&self, names: &[&str]) -> CertificateDer<'static> {
            let params = CertificateParams::new(names.iter().map(|n| n.to_string()).collect::<Vec<_>>()).unwrap();
            params.signed_by(&KeyPair::generate().unwrap(), &self.issuer).unwrap().der().clone()
        }

        /// A leaf valid between two dates only.
        fn leaf_between(&self, names: &[&str], from: (i32, u8, u8), to: (i32, u8, u8)) -> CertificateDer<'static> {
            let mut params = CertificateParams::new(names.iter().map(|n| n.to_string()).collect::<Vec<_>>()).unwrap();
            params.not_before = rcgen::date_time_ymd(from.0, from.1, from.2);
            params.not_after = rcgen::date_time_ymd(to.0, to.1, to.2);
            params.signed_by(&KeyPair::generate().unwrap(), &self.issuer).unwrap().der().clone()
        }
    }

    struct Setup {
        linden: Ca,
        public: Ca,
        verifier: SimulatorVerifier,
    }

    fn setup() -> Setup {
        let linden = Ca::new("Test Linden authority");
        let public = Ca::new("Test public authority");
        let verifier = SimulatorVerifier::new(
            linden.store(),
            public.store(),
            ExtraStore::default(),
            provider().signature_verification_algorithms,
        );
        Setup { linden, public, verifier }
    }

    fn decide(s: &Setup, leaf: &CertificateDer<'_>, host: &str) -> Result<Accepted, Error> {
        let name = ServerName::try_from(host.to_owned()).unwrap();
        s.verifier.decide(leaf, &[], &name, UnixTime::now())
    }

    #[test]
    fn linden_authority_needs_no_matching_name() {
        let s = setup();
        let leaf = s.linden.leaf(&["simhost.internal"]);
        assert_eq!(decide(&s, &leaf, "simhost-0a1b.agni.secondlife.io"), Ok(Accepted::LindenAuthority));
        // as the Legacy Viewer: Linden's authority is trusted for any host
        assert_eq!(decide(&s, &leaf, "grid.example"), Ok(Accepted::LindenAuthority));
    }

    #[test]
    fn a_public_certificate_of_another_domain_is_refused() {
        let s = setup();
        let leaf = s.public.leaf(&["attacker.example"]);
        assert!(decide(&s, &leaf, "simhost-0a1b.agni.secondlife.io").is_err());
        assert!(decide(&s, &leaf, "asset-cdn.glb.agni.lindenlab.com").is_err());
        // a name that only ends like a Linden domain is not one
        let leaf = s.public.leaf(&["secondlife.io.attacker.example", "attacker-secondlife.io"]);
        assert!(decide(&s, &leaf, "simhost-0a1b.agni.secondlife.io").is_err());
    }

    #[test]
    fn a_public_certificate_of_the_host_is_accepted() {
        let s = setup();
        let leaf = s.public.leaf(&["asset-cdn.glb.agni.lindenlab.com"]);
        assert_eq!(decide(&s, &leaf, "asset-cdn.glb.agni.lindenlab.com"), Ok(Accepted::PublicName));
        let leaf = s.public.leaf(&["*.agni.secondlife.io"]);
        assert_eq!(decide(&s, &leaf, "simhost-0a1b.agni.secondlife.io"), Ok(Accepted::PublicName));
    }

    #[test]
    fn a_linden_host_may_present_another_linden_name() {
        let s = setup();
        // a wildcard one level too high: not valid for the host, but Linden's
        let leaf = s.public.leaf(&["*.secondlife.io"]);
        assert_eq!(decide(&s, &leaf, "simhost-0a1b.agni.secondlife.io"), Ok(Accepted::LindenName));
        let leaf = s.public.leaf(&["map.secondlife.com"]);
        assert_eq!(decide(&s, &leaf, "slm-assets.secondlife.com"), Ok(Accepted::LindenName));
        // never for a host outside Linden's domains
        assert!(decide(&s, &leaf, "grid.example").is_err());
    }

    #[test]
    fn other_grids_get_the_browser_rule() {
        let s = setup();
        let leaf = s.public.leaf(&["sim.grid.example"]);
        assert_eq!(decide(&s, &leaf, "sim.grid.example"), Ok(Accepted::PublicName));
        assert!(decide(&s, &leaf, "other.grid.example").is_err());
    }

    #[test]
    fn an_unknown_authority_is_refused() {
        let s = setup();
        let stranger = Ca::new("Unknown authority");
        let leaf = stranger.leaf(&["simhost-0a1b.agni.secondlife.io"]);
        assert!(decide(&s, &leaf, "simhost-0a1b.agni.secondlife.io").is_err());
    }

    #[test]
    fn the_trait_path_accepts_and_refuses_like_decide() {
        let s = setup();
        let name = ServerName::try_from("simhost-0a1b.agni.secondlife.io").unwrap();
        let good = s.linden.leaf(&["x"]);
        assert!(s.verifier.verify_server_cert(&good, &[], &name, &[], UnixTime::now()).is_ok());
        let bad = s.public.leaf(&["attacker.example"]);
        assert!(s.verifier.verify_server_cert(&bad, &[], &name, &[], UnixTime::now()).is_err());
    }

    #[test]
    fn the_bundle_holds_linden_authority_alone_on_the_linden_side() {
        let (linden, public) = bundled_roots();
        assert_eq!(linden.len(), 1);
        assert!(public.len() > 100, "public roots: {}", public.len());
    }

    /// What `lindenlab.pem` may carry: Linden Lab's authority, and nothing
    /// else unless it is current. The authority expired on 2025-04-16 and is
    /// kept on purpose (a trust anchor's validity is not checked, and
    /// simulators still chain to it); every other certificate must not be
    /// expired, nor expire within 90 days. A new certificate is added to this
    /// list deliberately, so that a package that has gone stale fails here
    /// instead of silently widening or weakening the trust store.
    #[test]
    fn the_bundle_holds_one_current_authority() {
        use sha2::{Digest, Sha256};
        use x509_parser::pem::Pem;

        const LINDEN_AUTHORITY: &str = "f75881ca4445891e89086101415e5d922cef1e2010cfef95d2d2d5558c377133";
        const SOON: i64 = 90 * 24 * 3600;

        let pems: Vec<Pem> = Pem::iter_from_buffer(LINDEN_BUNDLE)
            .collect::<Result<_, _>>()
            .expect("lindenlab.pem holds valid PEM blocks");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock is after 1970")
            .as_secs() as i64;
        let mut seen = Vec::new();
        for pem in &pems {
            let cert = pem.parse_x509().expect("a certificate parses");
            let subject = cert.subject().to_string();
            let fingerprint: String = Sha256::digest(&pem.contents).iter().map(|b| format!("{b:02x}")).collect();
            if fingerprint == LINDEN_AUTHORITY {
                assert!(subject.contains("Linden Lab Certificate Authority"), "{subject}");
            } else {
                let not_after = cert.validity().not_after;
                assert!(
                    not_after.timestamp() > now + SOON,
                    "{subject} expires on {not_after}; renew the bundle before it does"
                );
            }
            seen.push(fingerprint);
        }
        assert_eq!(
            seen,
            vec![LINDEN_AUTHORITY.to_owned()],
            "the bundle carries Linden Lab's authority alone; a new certificate goes through this test"
        );
    }

    #[test]
    fn linden_hosts() {
        for host in [
            "secondlife.com",
            "simhost-0a1b.agni.secondlife.io",
            "ASSET-CDN.glb.agni.lindenlab.com",
            "map.secondlife.com.",
        ] {
            assert!(is_linden_host(host), "{host}");
        }
        for host in [
            "secondlife.io.attacker.example",
            "attacker-secondlife.io",
            "notlindenlab.com",
            "example.com",
            "",
        ] {
            assert!(!is_linden_host(host), "{host}");
        }
    }

    #[test]
    fn reqwest_takes_the_configuration() {
        let config = client_config().unwrap();
        assert_eq!(config.alpn_protocols, vec![b"http/1.1".to_vec()]);
        // an unknown preconfigured backend would fail here
        reqwest::Client::builder()
            .no_proxy()
            .tls_backend_preconfigured(config)
            .build()
            .unwrap();
    }

    // Extra trust anchors. The fixtures (sim_tls/fixtures/README.md) are a
    // throwaway local authority, valid from 2026-11-01 to 2036-11-01, and a
    // leaf it signed for one simulator host, valid from 2026-11-01 to
    // 2027-11-01: the tests check them at a fixed time inside that range.

    const EXTRA_CA: &str = include_str!("sim_tls/fixtures/ca.pem");
    const EXTRA_CHAIN: &str = include_str!("sim_tls/fixtures/leaf-chain.pem");
    const FIXTURE_HOST: &str = "simhost-0a1b2c3d4e5f60718.agni.secondlife.io";

    fn at(unix_seconds: u64) -> UnixTime {
        UnixTime::since_unix_epoch(std::time::Duration::from_secs(unix_seconds))
    }

    /// 2027-01-01T00:00:00Z
    fn fixture_now() -> UnixTime {
        at(1_798_761_600)
    }

    /// `describe_extra_anchors` at the fixed time of these tests.
    fn describe(pem: &str) -> ExtraAnchors {
        describe_extra_anchors_at(pem, fixture_now())
    }

    /// The leaf, then the authority.
    fn fixture_chain() -> Vec<CertificateDer<'static>> {
        let chain: Vec<_> = CertificateDer::pem_slice_iter(EXTRA_CHAIN.as_bytes())
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(chain.len(), 2);
        chain
    }

    /// The shipped roots, and `extra_pem` installed as startup would.
    fn fixture_verifier(extra_pem: &str) -> SimulatorVerifier {
        let (linden, public) = bundled_roots();
        let extra = extra_store(&extra_authorities(extra_pem, fixture_now()));
        SimulatorVerifier::new(linden, public, extra, provider().signature_verification_algorithms)
    }

    fn decide_at(verifier: &SimulatorVerifier, chain: &[CertificateDer<'static>], host: &str) -> Result<Accepted, Error> {
        decide_at_time(verifier, chain, host, fixture_now())
    }

    fn decide_at_time(
        verifier: &SimulatorVerifier,
        chain: &[CertificateDer<'static>],
        host: &str,
        now: UnixTime,
    ) -> Result<Accepted, Error> {
        let name = ServerName::try_from(host.to_owned()).unwrap();
        verifier.decide(&chain[0], &chain[1..], &name, now)
    }

    fn not_valid_for_name(result: Result<Accepted, Error>) -> bool {
        matches!(
            result,
            Err(Error::InvalidCertificate(
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. }
            ))
        )
    }

    #[test]
    fn extra_anchor_accepts_the_fixture_for_its_own_host() {
        let verifier = fixture_verifier(EXTRA_CA);
        let chain = fixture_chain();
        // with the authority sent as an intermediate, as a proxy does
        assert_eq!(decide_at(&verifier, &chain, FIXTURE_HOST), Ok(Accepted::ExtraAnchor));
        // and the leaf alone
        assert_eq!(decide_at(&verifier, &chain[..1], FIXTURE_HOST), Ok(Accepted::ExtraAnchor));
    }

    #[test]
    fn extra_anchor_refuses_another_host() {
        let verifier = fixture_verifier(EXTRA_CA);
        let chain = fixture_chain();
        for host in [
            "simhost-ffffffffffffffff0.agni.secondlife.io",
            "grid.example",
            // a Linden host: the public chain's Linden-name tolerance would
            // take a certificate of another Linden name, this rule does not
            "map.secondlife.com",
        ] {
            assert!(not_valid_for_name(decide_at(&verifier, &chain, host)), "{host}");
        }
    }

    #[test]
    fn extra_anchor_refused_with_the_setting_empty() {
        let chain = fixture_chain();
        for value in ["", "  \n\r\n", "# only a comment\n"] {
            assert_eq!(describe(value), ExtraAnchors::default(), "{value:?}");
            let verifier = fixture_verifier(value);
            assert_eq!(
                decide_at(&verifier, &chain, FIXTURE_HOST),
                Err(Error::InvalidCertificate(CertificateError::UnknownIssuer)),
                "{value:?}"
            );
        }
    }

    #[test]
    fn the_web_verifier_refuses_the_chain_the_capability_verifier_accepts() {
        let chain = fixture_chain();
        // the capability verifier, with the anchor installed
        assert_eq!(
            decide_at(&fixture_verifier(EXTRA_CA), &chain, FIXTURE_HOST),
            Ok(Accepted::ExtraAnchor)
        );
        // the one the map tiles, the OpenID cookie and the media probes use:
        // the same rules, no extra store, whatever was installed
        let web = new_web_verifier();
        assert_eq!(
            decide_at(&web, &chain, FIXTURE_HOST),
            Err(Error::InvalidCertificate(CertificateError::UnknownIssuer))
        );
        let name = ServerName::try_from(FIXTURE_HOST).unwrap();
        assert!(web.verify_server_cert(&chain[0], &chain[1..], &name, &[], fixture_now()).is_err());
        // the shipped roots still decide: Linden's authority needs no name
        let (linden, public) = bundled_roots();
        assert!(!linden.is_empty() && public.len() > 100);
        // and the configuration builds a client
        reqwest::Client::builder()
            .no_proxy()
            .tls_backend_preconfigured(web_client_config().unwrap())
            .build()
            .unwrap();
    }

    #[test]
    fn extra_anchor_never_gets_the_linden_rules() {
        // an extra authority that names itself as Linden's own
        let impostor = Ca::new("Linden Lab Certificate Authority");
        let described = describe(&impostor.issuer.pem());
        assert_eq!((described.anchors.len(), described.refused.len()), (1, 0));
        let linden = Ca::new("Test Linden authority");
        let public = Ca::new("Test public authority");
        let verifier = SimulatorVerifier::new(
            linden.store(),
            public.store(),
            extra_store(&described),
            provider().signature_verification_algorithms,
        );
        let leaf = impostor.leaf(&["simhost-0a1b.agni.secondlife.io"]);
        let name = |host: &str| ServerName::try_from(host.to_owned()).unwrap();
        let decide = |leaf: &CertificateDer<'_>, host: &str| verifier.decide(leaf, &[], &name(host), UnixTime::now());
        // no any-name rule of Linden's authority
        assert!(not_valid_for_name(decide(&leaf, "simhost-ffff.agni.secondlife.io")));
        assert!(not_valid_for_name(decide(&leaf, "grid.example")));
        // no Linden-name tolerance either
        let wildcard = impostor.leaf(&["*.secondlife.io"]);
        assert!(not_valid_for_name(decide(&wildcard, "simhost-0a1b.agni.secondlife.io")));
        // only the exact name
        assert_eq!(decide(&leaf, "simhost-0a1b.agni.secondlife.io"), Ok(Accepted::ExtraAnchor));
    }

    #[test]
    fn extra_anchor_comment_lines_around_the_pem_are_ignored() {
        // the fence a companion proxy writes around its block, and a comment
        // of the user's before it
        let value = format!(
            "# my notes\n\
             # ---- companion proxy: added automatically ----\n\
             {EXTRA_CA}\
             # ---- end companion proxy ----\n"
        );
        let described = describe(&value);
        assert_eq!((described.anchors.len(), described.refused.len()), (1, 0), "{described:?}");
        assert_eq!(
            decide_at(&fixture_verifier(&value), &fixture_chain(), FIXTURE_HOST),
            Ok(Accepted::ExtraAnchor)
        );
    }

    #[test]
    fn extra_anchor_fingerprint_and_subject_of_the_fixture() {
        let described = describe(EXTRA_CA);
        assert!(described.refused.is_empty(), "{described:?}");
        let [anchor] = described.anchors.as_slice() else {
            panic!("one anchor expected: {described:?}");
        };
        assert_eq!(
            anchor.subject,
            AnchorSubject::Named("CN=Aurora test local proxy CA, O=Aurora test".into())
        );
        // computed apart from this code (openssl x509 -noout -fingerprint
        // -sha256 on the certificate)
        assert_eq!(
            anchor.sha256,
            "E6:6C:3E:42:A7:81:1A:64:57:22:06:98:B1:16:2B:2B:AC:89:4B:82:26:FA:27:16:97:FF:9D:9B:0A:8C:77:4F"
        );
        // the Debug form names the anchor without dumping the certificate
        let debug = format!("{anchor:?}");
        assert!(
            debug.contains("E6:6C:3E") && !debug.contains("TrustAnchor") && !debug.contains("Der"),
            "{debug}"
        );
    }

    #[test]
    fn extra_anchor_duplicates_are_loaded_once() {
        let described = describe(&format!("{EXTRA_CA}{EXTRA_CA}"));
        assert_eq!((described.anchors.len(), described.refused.len()), (1, 0));
        assert_eq!(extra_store(&described).len(), 1);
    }

    /// Deterministic noise, so a failure can be replayed.
    fn noise(len: usize, mut seed: u64) -> Vec<u8> {
        (0..len)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed.to_le_bytes()[0]
            })
            .collect()
    }

    #[test]
    fn extra_anchor_garbage_is_ignored_without_panicking() {
        use base64::Engine as _;
        let block = |body: &str| format!("-----BEGIN CERTIFICATE-----\n{body}\n-----END CERTIFICATE-----\n");
        let broken_base64 = block("!!!! not base64 @@@@");
        let not_der = block(&base64::engine::general_purpose::STANDARD.encode(noise(600, 7)));
        let oversize = format!("{EXTRA_CA}{}", "#".repeat(EXTRA_MAX_BYTES));
        let many: String = (0..=EXTRA_MAX_ANCHORS)
            .map(|i| Ca::new(&format!("Authority {i}")).issuer.pem())
            .collect();
        // (value, anchors, refused)
        let cases: Vec<(&str, String, usize, usize)> = vec![
            ("text", "not a pem".to_owned(), 0, 1),
            ("broken base64", broken_base64.clone(), 0, 1),
            ("valid then broken", format!("{EXTRA_CA}{broken_base64}"), 1, 1),
            (
                "valid then unterminated",
                format!("{EXTRA_CA}-----BEGIN CERTIFICATE-----\nMIID\n"),
                1,
                1,
            ),
            ("not a certificate", not_der, 0, 1),
            ("oversize", oversize, 0, 1),
            ("17 certificates", many, EXTRA_MAX_ANCHORS, 1),
        ];
        for (what, value, anchors, refused) in cases {
            let described = describe(&value);
            assert_eq!(
                (described.anchors.len(), described.refused.len()),
                (anchors, refused),
                "{what}: {described:?}"
            );
            assert_eq!(extra_store(&described).len(), anchors, "{what}");
            // one entry each: no summary line in these
            assert_eq!(described.refused_entries(), refused, "{what}");
            // the reasons never repeat the value
            for refusal in &described.refused {
                let reason = &refusal.reason;
                assert!(!reason.contains("not base64") && !reason.contains("MII"), "{what}: {reason}");
            }
        }
        assert_eq!(describe("not a pem").refused[0].reason, "no certificate found");
        // whatever noise holds, it is described without a panic
        for seed in 1..64 {
            let described = describe(&String::from_utf8_lossy(&noise(4096, seed)));
            extra_store(&described);
            let described = describe(&block(&String::from_utf8_lossy(&noise(512, seed))));
            assert!(described.anchors.is_empty());
        }
    }

    #[test]
    fn extra_anchor_blocks_that_are_not_certificates_are_no_refused_certificates() {
        let key = "-----BEGIN PRIVATE KEY-----\n!!!! broken @@@@\n-----END PRIVATE KEY-----\n";
        let unterminated_key = "-----BEGIN PRIVATE KEY-----\nMIIE\n";
        let request = "-----BEGIN CERTIFICATE REQUEST-----\n!!!!\n-----END CERTIFICATE REQUEST-----\n";
        for other in [key, unterminated_key, request] {
            // before and after the certificate: it loads, nothing is refused
            for value in [format!("{other}{EXTRA_CA}"), format!("{EXTRA_CA}{other}")] {
                let described = describe(&value);
                assert_eq!((described.anchors.len(), described.refused_entries()), (1, 0), "{described:?}");
            }
        }
        // a value with no certificate in it says so once
        let described = describe(key);
        assert_eq!((described.anchors.len(), described.refused_entries()), (0, 1));
        assert_eq!(described.refused[0].reason, "no certificate found");
        // blocks of another kind past the limit are not ignored certificates
        let keys = key.repeat(EXTRA_MAX_BLOCKS + 10);
        let described = describe(&keys);
        assert_eq!(described.refused_entries(), 1);
        assert_eq!(described.refused[0].reason, "no certificate found");
        // certificates past it are
        let value = format!("{}{EXTRA_CA}{EXTRA_CA}", key.repeat(EXTRA_MAX_BLOCKS));
        let described = describe(&value);
        assert!(described.anchors.is_empty());
        assert_eq!(described.refused_entries(), 2, "{described:?}");
        assert_eq!(
            described.refused[0].reason,
            format!("more than {EXTRA_MAX_BLOCKS} blocks: the rest ignored")
        );
    }

    /// A self-signed certificate, for the authority rules: the subject is
    /// "CN=<name>", `configure` sets what else the certificate carries.
    fn self_signed_pem(name: &str, configure: impl FnOnce(&mut CertificateParams)) -> String {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.distinguished_name = DistinguishedName::new();
        params.distinguished_name.push(DnType::CommonName, name);
        configure(&mut params);
        params.self_signed(&KeyPair::generate().unwrap()).unwrap().pem()
    }

    #[test]
    fn extra_anchor_authority_rule() {
        // CA:TRUE, with or without a key usage that allows signing
        let ca = self_signed_pem("Test CA", |p| p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained));
        let ca_usage = self_signed_pem("Test CA with usage", |p| {
            p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        });
        // neither extension (the old version 1 certificates carry none)
        let bare = self_signed_pem("Test bare certificate", |_| {});
        let described = describe(&format!("{ca}{ca_usage}{bare}"));
        assert_eq!((described.anchors.len(), described.refused_entries()), (3, 0), "{described:?}");

        // basicConstraints present and not CA:TRUE
        let not_ca = self_signed_pem("Test leaf", |p| p.is_ca = IsCa::ExplicitNoCa);
        // keyUsage present without keyCertSign, even for a CA
        let no_sign = self_signed_pem("Test CA without keyCertSign", |p| {
            p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            p.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        });
        // and a certificate with a key usage only
        let usage_only = self_signed_pem("Test key usage only", |p| p.key_usages = vec![KeyUsagePurpose::DigitalSignature]);
        for (pem, name, why) in [
            (&not_ca, "Test leaf", "basicConstraints is not CA:TRUE"),
            (&no_sign, "Test CA without keyCertSign", "keyUsage lacks keyCertSign"),
            (&usage_only, "Test key usage only", "keyUsage lacks keyCertSign"),
        ] {
            let described = describe(pem);
            assert!(described.anchors.is_empty(), "{name}: {described:?}");
            assert_eq!(described.refused_entries(), 1, "{name}");
            // logged with the subject, the fingerprint and the reason,
            // never the certificate
            let reason = &described.refused[0].reason;
            assert!(reason.contains(&format!("CN={name}")) && reason.contains(why), "{reason}");
            assert!(reason.contains("SHA-256 ") && reason.contains(':'), "{reason}");
            assert!(!reason.contains("MII") && !reason.contains("CERTIFICATE"), "{reason}");
        }
        // one refused among others: the others load
        let described = describe(&format!("{not_ca}{EXTRA_CA}{no_sign}"));
        assert_eq!((described.anchors.len(), described.refused_entries()), (1, 2), "{described:?}");
        // the authority among the refused ones serves as before
        let verifier = {
            let (linden, public) = bundled_roots();
            SimulatorVerifier::new(
                linden,
                public,
                extra_store(&described),
                provider().signature_verification_algorithms,
            )
        };
        assert_eq!(decide_at(&verifier, &fixture_chain(), FIXTURE_HOST), Ok(Accepted::ExtraAnchor));
    }

    #[test]
    fn extra_anchor_outside_its_validity_is_refused() {
        let at_dates = |from: (i32, u8, u8), to: (i32, u8, u8)| {
            self_signed_pem("Test dated CA", |p| {
                p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
                p.not_before = rcgen::date_time_ymd(from.0, from.1, from.2);
                p.not_after = rcgen::date_time_ymd(to.0, to.1, to.2);
            })
        };
        // fixed time: 2027-01-01
        for (pem, why) in [
            (at_dates((2019, 1, 1), (2020, 1, 1)), "has expired"),
            (at_dates((2040, 1, 1), (2041, 1, 1)), "is not valid yet"),
        ] {
            let described = describe(&pem);
            assert!(described.anchors.is_empty(), "{described:?}");
            assert_eq!(described.refused_entries(), 1);
            let reason = &described.refused[0].reason;
            assert!(
                reason.starts_with("CN=Test dated CA (SHA-256 ") && reason.ends_with(why),
                "{reason}"
            );
        }
        // valid then: loaded
        let valid = at_dates((2026, 1, 1), (2030, 1, 1));
        assert_eq!(describe(&valid).anchors.len(), 1);
        // the same certificate is refused once its end has passed
        let later = describe_extra_anchors_at(&valid, at(1_956_528_000)); // 2031-12-31
        assert!(later.anchors.is_empty());
        assert!(later.refused[0].reason.ends_with("has expired"));
        // the fixture authority is valid on the test's date
        assert_eq!(describe(EXTRA_CA).anchors.len(), 1);
        // and a value with an expired one among others loads the others
        let mixed = format!("{}{EXTRA_CA}", at_dates((2019, 1, 1), (2020, 1, 1)));
        let described = describe(&mixed);
        assert_eq!((described.anchors.len(), described.refused_entries()), (1, 1));
    }

    /// A self-signed root authority with a path length limit, or none.
    fn root_issuer(path_len: Option<u8>, key: KeyPair) -> CertifiedIssuer<'static, KeyPair> {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.distinguished_name.push(DnType::CommonName, "Test path length root");
        params.is_ca = IsCa::Ca(path_len.map_or(BasicConstraints::Unconstrained, BasicConstraints::Constrained));
        CertifiedIssuer::self_signed(params, key).unwrap()
    }

    /// What `chain_from` built below a root.
    struct Below {
        /// The intermediate authorities, the root's child first.
        intermediate_pems: Vec<String>,
        /// The leaf for "sim.grid.example", then the intermediates.
        chain: Vec<CertificateDer<'static>>,
    }

    /// `intermediates` intermediate authorities below `root`, and a leaf at
    /// the bottom. With `self_issued`, the first intermediate has the root's
    /// own name (a key rollover) and another key.
    fn chain_from(root: CertifiedIssuer<'static, KeyPair>, intermediates: usize, self_issued: bool) -> Below {
        let mut chain = Vec::new();
        let mut intermediate_pems = Vec::new();
        let mut last = root;
        for n in 0..intermediates {
            let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
            let name = if self_issued && n == 0 {
                "Test path length root".to_owned()
            } else {
                format!("Test intermediate {n}")
            };
            params.distinguished_name.push(DnType::CommonName, name);
            params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            let next = CertifiedIssuer::signed_by(params, KeyPair::generate().unwrap(), &last).unwrap();
            chain.push(next.der().clone());
            intermediate_pems.push(next.pem());
            last = next;
        }
        let params = CertificateParams::new(vec!["sim.grid.example".to_owned()]).unwrap();
        let leaf = params.signed_by(&KeyPair::generate().unwrap(), &last).unwrap().der().clone();
        chain.insert(0, leaf);
        Below { intermediate_pems, chain }
    }

    /// The verdict on `chain` for the host, with `extra_pem` as extra anchors.
    fn verdict(extra_pem: &str, chain: &[CertificateDer<'static>]) -> Result<Accepted, Error> {
        verdict_at(extra_pem, chain, fixture_now())
    }

    /// `verdict` at `now`, the anchors installed as startup would.
    fn verdict_at(extra_pem: &str, chain: &[CertificateDer<'static>], now: UnixTime) -> Result<Accepted, Error> {
        let verifier = SimulatorVerifier::new(
            Ca::new("Test Linden authority").store(),
            Ca::new("Test public authority").store(),
            extra_store(&extra_authorities(extra_pem, now)),
            provider().signature_verification_algorithms,
        );
        decide_at_time(&verifier, chain, "sim.grid.example", now)
    }

    /// Refused because of the anchor's path length, not another reason.
    fn path_len_exceeded(result: Result<Accepted, Error>) -> bool {
        matches!(result, Err(Error::InvalidCertificate(CertificateError::Other(e))) if e.to_string().contains("pathLenConstraint"))
    }

    #[test]
    fn extra_anchor_path_length_of_the_anchor_is_enforced() {
        let outcome = |root_path_len: Option<u8>, intermediates: usize| {
            let root = root_issuer(root_path_len, KeyPair::generate().unwrap());
            let root_pem = root.pem();
            verdict(&root_pem, &chain_from(root, intermediates, false).chain)
        };
        // RFC 5280: N intermediates at most, 0 means the anchor signs the leaf
        assert_eq!(outcome(Some(0), 0), Ok(Accepted::ExtraAnchor));
        assert!(path_len_exceeded(outcome(Some(0), 1)));
        assert_eq!(outcome(Some(1), 1), Ok(Accepted::ExtraAnchor));
        assert!(path_len_exceeded(outcome(Some(1), 2)));
        // no limit: as many as webpki takes
        assert_eq!(outcome(None, 0), Ok(Accepted::ExtraAnchor));
        assert_eq!(outcome(None, 2), Ok(Accepted::ExtraAnchor));
        // the limit is the anchor's own
        let root = root_issuer(Some(0), KeyPair::generate().unwrap());
        let other_root = root_issuer(None, KeyPair::generate().unwrap());
        let both = format!("{}{}", root.pem(), other_root.pem());
        // The unconstrained anchor shares the subject but not the key, so
        // webpki also tries it for this chain and its signature check fails.
        // webpki keeps the most specific of the errors it met, by a fixed
        // rank (Error::rank in rustls-webpki 0.103.17): a bad signature
        // outranks a path length error, so the reason named here is
        // BadSignature, not the length error that `outcome(Some(0), 1)`
        // gives for this root alone. Either way the
        // chain is refused, and only an error of those two kinds is right:
        // the other anchor does not lift the limit of the root that signed.
        let refused = verdict(&both, &chain_from(root, 1, false).chain);
        assert!(
            path_len_exceeded(refused.clone()) || refused == Err(Error::InvalidCertificate(CertificateError::BadSignature)),
            "{refused:?}"
        );
        // while a chain under the unconstrained one is taken
        assert_eq!(verdict(&both, &chain_from(other_root, 1, false).chain), Ok(Accepted::ExtraAnchor));
    }

    #[test]
    fn extra_anchor_path_length_leaves_self_issued_intermediates_out() {
        // RFC 5280 6.1.4(l): a key rollover under a root with a limit of 0
        let root = root_issuer(Some(0), KeyPair::generate().unwrap());
        let root_pem = root.pem();
        let below = chain_from(root, 1, true);
        assert_eq!(verdict(&root_pem, &below.chain), Ok(Accepted::ExtraAnchor));
        // one that is not self-issued still counts
        let root = root_issuer(Some(0), KeyPair::generate().unwrap());
        let root_pem = root.pem();
        assert!(path_len_exceeded(verdict(&root_pem, &chain_from(root, 1, false).chain)));
        // and a limit of 1 takes a rollover and one more
        let root = root_issuer(Some(1), KeyPair::generate().unwrap());
        let root_pem = root.pem();
        assert_eq!(verdict(&root_pem, &chain_from(root, 2, true).chain), Ok(Accepted::ExtraAnchor));
    }

    #[test]
    fn extra_anchor_path_length_of_duplicate_anchors_is_the_strictest() {
        // three certificates of one subject and one key: webpki sees one
        // anchor
        let key = KeyPair::generate().unwrap();
        let copy = || KeyPair::from_pem(&key.serialize_pem()).unwrap();
        let limit = |values: &[Option<u8>]| {
            let pem: String = values.iter().map(|v| root_issuer(*v, copy()).pem()).collect();
            let described = describe(&pem);
            assert_eq!(described.anchors.len(), values.len(), "{described:?}");
            let store = extra_store(&described);
            // the same through whichever copy webpki reaches the chain
            let limits: Vec<_> = store.roots.roots.iter().map(|a| store.path_limit_at(a, fixture_now())).collect();
            assert!(limits.iter().all(|l| *l == limits[0]), "{limits:?}");
            limits[0]
        };
        assert_eq!(limit(&[Some(2), None, Some(0)]), Some(0));
        assert_eq!(limit(&[Some(0), Some(2)]), Some(0));
        assert_eq!(limit(&[None, Some(1)]), Some(1));
        assert_eq!(limit(&[Some(1), None]), Some(1));
        assert_eq!(limit(&[None, None]), None);
        // and the chain is judged by it, in whichever order they were pasted
        let strict = root_issuer(Some(0), copy());
        let strict_pem = strict.pem();
        let loose_pem = root_issuer(None, copy()).pem();
        let chain = chain_from(strict, 1, false).chain;
        assert!(path_len_exceeded(verdict(&format!("{strict_pem}{loose_pem}"), &chain)));
        assert!(path_len_exceeded(verdict(&format!("{loose_pem}{strict_pem}"), &chain)));
        assert_eq!(verdict(&loose_pem, &chain), Ok(Accepted::ExtraAnchor));
    }

    #[test]
    fn extra_anchor_a_path_refused_for_one_anchor_can_succeed_through_another() {
        // the root, which allows no intermediate, and its intermediate, both
        // pasted as anchors
        let root = root_issuer(Some(0), KeyPair::generate().unwrap());
        let root_pem = root.pem();
        let below = chain_from(root, 1, false);
        let value = format!("{root_pem}{}", below.intermediate_pems[0]);
        // the root alone refuses the chain through the intermediate
        assert!(path_len_exceeded(verdict(&root_pem, &below.chain)));
        // the leaf with the intermediate: the intermediate is an anchor too
        assert_eq!(verdict(&value, &below.chain), Ok(Accepted::ExtraAnchor));
        // the leaf alone
        assert_eq!(verdict(&value, &below.chain[..1]), Ok(Accepted::ExtraAnchor));
    }

    #[test]
    fn extra_anchor_a_refused_leaf_is_no_anchor_for_its_host() {
        // a server certificate pasted as an anchor (CA:FALSE) would make
        // itself valid for its own name only; the rule keeps it out
        let ca = Ca::new("Test local authority");
        let leaf_pem = {
            let mut params = CertificateParams::new(vec!["sim.grid.example".to_owned()]).unwrap();
            params.is_ca = IsCa::ExplicitNoCa;
            params.self_signed(&KeyPair::generate().unwrap()).unwrap()
        };
        let described = describe(&leaf_pem.pem());
        assert!(described.anchors.is_empty());
        assert_eq!(described.refused_entries(), 1);
        let verifier = SimulatorVerifier::new(
            ca.store(),
            ca.store(),
            extra_store(&described),
            provider().signature_verification_algorithms,
        );
        let name = ServerName::try_from("sim.grid.example").unwrap();
        assert!(verifier.decide(leaf_pem.der(), &[], &name, UnixTime::now()).is_err());
    }

    #[test]
    fn extra_anchor_subject_shapes() {
        let subject = |configure: &dyn Fn(&mut DistinguishedName)| {
            let pem = self_signed_pem("unused", |p| {
                p.distinguished_name = DistinguishedName::new();
                configure(&mut p.distinguished_name);
            });
            let described = describe(&pem);
            assert_eq!(described.refused_entries(), 0, "{described:?}");
            described.anchors[0].subject.clone()
        };
        // the common name, the organisation and the unit, in that order
        assert_eq!(
            subject(&|dn| {
                dn.push(DnType::OrganizationalUnitName, "Unit");
                dn.push(DnType::OrganizationName, "Org");
                dn.push(DnType::CommonName, "Name");
                dn.push(DnType::CountryName, "FR");
            }),
            AnchorSubject::Named("CN=Name, O=Org, OU=Unit".into())
        );
        // a readable subject with none of these attributes, or none at all
        assert_eq!(subject(&|dn| dn.push(DnType::CountryName, "FR")), AnchorSubject::NoName);
        assert_eq!(subject(&|_| {}), AnchorSubject::NoName);
        // a name that is not one of the text types the reader takes
        let bmp = rcgen::string::BmpString::try_from("Name").unwrap();
        assert_eq!(
            subject(&|dn| dn.push(DnType::CommonName, DnValue::BmpString(bmp.clone()))),
            AnchorSubject::Unreadable
        );
        // the English forms of the two placeholders, for the log
        assert_eq!(AnchorSubject::NoName.to_string(), "(no name)");
        assert_eq!(AnchorSubject::Unreadable.to_string(), "(unreadable subject)");
        // ordinary non-ASCII text stays
        assert_eq!(
            subject(&|dn| dn.push(DnType::CommonName, "Æsir 東京")),
            AnchorSubject::Named("CN=Æsir 東京".into())
        );
        // long names are cut
        let long = subject(&|dn| dn.push(DnType::CommonName, "x".repeat(300)));
        let AnchorSubject::Named(long) = long else {
            panic!("a name expected");
        };
        assert_eq!(long.chars().count(), SUBJECT_MAX_CHARS + 1);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn extra_anchor_subject_drops_control_and_invisible_characters() {
        let shown_subject = |name: &str| {
            let pem = self_signed_pem(name, |_| {});
            describe(&pem).anchors[0].subject.to_string()
        };
        // control characters
        assert_eq!(shown_subject("a\u{7}b\nc\u{1b}[31m"), "CN=abc[31m");
        // a right-to-left override would show "CN=evil" reordered in the log
        assert_eq!(
            shown_subject("a\u{202E}b\u{200B}c\u{FEFF}d\u{00AD}e\u{2066}f\u{061C}g\u{FFF9}h"),
            "CN=abcdefgh"
        );
        assert_eq!(shown_subject("x\u{2028}y\u{2029}z"), "CN=xyz");
        // blank fillers, the grapheme joiner, variation selectors and tags
        let blank = "a\u{034F}b\u{115F}c\u{1160}d\u{3164}e\u{FFA0}f\u{FE0F}g\u{E0041}h\u{E0100}i";
        assert_eq!(shown_subject(blank), "CN=abcdefghi");
    }

    #[test]
    fn extra_anchor_trait_path_accepts_the_fixture_like_decide() {
        let verifier = fixture_verifier(EXTRA_CA);
        let chain = fixture_chain();
        let verify = |host: &str| {
            let name = ServerName::try_from(host.to_owned()).unwrap();
            verifier.verify_server_cert(&chain[0], &chain[1..], &name, &[], fixture_now())
        };
        assert!(verify(FIXTURE_HOST).is_ok());
        assert!(verify("grid.example").is_err());
    }

    #[test]
    fn extra_anchor_only_widens_trust() {
        // a public authority pasted into the setting as well (a whole public
        // bundle, say): its chains keep every public rule
        let s = setup();
        let verifier = SimulatorVerifier::new(
            s.linden.store(),
            s.public.store(),
            extra_store(&describe(&s.public.issuer.pem())),
            provider().signature_verification_algorithms,
        );
        let decide = |leaf: &CertificateDer<'_>, host: &str| {
            let name = ServerName::try_from(host.to_owned()).unwrap();
            verifier.decide(leaf, &[], &name, UnixTime::now())
        };
        // another Linden name on a Linden host: still the Linden-name rule
        let wildcard = s.public.leaf(&["*.secondlife.io"]);
        assert_eq!(decide(&wildcard, "simhost-0a1b.agni.secondlife.io"), Ok(Accepted::LindenName));
        let shared = s.public.leaf(&["map.secondlife.com"]);
        assert_eq!(decide(&shared, "slm-assets.secondlife.com"), Ok(Accepted::LindenName));
        // the exact name: the extra store is tried first, and its rule (the
        // exact name) is the public one, so it is named ExtraAnchor
        let exact = s.public.leaf(&["sim.grid.example"]);
        assert_eq!(decide(&exact, "sim.grid.example"), Ok(Accepted::ExtraAnchor));
        // still refused where the public rules refuse
        assert!(not_valid_for_name(decide(&exact, "other.grid.example")));
        assert!(not_valid_for_name(decide(&shared, "grid.example")));
        // Linden's authority decides as before
        let linden = s.linden.leaf(&["simhost.internal"]);
        assert_eq!(decide(&linden, "simhost-0a1b.agni.secondlife.io"), Ok(Accepted::LindenAuthority));
        assert_eq!(decide(&linden, "grid.example"), Ok(Accepted::LindenAuthority));
    }

    #[test]
    fn extra_anchor_chain_failures_keep_their_own_error() {
        let verifier = fixture_verifier(EXTRA_CA);
        let chain = fixture_chain();
        let expired = |result: Result<Accepted, Error>| {
            matches!(
                result,
                Err(Error::InvalidCertificate(
                    CertificateError::Expired | CertificateError::ExpiredContext { .. }
                ))
            )
        };
        let not_yet = |result: Result<Accepted, Error>| {
            matches!(
                result,
                Err(Error::InvalidCertificate(
                    CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. }
                ))
            )
        };
        // 2028-01-01: the leaf has expired, which is what is reported, not
        // the public path's "unknown issuer"
        assert!(expired(decide_at_time(&verifier, &chain, FIXTURE_HOST, at(1_830_297_600))));
        // 2026-01-01: not valid yet
        assert!(not_yet(decide_at_time(&verifier, &chain, FIXTURE_HOST, at(1_767_225_600))));
        // a leaf a generated authority signed for a past year
        let ca = Ca::new("Test local authority");
        let past = ca.leaf_between(&["sim.grid.example"], (2019, 1, 1), (2020, 1, 1));
        let verifier = SimulatorVerifier::new(
            ca.store(),
            Ca::new("Test public authority").store(),
            extra_store(&describe(&ca.issuer.pem())),
            provider().signature_verification_algorithms,
        );
        let name = ServerName::try_from("sim.grid.example").unwrap();
        assert!(expired(verifier.decide(&past, &[], &name, UnixTime::now())));
        // no extra anchor behind the chain: "unknown issuer", as before
        let stranger = Ca::new("Test stranger").leaf(&["sim.grid.example"]);
        assert_eq!(
            verifier.decide(&stranger, &[], &name, UnixTime::now()),
            Err(Error::InvalidCertificate(CertificateError::UnknownIssuer))
        );
    }

    #[test]
    fn extra_anchor_after_a_broken_block_still_loads() {
        // the user's broken block first, the companion program's fenced
        // block last
        for broken in [
            "-----BEGIN CERTIFICATE-----\n!!!! not base64 @@@@\n-----END CERTIFICATE-----\n",
            "-----BEGIN CERTIFICATE----\nMIIB\n",
            // no end line: the next start line ends it, it does not swallow
            // the next block
            "-----BEGIN CERTIFICATE-----\nMIIB\n",
        ] {
            let value = format!("{broken}# ---- companion proxy: added automatically ----\n{EXTRA_CA}# ---- end companion proxy ----\n");
            let described = describe(&value);
            assert_eq!((described.anchors.len(), described.refused.len()), (1, 1), "{described:?}");
            assert_eq!(described.refused_entries(), 1);
            assert_eq!(
                decide_at(&fixture_verifier(&value), &fixture_chain(), FIXTURE_HOST),
                Ok(Accepted::ExtraAnchor)
            );
        }
    }

    #[test]
    fn extra_anchor_reads_windows_line_ends() {
        let value = format!("# comment\r\n{}", EXTRA_CA.replace('\n', "\r\n"));
        let described = describe(&value);
        assert_eq!((described.anchors.len(), described.refused_entries()), (1, 0), "{described:?}");
        // a start line in the middle of a line is not one
        assert_eq!(pem_segments("x -----BEGIN CERTIFICATE-----\n").len(), 0);
        assert_eq!(pem_segments("-----BEGIN A-----\r-----BEGIN B-----\n").len(), 2);
    }

    #[test]
    fn extra_anchor_many_broken_blocks_are_bounded() {
        let value = "-----BEGIN CERTIFICATE-----\n!\n-----END CERTIFICATE-----\n".repeat(4000);
        assert!(value.len() <= EXTRA_MAX_BYTES, "{}", value.len());
        let described = describe(&value);
        assert!(described.anchors.is_empty());
        // 8 reasons, the rest of the 64 blocks examined counted, then the limit
        assert_eq!(described.refused.len(), EXTRA_MAX_REASONS + 2, "{described:?}");
        assert!(
            described.refused[..EXTRA_MAX_REASONS]
                .iter()
                .all(|r| r.reason == "a certificate block is not valid base64" && r.entries == 1)
        );
        let summary = &described.refused[EXTRA_MAX_REASONS];
        assert_eq!(
            summary.reason,
            format!("{} more entries ignored", EXTRA_MAX_BLOCKS - EXTRA_MAX_REASONS)
        );
        assert_eq!(summary.entries, EXTRA_MAX_BLOCKS - EXTRA_MAX_REASONS);
        let limit = &described.refused[EXTRA_MAX_REASONS + 1];
        assert_eq!(limit.reason, format!("more than {EXTRA_MAX_BLOCKS} blocks: the rest ignored"));
        // every block counts as ignored, the ones past the limit included
        assert_eq!(limit.entries, 4000 - EXTRA_MAX_BLOCKS);
        assert_eq!(described.refused_entries(), 4000);
    }

    #[test]
    fn extra_anchor_host_name_variants() {
        let verifier = fixture_verifier(EXTRA_CA);
        let chain = fixture_chain();
        // webpki compares DNS names without case, and takes an absolute
        // reference name (trailing dot) for the relative name it holds
        let upper = FIXTURE_HOST.to_ascii_uppercase();
        assert_eq!(decide_at(&verifier, &chain, &upper), Ok(Accepted::ExtraAnchor));
        assert_eq!(decide_at(&verifier, &chain, &format!("{FIXTURE_HOST}.")), Ok(Accepted::ExtraAnchor));
        // an address is not the name the certificate holds
        assert!(matches!(ServerName::try_from("127.0.0.1"), Ok(ServerName::IpAddress(_))));
        assert!(not_valid_for_name(decide_at(&verifier, &chain, "127.0.0.1")));
        // a longer or shorter name is another host
        assert!(not_valid_for_name(decide_at(&verifier, &chain, &format!("x.{FIXTURE_HOST}"))));
        assert!(not_valid_for_name(decide_at(&verifier, &chain, "agni.secondlife.io")));
    }

    #[test]
    fn extra_anchor_a_late_install_is_ignored() {
        // the verifier first: it fixes the slot to empty, and an install that
        // comes after it changes nothing (no extra trust)
        let slot = OnceLock::new();
        assert!(extra_for_verifier(&slot).is_empty());
        assert!(!install_into(&slot, EXTRA_CA, fixture_now()));
        let extra = extra_for_verifier(&slot);
        assert!(extra.is_empty());
        let (linden, public) = bundled_roots();
        let verifier = SimulatorVerifier::new(linden, public, extra, provider().signature_verification_algorithms);
        assert_eq!(
            decide_at(&verifier, &fixture_chain(), FIXTURE_HOST),
            Err(Error::InvalidCertificate(CertificateError::UnknownIssuer))
        );
        // installed first: the verifier takes it, and a second install is
        // ignored
        let slot = OnceLock::new();
        assert!(install_into(&slot, EXTRA_CA, fixture_now()));
        assert!(!install_into(&slot, "", fixture_now()));
        assert_eq!(extra_for_verifier(&slot).len(), 1);
    }

    #[test]
    fn extra_anchor_with_an_unreadable_constraint_extension_is_refused() {
        use x509_parser::extensions::ParsedExtension;
        // x509-parser keeps such a certificate, the extension marked as not
        // parsed. webpki, which reads the certificate first, only checks
        // that a basicConstraints is a SEQUENCE and keeps a keyUsage as raw
        // bytes, so both pass it and reach the authority check.
        // A SEQUENCE holding an OCTET STRING, not cA nor pathLenConstraint;
        // no basicConstraints of rcgen's own (is_ca stays NoCa): the only
        // one is the unreadable one
        let bad_constraints = self_signed_pem("Test unreadable basicConstraints", |p| {
            let content = vec![0x30, 0x03, 0x04, 0x01, 0x00];
            p.custom_extensions = vec![rcgen::CustomExtension::from_oid_content(&[2, 5, 29, 19], content)];
        });
        // an OCTET STRING where a BIT STRING belongs, on a CA:TRUE
        // certificate (no key usage of rcgen's own: key_usages stays empty)
        let bad_usage = self_signed_pem("Test unreadable keyUsage", |p| {
            p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            let content = vec![0x04, 0x02, 0xDE, 0xAD];
            p.custom_extensions = vec![rcgen::CustomExtension::from_oid_content(&[2, 5, 29, 15], content)];
        });
        // the premise of the basicConstraints half: x509-parser reads it, the
        // extension as a ParseError, and basic_constraints() answers as if
        // there were none
        let der = CertificateDer::from_pem_slice(bad_constraints.as_bytes()).unwrap();
        let (_, cert) = x509_parser::parse_x509_certificate(&der).unwrap();
        assert!(matches!(cert.basic_constraints(), Ok(None)));
        let parse_errors = cert
            .extensions()
            .iter()
            .filter(|ext| matches!(ext.parsed_extension(), ParsedExtension::ParseError { .. }))
            .count();
        assert_eq!(parse_errors, 1);
        // the keyUsage half guards against a change of the library: today
        // key_usage() already answers an error for an unreadable one
        let der = CertificateDer::from_pem_slice(bad_usage.as_bytes()).unwrap();
        let (_, cert) = x509_parser::parse_x509_certificate(&der).unwrap();
        assert!(cert.key_usage().is_err());
        for (pem, name, why) in [
            (
                &bad_constraints,
                "Test unreadable basicConstraints",
                "basicConstraints cannot be read",
            ),
            (&bad_usage, "Test unreadable keyUsage", "keyUsage cannot be read"),
        ] {
            let described = describe(pem);
            assert!(described.anchors.is_empty(), "{name}: {described:?}");
            assert_eq!(described.refused_entries(), 1, "{name}");
            let reason = &described.refused[0].reason;
            assert!(reason.contains(&format!("CN={name}")) && reason.ends_with(why), "{reason}");
            // nor does the verifier keep it
            assert!(extra_store(&extra_authorities(pem, fixture_now())).is_empty(), "{name}");
        }
    }

    #[test]
    fn extra_anchor_text_after_a_lone_carriage_return_is_reported() {
        // an old Mac line end: the text after it is a line of its own
        for value in ["# comment\rnot a pem", "# a\r# b\rnot a pem\r"] {
            let described = describe(value);
            assert_eq!(described.refused_entries(), 1, "{value:?}: {described:?}");
            assert_eq!(described.refused[0].reason, "no certificate found");
        }
        // blank lines and comment lines alone, whatever their line ends, are
        // still nothing to report
        for value in ["# comment\r", "# a\r# b\r\r\n  \r", "\r\r", "# a\r\n\r\n# b\n"] {
            assert_eq!(describe(value), ExtraAnchors::default(), "{value:?}");
        }
    }

    fn ymd(year: i32, month: u8, day: u8) -> UnixTime {
        at(rcgen::date_time_ymd(year, month, day).unix_timestamp() as u64)
    }

    /// A self-signed root authority valid between two dates only, with `key`.
    fn dated_root(key: KeyPair, from: (i32, u8, u8), to: (i32, u8, u8)) -> CertifiedIssuer<'static, KeyPair> {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.distinguished_name.push(DnType::CommonName, "Test dated root");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.not_before = rcgen::date_time_ymd(from.0, from.1, from.2);
        params.not_after = rcgen::date_time_ymd(to.0, to.1, to.2);
        CertifiedIssuer::self_signed(params, key).unwrap()
    }

    /// A leaf for "sim.grid.example" signed by `issuer`, valid at every date
    /// these tests use (rcgen's defaults, 1975 to 4096).
    fn leaf_of(issuer: &CertifiedIssuer<'static, KeyPair>) -> Vec<CertificateDer<'static>> {
        let params = CertificateParams::new(vec!["sim.grid.example".to_owned()]).unwrap();
        vec![params.signed_by(&KeyPair::generate().unwrap(), issuer).unwrap().der().clone()]
    }

    fn expired(result: &Result<Accepted, Error>) -> bool {
        matches!(
            result,
            Err(Error::InvalidCertificate(
                CertificateError::Expired | CertificateError::ExpiredContext { .. }
            ))
        )
    }

    fn not_yet_valid(result: &Result<Accepted, Error>) -> bool {
        matches!(
            result,
            Err(Error::InvalidCertificate(
                CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. }
            ))
        )
    }

    /// A verifier with what `install_into` put in a slot at `installed`.
    fn installed_verifier(pem: &str, installed: UnixTime) -> SimulatorVerifier {
        let slot = OnceLock::new();
        assert!(install_into(&slot, pem, installed));
        SimulatorVerifier::new(
            Ca::new("Test Linden authority").store(),
            Ca::new("Test public authority").store(),
            extra_for_verifier(&slot),
            provider().signature_verification_algorithms,
        )
    }

    #[test]
    fn extra_anchor_that_expires_during_the_session_is_refused_then() {
        let root = dated_root(KeyPair::generate().unwrap(), (2026, 1, 1), (2028, 1, 1));
        let pem = root.pem();
        let chain = leaf_of(&root);
        // installed while valid
        let verifier = installed_verifier(&pem, ymd(2027, 1, 1));
        let name = ServerName::try_from("sim.grid.example").unwrap();
        assert_eq!(verifier.decide(&chain[0], &[], &name, ymd(2027, 6, 1)), Ok(Accepted::ExtraAnchor));
        // past its end: refused as expired, not "unknown issuer", although
        // webpki itself never reads an anchor's dates
        let later = verifier.decide(&chain[0], &[], &name, ymd(2028, 1, 2));
        assert!(expired(&later), "{later:?}");
        // the trait path too
        assert!(verifier.verify_server_cert(&chain[0], &[], &name, &[], ymd(2028, 1, 2)).is_err());
        // the Preferences say the same at each moment
        assert_eq!(describe_extra_anchors_at(&pem, ymd(2027, 6, 1)).anchors.len(), 1);
        let shown = describe_extra_anchors_at(&pem, ymd(2028, 1, 2));
        assert!(shown.anchors.is_empty());
        assert!(shown.refused[0].reason.ends_with("has expired"), "{shown:?}");
        // and a description kept from before knows when it is out of date
        let kept = describe_extra_anchors_at(&pem, ymd(2027, 6, 1));
        assert!(!kept.outdated_at(ymd(2027, 12, 31)));
        assert!(kept.outdated_at(ymd(2028, 1, 2)));
        // What the verifier keeps without trusting it now is counted, so
        // that the Preferences go on showing an installed value: past its
        // end since the install (the connections it secured are not closed)
        let outside = |pem: &str, installed, now| read_extra_anchors(pem, installed, Some(now)).outside_dates();
        assert_eq!(outside(&pem, ymd(2027, 1, 1), ymd(2027, 6, 1)), 0);
        assert_eq!(outside(&pem, ymd(2027, 1, 1), ymd(2028, 1, 2)), 1);
        // already expired at the install: kept all the same, and trusted if
        // the clock is corrected into its dates, as the verifier shows
        assert_eq!(outside(&pem, ymd(2028, 6, 1), ymd(2028, 6, 2)), 1);
        let late = installed_verifier(&pem, ymd(2028, 6, 1));
        assert_eq!(late.extra.len(), 1);
        assert_eq!(late.decide(&chain[0], &[], &name, ymd(2027, 6, 1)), Ok(Accepted::ExtraAnchor));
        // not valid yet: kept until its dates start
        let early = dated_root(KeyPair::generate().unwrap(), (2029, 1, 1), (2030, 1, 1)).pem();
        assert_eq!(outside(&early, ymd(2027, 1, 1), ymd(2028, 1, 2)), 1);
        assert_eq!(outside(&early, ymd(2027, 1, 1), ymd(2029, 6, 1)), 0);
        // a block refused for its format is not kept: an entry, not counted
        let damaged = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
        let shown = read_extra_anchors(damaged, ymd(2027, 1, 1), Some(ymd(2028, 1, 2)));
        assert_eq!((shown.refused_entries(), shown.outside_dates()), (1, 0));
        assert_eq!(shown.ignored_entries(), 1);
        // each one is counted, beside the ones within their dates, and an
        // authority kept outside its dates is not an ignored entry: only
        // the damaged block is
        let both = format!("{pem}{early}{damaged}");
        let shown = read_extra_anchors(&both, ymd(2027, 1, 1), Some(ymd(2027, 6, 1)));
        assert_eq!((shown.anchors.len(), shown.outside_dates()), (1, 1));
        assert_eq!((shown.refused_entries(), shown.ignored_entries()), (2, 1));
        let shown = read_extra_anchors(&early, ymd(2027, 1, 1), Some(ymd(2027, 6, 1)));
        assert_eq!((shown.refused_entries(), shown.ignored_entries()), (1, 0));
    }

    #[test]
    fn extra_anchor_not_valid_at_startup_is_trusted_once_valid() {
        let root = dated_root(KeyPair::generate().unwrap(), (2028, 1, 1), (2030, 1, 1));
        let pem = root.pem();
        let chain = leaf_of(&root);
        // installed before its start: kept, not counted as within its dates
        let verifier = installed_verifier(&pem, fixture_now());
        assert_eq!(verifier.extra.len(), 1);
        let lines = install_report(&extra_authorities(&pem, fixture_now()), fixture_now());
        assert_eq!(lines.len(), 2, "{lines:?}");
        // what the setting costs is said all the same: it may become valid
        // during the session
        let (level, line) = &lines[1];
        assert_eq!(*level, log::Level::Warn);
        assert!(
            line.contains("1 extra trust anchor(s) installed (0 within their dates now)") && line.contains("can read simulator traffic"),
            "{line}"
        );
        let (level, line) = &lines[0];
        assert_eq!(*level, log::Level::Warn);
        assert!(
            line.contains("not valid now (is not valid yet)") && line.contains("CN=Test dated root"),
            "{line}"
        );
        assert!(!line.contains("MII"), "{line}");
        let name = ServerName::try_from("sim.grid.example").unwrap();
        let early = verifier.decide(&chain[0], &[], &name, fixture_now());
        assert!(not_yet_valid(&early), "{early:?}");
        // within its dates: trusted, as the Preferences then show it
        assert_eq!(verifier.decide(&chain[0], &[], &name, ymd(2029, 1, 1)), Ok(Accepted::ExtraAnchor));
        assert_eq!(describe_extra_anchors_at(&pem, ymd(2029, 1, 1)).anchors.len(), 1);
        assert!(describe(&pem).anchors.is_empty());
        assert!(describe(&pem).outdated_at(ymd(2028, 1, 1)));
    }

    #[test]
    fn extra_anchor_duplicates_of_one_key_need_one_within_its_dates() {
        // an authority renewed with the same name and key, the old
        // certificate left in the value
        let key = KeyPair::generate().unwrap();
        let copy = || KeyPair::from_pem(&key.serialize_pem()).unwrap();
        let old = dated_root(copy(), (2019, 1, 1), (2020, 1, 1));
        let renewed = dated_root(copy(), (2026, 1, 1), (2030, 1, 1));
        let future = dated_root(copy(), (2040, 1, 1), (2041, 1, 1));
        let chain = leaf_of(&renewed);
        for value in [format!("{}{}", old.pem(), renewed.pem()), format!("{}{}", renewed.pem(), old.pem())] {
            assert_eq!(verdict(&value, &chain), Ok(Accepted::ExtraAnchor));
            // the Preferences list the renewed one, the old one as ignored
            let shown = describe(&value);
            assert_eq!((shown.anchors.len(), shown.refused_entries()), (1, 1), "{shown:?}");
            // and once the renewed one has expired too, neither serves
            assert!(expired(&verdict_at(&value, &chain, ymd(2031, 1, 1))));
        }
        // the log counts the one within its dates only
        let value = format!("{}{}", old.pem(), renewed.pem());
        let lines = install_report(&extra_authorities(&value, fixture_now()), fixture_now());
        assert!(
            lines
                .iter()
                .any(|(_, line)| line.contains("2 extra trust anchor(s) installed (1 within their dates now)")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|(_, line)| line.contains("not valid now (has expired)")),
            "{lines:?}"
        );
        // none within its dates: refused for the dates of one of them (webpki
        // reports the first of two errors of the same rank)
        let value = format!("{}{}", old.pem(), future.pem());
        let refused = verdict(&value, &chain);
        assert!(expired(&refused) || not_yet_valid(&refused), "{refused:?}");
        assert!(not_yet_valid(&verdict(&future.pem(), &chain)));
        let lines = install_report(&extra_authorities(&value, fixture_now()), fixture_now());
        assert!(
            lines.iter().any(|(_, line)| line.contains("(0 within their dates now)")),
            "{lines:?}"
        );
    }

    #[test]
    fn extra_anchor_copy_outside_its_dates_lends_nothing_to_another_copy() {
        // two certificates of one subject and one key: an expired one without
        // nameConstraints, and a current one that permits corp.example only.
        // The dates are each certificate's own: the expired copy's looser
        // constraints never serve under the current copy's dates
        let key = KeyPair::generate().unwrap();
        let copy = || KeyPair::from_pem(&key.serialize_pem()).unwrap();
        let loose_expired = dated_root(copy(), (2019, 1, 1), (2020, 1, 1));
        let constrained = {
            let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
            params.distinguished_name.push(DnType::CommonName, "Test dated root");
            params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            params.not_before = rcgen::date_time_ymd(2026, 1, 1);
            params.not_after = rcgen::date_time_ymd(2030, 1, 1);
            params.name_constraints = Some(rcgen::NameConstraints {
                permitted_subtrees: vec![rcgen::GeneralSubtree::DnsName("corp.example".to_owned())],
                excluded_subtrees: Vec::new(),
            });
            CertifiedIssuer::self_signed(params, copy()).unwrap()
        };
        // a leaf outside the permitted names
        let chain = leaf_of(&constrained);
        // the current copy alone refuses it
        assert!(verdict(&constrained.pem(), &chain).is_err());
        for value in [
            format!("{}{}", loose_expired.pem(), constrained.pem()),
            format!("{}{}", constrained.pem(), loose_expired.pem()),
        ] {
            // and the expired copy does not let it through. webpki reports
            // the most specific error it met: the expired copy's dates rank
            // above the current copy's name constraints
            let refused = verdict(&value, &chain);
            assert!(expired(&refused), "{refused:?}");
            // while the expired copy alone still served in its own dates
            assert_eq!(verdict_at(&value, &chain, ymd(2019, 6, 1)), Ok(Accepted::ExtraAnchor));
        }
        // a name the current copy permits is taken
        let params = CertificateParams::new(vec!["sim.corp.example".to_owned()]).unwrap();
        let permitted = vec![params.signed_by(&KeyPair::generate().unwrap(), &constrained).unwrap().der().clone()];
        let verifier = SimulatorVerifier::new(
            Ca::new("Test Linden authority").store(),
            Ca::new("Test public authority").store(),
            extra_store(&extra_authorities(
                &format!("{}{}", loose_expired.pem(), constrained.pem()),
                fixture_now(),
            )),
            provider().signature_verification_algorithms,
        );
        assert_eq!(
            decide_at_time(&verifier, &permitted, "sim.corp.example", fixture_now()),
            Ok(Accepted::ExtraAnchor)
        );
    }

    /// `dated_root` with a path length limit, or none.
    fn dated_limited_root(key: KeyPair, path_len: Option<u8>, from: (i32, u8, u8), to: (i32, u8, u8)) -> CertifiedIssuer<'static, KeyPair> {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.distinguished_name.push(DnType::CommonName, "Test dated root");
        params.is_ca = IsCa::Ca(path_len.map_or(BasicConstraints::Unconstrained, BasicConstraints::Constrained));
        params.not_before = rcgen::date_time_ymd(from.0, from.1, from.2);
        params.not_after = rcgen::date_time_ymd(to.0, to.1, to.2);
        CertifiedIssuer::self_signed(params, key).unwrap()
    }

    #[test]
    fn extra_anchor_copy_outside_its_dates_sets_no_path_length_limit() {
        // an authority renewed with the same name and key and a wider limit,
        // the old certificate left in the value
        let key = KeyPair::generate().unwrap();
        let copy = || KeyPair::from_pem(&key.serialize_pem()).unwrap();
        let old = dated_limited_root(copy(), Some(0), (2019, 1, 1), (2020, 1, 1)).pem();
        let renewed = dated_limited_root(copy(), Some(2), (2026, 1, 1), (2030, 1, 1));
        let renewed_pem = renewed.pem();
        // one intermediate: more than the old certificate allowed
        let chain = chain_from(renewed, 1, false).chain;
        for value in [format!("{old}{renewed_pem}"), format!("{renewed_pem}{old}")] {
            assert_eq!(verdict(&value, &chain), Ok(Accepted::ExtraAnchor));
            // in the old certificate's own dates, its limit counts and the
            // renewed one is not valid yet
            assert!(verdict_at(&value, &chain, ymd(2019, 6, 1)).is_err());
        }
        assert!(path_len_exceeded(verdict_at(&old, &chain, ymd(2019, 6, 1))));
        // two copies within their dates at once: the strictest limit, until
        // the stricter copy expires
        let strict = dated_limited_root(copy(), Some(0), (2026, 1, 1), (2027, 6, 1)).pem();
        let value = format!("{strict}{renewed_pem}");
        assert!(path_len_exceeded(verdict(&value, &chain)));
        assert_eq!(verdict_at(&value, &chain, ymd(2028, 1, 1)), Ok(Accepted::ExtraAnchor));
        // and the limit of the copy that is left still holds (alone in the
        // value, so that its error is the only one webpki meets)
        let root = dated_limited_root(copy(), Some(2), (2026, 1, 1), (2030, 1, 1));
        let long = chain_from(root, 3, false).chain;
        assert!(verdict_at(&value, &long, ymd(2028, 1, 1)).is_err());
        assert!(path_len_exceeded(verdict_at(&renewed_pem, &long, ymd(2028, 1, 1))));
    }

    #[test]
    fn extra_anchor_expired_at_the_install_takes_no_place_of_the_limit() {
        let dated = |name: &str, from: (i32, u8, u8), to: (i32, u8, u8)| {
            self_signed_pem(name, |p| {
                p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
                p.not_before = rcgen::date_time_ymd(from.0, from.1, from.2);
                p.not_after = rcgen::date_time_ymd(to.0, to.1, to.2);
            })
        };
        // as many expired authorities as the limit, then a current one
        let old: String = (0..EXTRA_MAX_ANCHORS)
            .map(|i| dated(&format!("Old authority {i}"), (2019, 1, 1), (2020, 1, 1)))
            .collect();
        let value = format!("{old}{EXTRA_CA}");
        // the verifier holds the current one, and serves the fixture with it
        let kept = extra_authorities(&value, fixture_now());
        assert_eq!((kept.anchors.len(), kept.refused_entries()), (EXTRA_MAX_ANCHORS + 1, 0), "{kept:?}");
        assert_eq!(
            decide_at(&fixture_verifier(&value), &fixture_chain(), FIXTURE_HOST),
            Ok(Accepted::ExtraAnchor)
        );
        // and the Preferences list it, the old ones as ignored
        let shown = describe(&value);
        assert_eq!((shown.anchors.len(), shown.refused_entries()), (1, EXTRA_MAX_ANCHORS), "{shown:?}");
        assert!(shown.anchors[0].sha256 == describe(EXTRA_CA).anchors[0].sha256);
        // those not expired count, valid yet or not: the one past the limit
        // is left out by both readings
        let current: String = (0..EXTRA_MAX_ANCHORS - 1)
            .map(|i| dated(&format!("Current authority {i}"), (2026, 1, 1), (2030, 1, 1)))
            .collect();
        let future = dated("Future authority", (2028, 1, 1), (2031, 1, 1));
        let value = format!("{old}{current}{future}{EXTRA_CA}");
        let kept = extra_authorities(&value, fixture_now());
        assert_eq!((kept.anchors.len(), kept.refused_entries()), (2 * EXTRA_MAX_ANCHORS, 1), "{kept:?}");
        assert_eq!(
            kept.refused[0].reason,
            format!("more than {EXTRA_MAX_ANCHORS} authorities that had not expired at startup: the rest ignored")
        );
        assert_eq!(
            decide_at(&fixture_verifier(&value), &fixture_chain(), FIXTURE_HOST),
            Err(Error::InvalidCertificate(CertificateError::UnknownIssuer))
        );
        let shown = describe(&value);
        assert_eq!(shown.anchors.len(), EXTRA_MAX_ANCHORS - 1, "{shown:?}");
        // the old ones, the future one and the one past the limit
        assert_eq!(shown.refused_entries(), EXTRA_MAX_ANCHORS + 2, "{shown:?}");
        // The count is the install's, whatever the time of the display: once
        // one of the counted authorities has expired, the one past the limit
        // is still not in the verifier, and the Preferences do not list it
        let later = ymd(2030, 6, 1);
        let shown = read_extra_anchors(&value, fixture_now(), Some(later));
        assert_eq!(shown.anchors.len(), 1, "{shown:?}");
        assert!(matches!(&shown.anchors[0].subject, AnchorSubject::Named(name) if name == "CN=Future authority"));
        // which is what a value installed at that later time would hold
        assert_eq!(describe_extra_anchors_at(&value, later).anchors.len(), 2);
    }

    #[test]
    fn extra_anchor_description_is_redone_when_the_clock_is_set_back() {
        // described once expired: nothing is due to change as time goes on
        let root = dated_root(KeyPair::generate().unwrap(), (2026, 1, 1), (2028, 1, 1));
        let pem = root.pem();
        let kept = describe_extra_anchors_at(&pem, ymd(2028, 6, 1));
        assert!(kept.anchors.is_empty());
        assert!(!kept.outdated_at(ymd(2028, 6, 2)));
        assert!(!kept.outdated_at(ymd(2028, 6, 1)));
        // the clock set back into its dates: the verifier trusts it again,
        // so the description is redone, and lists it
        assert!(kept.outdated_at(ymd(2027, 6, 1)));
        let verifier = installed_verifier(&pem, ymd(2027, 1, 1));
        let name = ServerName::try_from("sim.grid.example").unwrap();
        let chain = leaf_of(&root);
        assert!(expired(&verifier.decide(&chain[0], &[], &name, ymd(2028, 6, 1))));
        assert_eq!(verifier.decide(&chain[0], &[], &name, ymd(2027, 6, 1)), Ok(Accepted::ExtraAnchor));
        let redone = describe_extra_anchors_at(&pem, ymd(2027, 6, 1));
        assert_eq!(redone.anchors.len(), 1);
        assert!(!redone.outdated_at(ymd(2027, 6, 2)));
        // a value with no authority has no dates to follow
        for value in ["", "# comment", "not a pem"] {
            assert!(!describe(value).outdated_at(at(0)), "{value:?}");
        }
    }

    #[test]
    fn extra_anchor_with_an_extension_not_read_to_its_end_is_refused() {
        // CA:TRUE, then more in the extension's value
        let long_constraints = self_signed_pem("Test long basicConstraints", |p| {
            let content = vec![0x30, 0x03, 0x01, 0x01, 0xFF, 0x05, 0x00];
            p.custom_extensions = vec![rcgen::CustomExtension::from_oid_content(&[2, 5, 29, 19], content)];
        });
        // keyCertSign, then more in the extension's value, on a CA:TRUE
        // certificate
        let long_usage = self_signed_pem("Test long keyUsage", |p| {
            p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            let content = vec![0x03, 0x02, 0x02, 0x04, 0x05, 0x00];
            p.custom_extensions = vec![rcgen::CustomExtension::from_oid_content(&[2, 5, 29, 15], content)];
        });
        // the premise: x509-parser reads the start of each and says the
        // certificate is an authority that may sign
        let der = CertificateDer::from_pem_slice(long_constraints.as_bytes()).unwrap();
        let (_, cert) = x509_parser::parse_x509_certificate(&der).unwrap();
        assert!(matches!(cert.basic_constraints(), Ok(Some(constraints)) if constraints.value.ca));
        let der = CertificateDer::from_pem_slice(long_usage.as_bytes()).unwrap();
        let (_, cert) = x509_parser::parse_x509_certificate(&der).unwrap();
        assert!(matches!(cert.key_usage(), Ok(Some(usage)) if usage.value.key_cert_sign()));
        // the authority check refuses both
        for (pem, why) in [
            (&long_constraints, "basicConstraints cannot be read"),
            (&long_usage, "keyUsage cannot be read"),
        ] {
            let der = CertificateDer::from_pem_slice(pem.as_bytes()).unwrap();
            let (_, cert) = x509_parser::parse_x509_certificate(&der).unwrap();
            assert_eq!(not_an_authority(&cert), Some(why));
        }
        // and neither is an anchor. webpki, which reads the certificate
        // first, reads a basicConstraints to its end and refuses that one
        // itself; it keeps a keyUsage as raw bytes, so that one reaches the
        // authority check
        for (pem, name, why) in [
            (
                &long_constraints,
                "Test long basicConstraints",
                "a certificate block is not usable as a trust anchor",
            ),
            (&long_usage, "Test long keyUsage", "CN=Test long keyUsage"),
            (&long_usage, "Test long keyUsage", "keyUsage cannot be read"),
        ] {
            let described = describe(pem);
            assert!(described.anchors.is_empty(), "{name}: {described:?}");
            assert_eq!(described.refused_entries(), 1, "{name}");
            let reason = &described.refused[0].reason;
            assert!(reason.contains(why), "{name}: {reason}");
            // nor does the verifier keep it
            assert!(extra_store(&extra_authorities(pem, fixture_now())).is_empty(), "{name}");
        }
        // the same values with nothing after them are taken
        let whole = self_signed_pem("Test whole extensions", |p| {
            p.custom_extensions = vec![
                rcgen::CustomExtension::from_oid_content(&[2, 5, 29, 19], vec![0x30, 0x03, 0x01, 0x01, 0xFF]),
                rcgen::CustomExtension::from_oid_content(&[2, 5, 29, 15], vec![0x03, 0x02, 0x02, 0x04]),
            ];
        });
        let described = describe(&whole);
        assert_eq!((described.anchors.len(), described.refused_entries()), (1, 0), "{described:?}");
    }

    #[test]
    fn the_value_in_use_is_the_one_the_verifier_took_its_anchors_from() {
        let now = fixture_now();
        // installed with an authority: kept, comment lines and all
        let pem = format!("# added by a companion\n{EXTRA_CA}");
        let (slot, value) = (OnceLock::new(), OnceLock::new());
        install_with_value(&slot, &value, &pem, now);
        assert_eq!(value.get().map(String::as_str), Some(pem.as_str()));
        assert_eq!(slot.get().map(ExtraStore::len), Some(1));
        // a later call installs nothing and changes nothing
        install_with_value(&slot, &value, "", now);
        assert_eq!(value.get().map(String::as_str), Some(pem.as_str()));
        // a value that gives the verifier no anchor is not one in use
        for nothing in ["", "# only a comment\n", "not a certificate"] {
            let (slot, value) = (OnceLock::new(), OnceLock::new());
            install_with_value(&slot, &value, nothing, now);
            assert!(slot.get().is_some_and(ExtraStore::is_empty), "{nothing:?}");
            assert_eq!(value.get(), None, "{nothing:?}");
        }
        // nor is one that comes after a verifier fixed the store to empty
        let (slot, value) = (OnceLock::new(), OnceLock::new());
        assert!(extra_for_verifier(&slot).is_empty());
        install_with_value(&slot, &value, EXTRA_CA, now);
        assert_eq!(value.get(), None);
        // nothing installed in this process: the Preferences show nothing
        if EXTRA_VALUE.get().is_none() {
            assert_eq!(installed_extra_anchors(), "");
        }
    }

    /// A clock the test sets, for both ends of a connection.
    #[derive(Debug)]
    struct Clock(std::sync::atomic::AtomicU64);

    impl Clock {
        fn set(&self, unix_seconds: u64) {
            self.0.store(unix_seconds, std::sync::atomic::Ordering::Relaxed);
        }
    }

    impl rustls::time_provider::TimeProvider for Clock {
        fn current_time(&self) -> Option<UnixTime> {
            Some(at(self.0.load(std::sync::atomic::Ordering::Relaxed)))
        }
    }

    /// A server for "sim.grid.example" with a certificate `issuer` signed,
    /// which keeps the sessions it hands out (rustls's default), in TLS
    /// `version` only.
    fn server_of(
        issuer: &CertifiedIssuer<'static, KeyPair>,
        version: &'static rustls::SupportedProtocolVersion,
        clock: &Arc<Clock>,
    ) -> Arc<rustls::ServerConfig> {
        let key = KeyPair::generate().unwrap();
        let params = CertificateParams::new(vec!["sim.grid.example".to_owned()]).unwrap();
        let leaf = params.signed_by(&key, issuer).unwrap().der().clone();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der());
        let mut server = rustls::ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[version])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![leaf], key.into())
            .unwrap();
        server.time_provider = clock.clone();
        Arc::new(server)
    }

    /// The client configuration of `verifier`, on the test's clock.
    fn client_of(verifier: SimulatorVerifier, clock: &Arc<Clock>) -> Arc<rustls::ClientConfig> {
        let mut client = config(Arc::new(verifier)).unwrap();
        client.time_provider = clock.clone();
        Arc::new(client)
    }

    /// One connection of `client` to `server`, in memory: how its handshake
    /// went, or why the client refused it. It goes on a few turns past the
    /// handshake, since the TLS 1.3 tickets follow it.
    fn connect(client: &Arc<rustls::ClientConfig>, server: &Arc<rustls::ServerConfig>) -> Result<rustls::HandshakeKind, Error> {
        let name = ServerName::try_from("sim.grid.example").unwrap();
        let mut client = rustls::ClientConnection::new(client.clone(), name).unwrap();
        let mut server = rustls::ServerConnection::new(server.clone()).unwrap();
        for _ in 0..8 {
            let mut wire = Vec::new();
            while client.wants_write() {
                client.write_tls(&mut wire).unwrap();
            }
            let mut rest = &wire[..];
            while !rest.is_empty() {
                server.read_tls(&mut rest).unwrap();
                server.process_new_packets().unwrap();
            }
            let mut wire = Vec::new();
            while server.wants_write() {
                server.write_tls(&mut wire).unwrap();
            }
            let mut rest = &wire[..];
            while !rest.is_empty() {
                client.read_tls(&mut rest).unwrap();
                client.process_new_packets()?;
            }
        }
        assert!(!client.is_handshaking() && !server.is_handshaking());
        Ok(client.handshake_kind().unwrap())
    }

    #[test]
    fn extra_anchor_that_expires_is_not_trusted_through_a_resumed_session() {
        let end = rcgen::date_time_ymd(2028, 1, 1).unix_timestamp() as u64;
        for version in [&rustls::version::TLS13, &rustls::version::TLS12] {
            let clock = Arc::new(Clock(std::sync::atomic::AtomicU64::new(end - 3600)));
            // an hour before the authority's end: verified and accepted,
            // and again at the next connection instead of resuming
            let root = dated_root(KeyPair::generate().unwrap(), (2026, 1, 1), (2028, 1, 1));
            let server = server_of(&root, version, &clock);
            let client = client_of(installed_verifier(&root.pem(), at(end - 3600)), &clock);
            assert_eq!(connect(&client, &server), Ok(rustls::HandshakeKind::Full), "{version:?}");
            assert_eq!(connect(&client, &server), Ok(rustls::HandshakeKind::Full), "{version:?}");
            // an hour after it: refused as expired, where a resumed session
            // would have gone through without the verifier
            clock.set(end + 3600);
            let later = connect(&client, &server);
            assert!(
                matches!(
                    later,
                    Err(Error::InvalidCertificate(
                        CertificateError::Expired | CertificateError::ExpiredContext { .. }
                    ))
                ),
                "{version:?}: {later:?}"
            );

            // the same two hours without extra anchors: the session is
            // resumed, as it was before (and as this test would see it)
            clock.set(end - 3600);
            let public = Ca::new("Test public authority");
            let server = server_of(&public.issuer, version, &clock);
            let verifier = SimulatorVerifier::new(
                Ca::new("Test Linden authority").store(),
                public.store(),
                ExtraStore::default(),
                provider().signature_verification_algorithms,
            );
            let client = client_of(verifier, &clock);
            assert_eq!(connect(&client, &server), Ok(rustls::HandshakeKind::Full), "{version:?}");
            clock.set(end + 3600);
            assert_eq!(connect(&client, &server), Ok(rustls::HandshakeKind::Resumed), "{version:?}");
        }
    }
}

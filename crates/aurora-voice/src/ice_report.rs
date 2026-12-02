//! What the log says when a voice connection does not come up or drops
//! (#3330, #3364).
//!
//! The session used to set "voice connection timed out" or "voice connection
//! lost" and log nothing, so a log could not tell a firewall that drops
//! everything the voice server sends from an encryption handshake that never
//! ends, or from a link that worked and then stopped. At each such end the
//! session now logs one warning built here from webrtc's statistics:
//!
//! - how far the connection came (the ICE state, and whether DTLS connected);
//! - the kinds of local addresses offered to the server;
//! - the server's addresses;
//! - the address pair ICE selected, if any, with its connectivity checks;
//! - a short verdict naming the step that did not happen.
//!
//! webrtc-rs (rtc 0.21.1) only lists a candidate pair in its statistics once
//! ICE selects it (`SelectedCandidatePairChange`, rtc
//! `peer_connection/handler/ice.rs`), and only that pair's checks are
//! counted; its transport's DTLS state only ever moves to `connected`. So a
//! connection that never comes up has no pair at all: the checks of the
//! failed pairs cannot be told apart from here, and the verdict says that no
//! check got through.
//!
//! Local addresses are never written, only their kind (`IPv4 private`,
//! `IPv6 global`…): the warning is meant to be copied with the Dev Toolbox
//! (J3) and pasted on an issue. The server's addresses are the voice host's
//! public ones and are written.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::net::IpAddr;
use std::time::Duration;

use rtc::peer_connection::transport::RTCDtlsTransportState;
use rtc::statistics::stats::ice_candidate_pair::RTCStatsIceCandidatePairState;
use webrtc::peer_connection::{RTCStatsReport, RTCStatsReportEntry};

/// Candidate pairs written in one warning; the others are counted (a pair
/// selected earlier stays listed after ICE selects another).
const MAX_PAIRS: usize = 8;

/// How the session ends a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// Still not connected when the connect timeout ran out.
    TimedOut,
    /// webrtc gave the connection up before it ever came up.
    Failed,
    /// The connection was up, then failed or stayed disconnected.
    Lost,
}

/// The kind of an IP address, for the log: never the address itself.
pub(crate) fn address_kind(address: &str) -> &'static str {
    if address.ends_with(".local") {
        return "mDNS";
    }
    match address.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            let o = ip.octets();
            if ip.is_unspecified() {
                "IPv4 unspecified"
            } else if ip.is_loopback() {
                "IPv4 loopback"
            } else if ip.is_link_local() {
                "IPv4 link-local"
            } else if ip.is_private() {
                "IPv4 private"
            } else if o[0] == 100 && (o[1] & 0xc0) == 64 {
                // 100.64.0.0/10, the carrier-grade NAT range (RFC 6598)
                "IPv4 shared (CGNAT)"
            } else {
                "IPv4 public"
            }
        }
        Ok(IpAddr::V6(ip)) => {
            let s = ip.segments();
            if ip.is_unspecified() {
                "IPv6 unspecified"
            } else if ip.is_loopback() {
                "IPv6 loopback"
            } else if ip.is_unicast_link_local() {
                "IPv6 link-local"
            } else if ip.to_ipv4_mapped().is_some() {
                "IPv6 mapped IPv4"
            } else if (s[0] & 0xfe00) == 0xfc00 {
                "IPv6 unique local"
            } else if s[0] == 0x2001 && s[1] == 0 {
                // 2001::/32: a Windows Teredo tunnel, often present without
                // any real IPv6 connectivity
                "IPv6 Teredo"
            } else if s[0] == 0x2002 {
                "IPv6 6to4"
            } else {
                "IPv6 global"
            }
        }
        Err(_) => "unknown address",
    }
}

/// One local or remote ICE candidate, as the statistics list it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Candidate {
    pub id: String,
    /// `host`, `srflx`, `prflx` or `relay`.
    pub typ: String,
    /// `udp` or `tcp`.
    pub protocol: String,
    pub address: String,
    pub port: u16,
}

impl Candidate {
    /// `udp host IPv4 private`: what a local candidate is, without its address.
    fn kind(&self) -> String {
        format!(
            "{} {} {}",
            self.protocol.to_ascii_lowercase(),
            self.typ,
            address_kind(&self.address)
        )
    }

    /// `udp host 203.0.113.7:3478`: a server candidate, with its address.
    fn server(&self) -> String {
        format!("{} {} {}:{}", self.protocol.to_ascii_lowercase(), self.typ, self.address, self.port)
    }
}

/// One candidate pair: a local candidate checked against a server one.
#[derive(Clone, Debug, Default)]
pub(crate) struct Pair {
    pub local_id: String,
    pub remote_id: String,
    pub state: &'static str,
    pub nominated: bool,
    /// Connectivity checks we sent on this pair.
    pub requests_sent: u64,
    /// Answers to them that came back.
    pub responses_received: u64,
    /// Connectivity checks the server sent us on this pair.
    pub requests_received: u64,
}

/// What the statistics say about the ICE and DTLS layers of a connection.
#[derive(Clone, Debug, Default)]
pub(crate) struct IceView {
    pub ice_state: String,
    pub dtls_connected: bool,
    pub local: Vec<Candidate>,
    pub remote: Vec<Candidate>,
    pub pairs: Vec<Pair>,
}

fn pair_state(s: RTCStatsIceCandidatePairState) -> &'static str {
    match s {
        RTCStatsIceCandidatePairState::Frozen => "frozen",
        RTCStatsIceCandidatePairState::Waiting => "waiting",
        RTCStatsIceCandidatePairState::InProgress => "in progress",
        RTCStatsIceCandidatePairState::Failed => "failed",
        RTCStatsIceCandidatePairState::Succeeded => "succeeded",
        _ => "unknown",
    }
}

impl IceView {
    pub(crate) fn from_report(report: &RTCStatsReport) -> Self {
        let mut view = Self::default();
        let candidate = |c: &rtc::statistics::stats::ice_candidate::RTCIceCandidateStats| Candidate {
            id: c.stats.id.clone(),
            typ: c.candidate_type.to_string(),
            protocol: c.protocol.clone(),
            address: c.address.clone().unwrap_or_default(),
            port: c.port,
        };
        for entry in report.iter() {
            match entry {
                RTCStatsReportEntry::Transport(t) => {
                    view.ice_state = t.ice_state.to_string();
                    view.dtls_connected = t.dtls_state == RTCDtlsTransportState::Connected;
                }
                RTCStatsReportEntry::LocalCandidate(c) => view.local.push(candidate(c)),
                RTCStatsReportEntry::RemoteCandidate(c) => view.remote.push(candidate(c)),
                RTCStatsReportEntry::IceCandidatePair(p) => view.pairs.push(Pair {
                    local_id: p.local_candidate_id.clone(),
                    remote_id: p.remote_candidate_id.clone(),
                    state: pair_state(p.state),
                    nominated: p.nominated,
                    requests_sent: p.requests_sent,
                    responses_received: p.responses_received,
                    requests_received: p.requests_received,
                }),
                _ => {}
            }
        }
        view
    }

    /// The step the connection did not get past, in a few words.
    pub(crate) fn verdict(&self, end: End) -> &'static str {
        if self.local.is_empty() {
            return "no local address was gathered: no network interface could be used";
        }
        if self.remote.is_empty() {
            return "the voice server named no address to reach it";
        }
        if self.pairs.is_empty() {
            // no pair selected (see the module documentation)
            return if self.shares_a_family() {
                "no address pair succeeded: no connectivity check with the voice server got through \
                 (most often a firewall, a VPN or the router dropping the voice traffic)"
            } else {
                "none of the local addresses can reach the server's (no common address family)"
            };
        }
        if end == End::Lost {
            "the connection was up, then dropped"
        } else if !self.dtls_connected {
            "an address pair works, but the encrypted link (DTLS) did not complete"
        } else {
            "an address pair and the encrypted link are up, but the connection did not complete"
        }
    }

    /// Whether a local address and a server address are of the same IP
    /// family; an address whose family is unknown (mDNS) could be either.
    fn shares_a_family(&self) -> bool {
        let family = |c: &Candidate| match c.address.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>() {
            Ok(ip) => Some(ip.to_canonical().is_ipv4()),
            Err(_) => None,
        };
        self.local.iter().any(|l| {
            self.remote
                .iter()
                .any(|r| matches!((family(l), family(r)), (Some(a), Some(b)) if a == b) || family(l).is_none() || family(r).is_none())
        })
    }

    /// The warning of a connection that ends: see the module documentation.
    pub(crate) fn line(&self, end: End, elapsed: Duration) -> String {
        let what = match end {
            End::TimedOut => "not connected",
            End::Failed => "connection failed",
            End::Lost => "connection lost",
        };
        let mut s = format!(
            "voice: {what} after {} s: ICE {}, DTLS {}; offered {}; server {}",
            elapsed.as_secs(),
            or_dash(&self.ice_state),
            if self.dtls_connected { "connected" } else { "not connected" },
            candidate_kinds(self.local.iter().map(Candidate::kind)),
            if self.remote.is_empty() {
                "none".to_string()
            } else {
                self.remote.iter().map(Candidate::server).collect::<Vec<_>>().join(", ")
            },
        );
        let mut pairs: Vec<&Pair> = self.pairs.iter().collect();
        // the pairs that got furthest first, so the cap keeps them
        pairs.sort_by_key(|p| (p.state != "succeeded", !p.nominated, std::cmp::Reverse(p.responses_received)));
        if pairs.is_empty() {
            s.push_str("; no address pair selected");
        } else {
            let _ = write!(s, "; {} selected pair{}", pairs.len(), if pairs.len() == 1 { "" } else { "s" });
        }
        for p in pairs.iter().take(MAX_PAIRS) {
            let local = self
                .local
                .iter()
                .find(|c| c.id == p.local_id)
                .map_or_else(|| "?".to_string(), Candidate::kind);
            let remote = self
                .remote
                .iter()
                .find(|c| c.id == p.remote_id)
                .map_or_else(|| "?".to_string(), |c| format!("{}:{}", c.address, c.port));
            let _ = write!(
                s,
                " [{local} -> {remote}: {}{}, {} checks sent, {} answered, {} from the server]",
                p.state,
                if p.nominated { " nominated" } else { "" },
                p.requests_sent,
                p.responses_received,
                p.requests_received,
            );
        }
        if pairs.len() > MAX_PAIRS {
            let _ = write!(s, " and {} more", pairs.len() - MAX_PAIRS);
        }
        let _ = write!(s, "; {}", self.verdict(end));
        s
    }
}

fn or_dash(s: &str) -> &str {
    if s.is_empty() { "-" } else { s }
}

/// `2 udp host IPv4 private, 1 udp srflx IPv4 public`: how many candidates
/// of each kind, in a stable order.
pub(crate) fn candidate_kinds(kinds: impl IntoIterator<Item = String>) -> String {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for kind in kinds {
        *counts.entry(kind).or_default() += 1;
    }
    if counts.is_empty() {
        return "no candidates".to_string();
    }
    counts.iter().map(|(kind, n)| format!("{n} {kind}")).collect::<Vec<_>>().join(", ")
}

/// [`candidate_kinds`] of the candidates gathered for the offer.
pub(crate) fn offered_kinds(list: &[crate::protocol::LocalCandidate]) -> String {
    candidate_kinds(
        list.iter()
            .map(|c| format!("{} {} {}", c.protocol.to_ascii_lowercase(), c.typ, address_kind(&c.address))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(id: &str, typ: &str, address: &str, port: u16) -> Candidate {
        Candidate {
            id: id.into(),
            typ: typ.into(),
            protocol: "udp".into(),
            address: address.into(),
            port,
        }
    }

    fn pair(local: &str, remote: &str, state: &'static str, sent: u64, answered: u64, heard: u64) -> Pair {
        Pair {
            local_id: local.into(),
            remote_id: remote.into(),
            state,
            nominated: false,
            requests_sent: sent,
            responses_received: answered,
            requests_received: heard,
        }
    }

    /// Two local addresses (a LAN one and its public mapping) against one
    /// server address.
    fn view(pairs: Vec<Pair>, dtls_connected: bool) -> IceView {
        IceView {
            ice_state: "checking".into(),
            dtls_connected,
            local: vec![
                cand("L1", "host", "192.168.1.20", 60_042),
                cand("L2", "srflx", "198.51.100.9", 60_042),
            ],
            remote: vec![cand("R1", "host", "203.0.113.7", 10_626)],
            pairs,
        }
    }

    /// The pair ICE selected: rtc 0.21.1 lists no other.
    fn selected(local: &str, remote: &str, sent: u64, answered: u64, heard: u64) -> Pair {
        Pair {
            nominated: true,
            ..pair(local, remote, "succeeded", sent, answered, heard)
        }
    }

    #[test]
    fn address_kinds_name_the_range_not_the_address() {
        assert_eq!(address_kind("192.168.1.20"), "IPv4 private");
        assert_eq!(address_kind("10.0.0.1"), "IPv4 private");
        assert_eq!(address_kind("172.20.16.1"), "IPv4 private");
        assert_eq!(address_kind("100.70.1.2"), "IPv4 shared (CGNAT)");
        assert_eq!(address_kind("169.254.3.4"), "IPv4 link-local");
        assert_eq!(address_kind("127.0.0.1"), "IPv4 loopback");
        assert_eq!(address_kind("0.0.0.0"), "IPv4 unspecified");
        assert_eq!(address_kind("198.51.100.9"), "IPv4 public");
        assert_eq!(address_kind("2a01:e0a::1"), "IPv6 global");
        assert_eq!(address_kind("[2a01:e0a::1]"), "IPv6 global");
        assert_eq!(address_kind("2001:0:2851:782c::1"), "IPv6 Teredo");
        assert_eq!(address_kind("2002:c000:204::1"), "IPv6 6to4");
        assert_eq!(address_kind("fd12:3456::1"), "IPv6 unique local");
        assert_eq!(address_kind("fe80::1"), "IPv6 link-local");
        assert_eq!(address_kind("::ffff:192.168.1.20"), "IPv6 mapped IPv4");
        assert_eq!(address_kind("::1"), "IPv6 loopback");
        assert_eq!(address_kind("4b1c3c0e-1d5c.local"), "mDNS");
        assert_eq!(address_kind(""), "unknown address");
    }

    #[test]
    fn candidate_kinds_are_counted_in_a_stable_order() {
        let kinds = ["udp srflx IPv4 public", "udp host IPv4 private", "udp host IPv4 private"].map(String::from);
        assert_eq!(candidate_kinds(kinds), "2 udp host IPv4 private, 1 udp srflx IPv4 public");
        assert_eq!(candidate_kinds(Vec::new()), "no candidates");
    }

    #[test]
    fn no_pair_selected_points_at_the_network() {
        let v = view(vec![], false);
        assert!(v.verdict(End::TimedOut).starts_with("no address pair succeeded"));
        assert!(v.verdict(End::Failed).starts_with("no address pair succeeded"));
    }

    #[test]
    fn the_verdict_names_the_step_that_did_not_happen() {
        let v = view(vec![selected("L1", "R1", 20, 3, 2)], false);
        assert_eq!(
            v.verdict(End::Failed),
            "an address pair works, but the encrypted link (DTLS) did not complete"
        );
        let v = view(vec![selected("L1", "R1", 20, 3, 2)], true);
        assert_eq!(v.verdict(End::Lost), "the connection was up, then dropped");
        assert_eq!(
            v.verdict(End::TimedOut),
            "an address pair and the encrypted link are up, but the connection did not complete"
        );
        let mut v = view(vec![], false);
        v.local = vec![cand("L1", "host", "2a01:e0a::1", 60_042)];
        assert!(v.verdict(End::TimedOut).starts_with("none of the local addresses"));
        v.local.push(cand("L2", "host", "4b1c3c0e-1d5c.local", 60_042));
        assert!(v.verdict(End::TimedOut).starts_with("no address pair succeeded"));
        let mut v = view(vec![], false);
        v.remote.clear();
        assert!(v.verdict(End::TimedOut).starts_with("the voice server named no address"));
        let v = IceView::default();
        assert!(v.verdict(End::TimedOut).starts_with("no local address was gathered"));
    }

    #[test]
    fn the_line_keeps_local_addresses_out_and_the_server_in() {
        let line = view(vec![], false).line(End::TimedOut, Duration::from_secs(30));
        assert!(
            line.starts_with("voice: not connected after 30 s: ICE checking, DTLS not connected;"),
            "{line}"
        );
        assert!(line.contains("offered 1 udp host IPv4 private, 1 udp srflx IPv4 public"), "{line}");
        assert!(
            line.contains("server udp host 203.0.113.7:10626; no address pair selected;"),
            "{line}"
        );
        assert!(!line.contains("192.168.1.20") && !line.contains("198.51.100.9"), "{line}");
        let line = view(vec![selected("L2", "R1", 30, 30, 2)], true).line(End::Lost, Duration::from_secs(95));
        assert!(
            line.contains(
                "; 1 selected pair [udp srflx IPv4 public -> 203.0.113.7:10626: succeeded nominated, 30 checks sent, 30 answered, 2 from the server]"
            ),
            "{line}"
        );
        assert!(!line.contains("198.51.100.9"), "{line}");
    }

    #[test]
    fn the_line_caps_the_pairs_and_keeps_the_best_ones() {
        let mut pairs: Vec<Pair> = (0..10).map(|_| pair("L1", "R1", "failed", 150, 0, 0)).collect();
        pairs.push(selected("L2", "R1", 30, 30, 2));
        let line = view(pairs, true).line(End::Lost, Duration::from_secs(95));
        assert!(
            line.contains("; 11 selected pairs [udp srflx IPv4 public -> 203.0.113.7:10626: succeeded"),
            "{line}"
        );
        assert!(line.contains(" and 3 more;"), "{line}");
    }
}

// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llappcorehttp.cpp,
//   llcorehttp/_httplibcurl.cpp, newview/lltexturefetch.cpp
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llmeshrepository.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llviewerassetstorage.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! How many requests, each on a connection of its own, the asset fetcher
//! (`fetch.rs`) has under way to a host that is not Second Life's.
//!
//! Every asset request under way has a connection of its own: the client
//! speaks HTTP/1.1 only and does not pipeline. Up to 192 of them
//! (`fetch_pace.rs`) suit Linden Lab's asset CDN, but on another grid they
//! all went to one simulator, and a user behind a VPN reported losing the
//! internet link a few minutes after each arrival (#4975). There, the
//! connections are bounded to those of the Second Life viewer, unless the user
//! sets a number of their own (`AssetConnections::Custom`).
//!
//! The HTTP version cannot tell the two apart: the CDN is asked, and
//! answers, in HTTP/1.1 too. The host's name can, and is known before the
//! first request. This machine is not bounded either: nothing leaves it, and
//! the demo's asset server stands for the CDN.
//!
//! What is counted is the requests under way, each on one connection, by the
//! host asked: one that redirects to another host stays counted for the
//! first. A connection no request uses any more is closed after
//! `IDLE_TIMEOUT`, by clients of their own (`AssetClients`).

use crate::{AssetConnections, LIMITED_FETCH_SLOTS};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// `AP_TEXTURE`: textures (`LLTextureFetch`), and every other asset
/// (`LLViewerAssetStorage::assetRequestCoro`).
const TEXTURE_CONNECTIONS: usize = 8;
/// `AP_MESH2`: meshes (`LLMeshRepoThread`).
const MESH_CONNECTIONS: usize = 8;
/// `AP_LARGE_MESH`: meshes of 2 MiB or more (`LLMeshRepoThread`).
const LARGE_MESH_CONNECTIONS: usize = 2;

/// The most asset connections the Second Life viewer opens to one host: the
/// classes of `init_data` with their default settings (`LLAppCoreHttp`,
/// indra/newview/llappcorehttp.cpp), added up, as a simulator that serves
/// its own assets gets them all.
///
/// **Different from the Second Life viewer:** up to 5 requests wait on each
/// of its texture and mesh connections (`PIPELINING_DEPTH`), here one: as
/// many connections in use, but fewer requests.
const PER_HOST: usize = TEXTURE_CONNECTIONS + MESH_CONNECTIONS + LARGE_MESH_CONNECTIONS;
/// The most it opens to all of them: twice as many for its pipelined
/// classes, so that a new region's host does not wait for the old one's
/// (`LLAppCoreHttp::refreshSettings`; `CURLMOPT_MAX_HOST_CONNECTIONS` and
/// `CURLMOPT_MAX_TOTAL_CONNECTIONS` in `HttpLibcurl::policyUpdated`).
const ALL_HOSTS: usize = 2 * (TEXTURE_CONNECTIONS + MESH_CONNECTIONS) + LARGE_MESH_CONNECTIONS;

/// How long a connection to one of these hosts stays open unused. The Second
/// Life viewer's curl closes one when a new one would pass its limits;
/// reqwest cannot, so they are let go soon instead: long enough to be reused
/// all along a region's load, short enough that the last region's add to the
/// next one's for a few seconds only.
const IDLE_TIMEOUT: Duration = Duration::from_secs(5);

/// Idle connections kept per host for 24 requests at once or fewer.
const FEW_IDLE_PER_HOST: usize = 32;

/// The connection pool of these hosts' client.
fn pool(builder: reqwest::ClientBuilder, idle_per_host: usize) -> reqwest::ClientBuilder {
    builder.pool_max_idle_per_host(idle_per_host).pool_idle_timeout(IDLE_TIMEOUT)
}

/// The HTTP clients of the fetcher. What a client keeps open is set when it
/// is built, and the mode can change while the viewer runs: each size has a
/// client of its own, and the mode picks one for every request. The unused
/// connections of the one left behind close with their idle timeout.
pub struct AssetClients {
    /// Second Life's hosts and this computer: a few requests at once, or many.
    few: reqwest::Client,
    many: reqwest::Client,
    /// The bounded hosts: their usual connections, or as many as a custom
    /// number asks for.
    bounded: reqwest::Client,
    bounded_many: reqwest::Client,
}

impl AssetClients {
    /// The clients, `client` building one with its pool. `most`: the most
    /// requests the fetcher may have under way in any mode.
    pub fn build<E>(
        most: usize,
        client: impl Fn(&dyn Fn(reqwest::ClientBuilder) -> reqwest::ClientBuilder) -> Result<reqwest::Client, E>,
    ) -> Result<AssetClients, E> {
        Ok(AssetClients {
            few: client(&|b| b.pool_max_idle_per_host(FEW_IDLE_PER_HOST))?,
            many: client(&|b| b.pool_max_idle_per_host(most))?,
            bounded: client(&|b| pool(b, PER_HOST))?,
            bounded_many: client(&|b| pool(b, most))?,
        })
    }

    /// The same client for every host.
    pub fn one(http: reqwest::Client) -> AssetClients {
        AssetClients {
            few: http.clone(),
            many: http.clone(),
            bounded: http.clone(),
            bounded_many: http,
        }
    }

    /// The client of a request to `host`.
    pub fn pick(&self, mode: AssetConnections, host: &Bounded) -> &reqwest::Client {
        match (host, mode) {
            (Some(_), AssetConnections::Custom(n)) if n > PER_HOST => &self.bounded_many,
            (Some(_), _) => &self.bounded,
            (None, AssetConnections::Adaptive) => &self.many,
            (None, AssetConnections::Custom(n)) if n > LIMITED_FETCH_SLOTS => &self.many,
            (None, _) => &self.few,
        }
    }
}

/// A host whose connections are bounded, by its name: several simulators of
/// one machine, on ports of their own, count together. None: not bounded.
pub type Bounded = Option<Arc<str>>;

/// The bounded host a request goes to, if it is one.
pub fn bounded_host(url: &str) -> Bounded {
    let url = reqwest::Url::parse(&crate::curl_url::ensure_scheme(url)).ok()?;
    let host = url.host_str()?;
    if crate::sim_tls::is_linden_host(host) || aurora_proxy::is_loopback_host(host) {
        return None;
    }

    Some(host.into())
}

/// The requests under way to the bounded hosts, counted for each and for all
/// of them. The limits can change at any time: a lower one stops no request
/// under way, there is only no room for a new one until enough have ended.
pub struct HostLimits {
    per_host: usize,
    all: usize,
    under_way: Arc<AtomicUsize>,
    hosts: HashMap<Arc<str>, Arc<AtomicUsize>>,
}

impl Default for HostLimits {
    fn default() -> HostLimits {
        HostLimits::new(AssetConnections::Adaptive)
    }
}

impl HostLimits {
    pub fn new(mode: AssetConnections) -> HostLimits {
        let (per_host, all) = limits(mode);
        HostLimits {
            per_host,
            all,
            under_way: Arc::default(),
            hosts: HashMap::new(),
        }
    }

    /// The limits of another mode, the requests under way still counted.
    pub fn set(&mut self, mode: AssetConnections) {
        (self.per_host, self.all) = limits(mode);
    }

    /// Whether one more request may go to `host` now.
    pub fn has_room(&self, host: &Bounded) -> bool {
        let Some(host) = host else {
            return true;
        };
        let to_host = self.hosts.get(host).map_or(0, |n| n.load(Ordering::Relaxed));
        self.under_way.load(Ordering::Relaxed) < self.all && to_host < self.per_host
    }

    /// The place of a request to `host`, given back when it is dropped. None
    /// when the host is not bounded, or has no room (`has_room` first).
    pub fn take(&mut self, host: Bounded) -> Option<Place> {
        // (the hosts of the regions left behind)
        self.hosts.retain(|_, n| n.load(Ordering::Relaxed) > 0);
        if !self.has_room(&host) {
            return None;
        }

        let to_host = self.hosts.entry(host?).or_default().clone();
        let place = Place([to_host, self.under_way.clone()]);
        for count in &place.0 {
            count.fetch_add(1, Ordering::Relaxed);
        }
        Some(place)
    }
}

/// A request under way to a bounded host, in its host's count and in the
/// count of them all.
pub struct Place([Arc<AtomicUsize>; 2]);

impl Drop for Place {
    fn drop(&mut self) {
        for count in &self.0 {
            count.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// The requests at once to one bounded host, and to all of them. A custom
/// number replaces both: it is the user's own limit, whatever the grid.
fn limits(mode: AssetConnections) -> (usize, usize) {
    match mode {
        AssetConnections::Adaptive | AssetConnections::Limited => (PER_HOST, ALL_HOSTS),
        AssetConnections::Custom(n) => (n, n),
    }
}

/// For the log.
pub fn describe() -> String {
    format!("{PER_HOST} requests at once per host and {ALL_HOSTS} in all outside Second Life and this computer")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_hosts_of_other_grids_are_bounded() {
        for url in [
            "http://asset-cdn.glb.agni.lindenlab.com/?texture_id=1",
            "https://asset-cdn.glb.agni.lindenlab.com:443/?mesh_id=1",
            "https://simhost-1.agni.secondlife.io:12043/cap/1",
            "http://127.0.0.1:9000/?texture_id=1",
            "http://[::1]:9000/?texture_id=1",
            "http://localhost:9000/?texture_id=1",
            "",
        ] {
            assert_eq!(bounded_host(url), None, "{url}");
        }
        for (url, host) in [
            ("http://sim.example.org:9000/CAPS/1/?texture_id=1", "sim.example.org"),
            ("https://SIM.example.org:9010/CAPS/1/?mesh_id=1", "sim.example.org"),
            ("192.0.2.7:9000/CAPS/1/?mesh_id=1", "192.0.2.7"),
            ("http://lindenlab.com.example.org/?texture_id=1", "lindenlab.com.example.org"),
        ] {
            assert_eq!(bounded_host(url).as_deref(), Some(host), "{url}");
        }
    }

    #[test]
    fn a_host_has_18_places_and_all_of_them_34() {
        let mut limits = HostLimits::default();
        let (a, b): (Bounded, Bounded) = (Some("a".into()), Some("b".into()));
        let mut first = Vec::new();
        while limits.has_room(&a) {
            first.push(limits.take(a.clone()).expect("a place"));
        }
        assert_eq!(first.len(), 18);

        let mut second = Vec::new();
        while limits.has_room(&b) {
            second.push(limits.take(b.clone()).expect("a place"));
        }
        assert_eq!(second.len(), 34 - 18);
        assert!(!limits.has_room(&Some("c".into())));
        assert!(limits.has_room(&None), "Second Life's hosts are not counted");
        assert!(limits.take(None).is_none());

        // a place given back at one host serves the others, not a full one
        second.pop();
        assert!(limits.has_room(&b) && limits.has_room(&Some("c".into())));
        assert!(!limits.has_room(&a));
        drop((first, second));
        limits.take(None);
        assert!(limits.hosts.is_empty(), "the hosts left behind are forgotten");
    }
    /// As many requests to `host` as there is room for.
    fn fill(limits: &mut HostLimits, host: &Bounded) -> Vec<Place> {
        let mut places = Vec::new();
        while limits.has_room(host) {
            places.push(limits.take(host.clone()).expect("a place"));
        }
        places
    }

    #[test]
    fn a_custom_number_replaces_both_limits_below_and_above_18() {
        let (a, b): (Bounded, Bounded) = (Some("a".into()), Some("b".into()));
        for n in [2, 10, 18, 60, 192] {
            let mut limits = HostLimits::new(AssetConnections::Custom(n));
            let first = fill(&mut limits, &a);
            assert_eq!(first.len(), n, "one host may have them all");
            assert!(!limits.has_room(&b), "{n} is for all the hosts together");
            assert!(limits.take(b.clone()).is_none());
            assert!(limits.has_room(&None), "Second Life's hosts follow the pace alone");
        }
        for mode in [AssetConnections::Adaptive, AssetConnections::Limited] {
            assert_eq!(fill(&mut HostLimits::new(mode), &a).len(), 18, "{mode:?}");
        }
    }

    #[test]
    fn a_new_number_counts_the_requests_already_under_way() {
        let a: Bounded = Some("a".into());
        let mut limits = HostLimits::default();
        let mut places = fill(&mut limits, &a);
        assert_eq!(places.len(), 18);

        limits.set(AssetConnections::Custom(40));
        places.extend(fill(&mut limits, &a));
        assert_eq!(places.len(), 40, "raised: 22 more");

        limits.set(AssetConnections::Custom(4));
        assert!(!limits.has_room(&a) && limits.take(a.clone()).is_none());
        places.truncate(4);
        assert!(!limits.has_room(&a), "lowered: none until fewer than 4 are left");
        places.truncate(3);
        places.extend(fill(&mut limits, &a));
        assert_eq!(places.len(), 4);

        limits.set(AssetConnections::Adaptive);
        places.extend(fill(&mut limits, &a));
        assert_eq!(places.len(), 18);
    }
}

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
//! connections are bounded to those of the Second Life viewer.
//!
//! The HTTP version cannot tell the two apart: the CDN is asked, and
//! answers, in HTTP/1.1 too. The host's name can, and is known before the
//! first request. This machine is not bounded either: nothing leaves it, and
//! the demo's asset server stands for the CDN.
//!
//! What is counted is the requests under way, each on one connection, by the
//! host asked: one that redirects to another host stays counted for the
//! first. A connection no request uses any more is closed after
//! `IDLE_TIMEOUT`, by a client of their own (`pool`).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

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

/// The connection pool of these hosts' client.
pub fn pool(builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    builder.pool_max_idle_per_host(PER_HOST).pool_idle_timeout(IDLE_TIMEOUT)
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

/// The connections to the bounded hosts: a permit for each request under way.
pub struct HostLimits {
    /// Their client (`pool`). None: the other hosts' client.
    pub http: Option<reqwest::Client>,
    per_host: usize,
    all: Arc<Semaphore>,
    hosts: HashMap<Arc<str>, Arc<Semaphore>>,
}

impl Default for HostLimits {
    fn default() -> HostLimits {
        HostLimits::new(PER_HOST, ALL_HOSTS)
    }
}

impl HostLimits {
    fn new(per_host: usize, all: usize) -> HostLimits {
        HostLimits {
            http: None,
            per_host,
            all: Arc::new(Semaphore::new(all)),
            hosts: HashMap::new(),
        }
    }

    /// The limits, with the hosts' own client.
    pub fn with_client(http: reqwest::Client) -> HostLimits {
        HostLimits {
            http: Some(http),
            ..HostLimits::default()
        }
    }

    /// `n` requests at once whatever the host (`AURORA_FETCH_SLOTS`).
    pub fn fixed(n: usize) -> HostLimits {
        HostLimits::new(n, n)
    }

    /// Whether one more request may go to `host` now.
    pub fn has_room(&self, host: &Bounded) -> bool {
        let Some(host) = host else {
            return true;
        };
        self.all.available_permits() > 0 && self.hosts.get(host).is_none_or(|s| s.available_permits() > 0)
    }

    /// The place of a request to `host`, given back when it is dropped. None
    /// when the host is not bounded, or has no room (`has_room` first).
    pub fn take(&mut self, host: Bounded) -> Option<[OwnedSemaphorePermit; 2]> {
        // (the hosts of the regions left behind)
        self.hosts.retain(|_, s| s.available_permits() < self.per_host);
        let own = self.hosts.entry(host?).or_insert_with(|| Arc::new(Semaphore::new(self.per_host)));
        let own = own.clone().try_acquire_owned().ok()?;
        Some([own, self.all.clone().try_acquire_owned().ok()?])
    }
}

/// For the log, at start.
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
}

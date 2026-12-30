//! Network adapters whose driver loses the link under many simultaneous
//! downloads, and the download mode that follows from them.
//!
//! Marvell AQtion (formerly Aquantia) 10 Gbit adapters dropped their
//! connection until a reboot during login or a teleport, while the adaptive
//! asset pace had up to 192 requests under way (#1545, #1546). With such an
//! adapter connected the downloads always keep the Legacy Viewer's bounded
//! connections (`aurora_net::AssetConnections::Limited`): Automatic means
//! limited, "Follow the connection" cannot be picked (a choice saved
//! before stays in the settings but is not applied), and a custom number
//! goes no higher than those connections. An adapter whose link is
//! down carries no download and cannot lose it: one that sits unplugged next
//! to the adapter in use (a second port of the motherboard) no longer holds
//! every download back. Read once at startup, before the network starts.

use crate::settings::{DownloadConnections, Settings};
use aurora_net::AssetConnections;
use std::ops::RangeInclusive;
use std::sync::OnceLock;

/// Words of an adapter's description that name a driver known to drop.
const DROPS_UNDER_LOAD: &[&str] = &["aqtion", "aquantia"];

/// A network adapter as Windows reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    pub description: String,
    /// False only when Windows says that its link is down or that it is
    /// not present: such an adapter carries nothing. Any other state (up,
    /// testing, dormant, unknown) may carry the downloads.
    pub may_carry: bool,
}

/// Whether the description names a driver known to drop.
fn drops_under_load(description: &str) -> bool {
    let d = description.to_lowercase();
    DROPS_UNDER_LOAD.iter().any(|w| d.contains(w))
}

/// The first description of an adapter known to drop whose link may carry
/// the downloads, if any.
pub fn needs_limited<'a>(adapters: impl IntoIterator<Item = &'a Adapter>) -> Option<&'a str> {
    adapters
        .into_iter()
        .find(|a| a.may_carry && drops_under_load(&a.description))
        .map(|a| a.description.as_str())
}

/// The custom numbers of downloads at once that apply on this computer: with
/// such an adapter, up to the limited mode's.
pub fn custom_range(detected: Option<&str>) -> RangeInclusive<u32> {
    let all = aurora_net::CUSTOM_FETCH_SLOTS;
    let most = match detected {
        Some(_) => aurora_net::LIMITED_FETCH_SLOTS,
        None => *all.end(),
    };
    *all.start() as u32..=most as u32
}

/// The download mode for a setting, its custom number and the adapter found,
/// if any: with such an adapter, never more than the limited mode's
/// downloads, whatever was chosen.
pub fn resolve(choice: DownloadConnections, at_once: u32, detected: Option<&str>) -> AssetConnections {
    match choice {
        DownloadConnections::Custom => {
            let range = custom_range(detected);
            AssetConnections::Custom(at_once.clamp(*range.start(), *range.end()) as usize)
        }
        _ if detected.is_some() => AssetConnections::Limited,
        DownloadConnections::Limited => AssetConnections::Limited,
        DownloadConnections::Automatic | DownloadConnections::Adaptive => AssetConnections::Adaptive,
    }
}

/// The mode of the settings on this computer.
pub fn mode(settings: &Settings) -> AssetConnections {
    resolve(settings.download_connections, settings.downloads_at_once, detected())
}

/// The mode the network starts with, telling once in the log when a saved
/// choice is not applied as it is because of the adapter.
pub fn startup_mode(settings: &Settings) -> AssetConnections {
    let mode = mode(settings);
    if let Some(name) = detected() {
        let saved = settings.downloads_at_once;
        match (settings.download_connections, mode) {
            (DownloadConnections::Adaptive, _) => {
                log::info!("download connections: \"follow the connection\" is saved, limited instead for {name:?} (#1545)");
            }
            (DownloadConnections::Custom, AssetConnections::Custom(n)) if n < saved as usize => {
                log::info!("download connections: {saved} at once is saved, {n} instead for {name:?} (#1545)");
            }
            _ => {}
        }
    }
    mode
}

static DETECTED: OnceLock<Option<String>> = OnceLock::new();

/// The adapter known to drop that this computer has, looked up once.
pub fn detected() -> Option<&'static str> {
    DETECTED
        .get_or_init(|| {
            // `AURORA_DEMO_NET_ADAPTER=<description>`: this adapter, with its
            // link up, instead of the computer's, to see the automatic mode
            // limited
            let adapters = match std::env::var("AURORA_DEMO_NET_ADAPTER") {
                Ok(name) if !name.trim().is_empty() => vec![Adapter {
                    description: name,
                    may_carry: true,
                }],
                _ => adapters(),
            };
            for idle in adapters.iter().filter(|a| !a.may_carry && drops_under_load(&a.description)) {
                log::info!(
                    "network adapter {:?}: link down, downloads not limited for it (#1545)",
                    idle.description
                );
            }
            let found = needs_limited(&adapters).map(str::to_owned);
            if let Some(name) = &found {
                log::info!("network adapter {name:?}: downloads limited (#1545)");
            }
            found
        })
        .as_deref()
}

/// The network adapters present and the state of their link
/// (GetAdaptersAddresses).
#[cfg(windows)]
fn adapters() -> Vec<Adapter> {
    use windows::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GAA_FLAG_SKIP_UNICAST, GetAdaptersAddresses,
        IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::{IfOperStatusDown, IfOperStatusLowerLayerDown, IfOperStatusNotPresent};
    use windows::Win32::Networking::WinSock::AF_UNSPEC;
    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    let flags = GAA_FLAG_SKIP_UNICAST | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    // (the list can grow between the two calls: a few tries)
    for _ in 0..3 {
        // u64 words keep the structures aligned
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let first = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: `buf` holds `size` writable bytes, aligned for the
        // structure; the call writes at most that and says how much it needs.
        let r = unsafe { GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(first), &mut size) };
        if r == ERROR_BUFFER_OVERFLOW {
            continue;
        }
        if r != 0 {
            log::warn!("network adapters: GetAdaptersAddresses failed ({r})");
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut node = first;
        while !node.is_null() {
            // SAFETY: a node of the list the call just wrote into `buf`,
            // which outlives this loop; its strings are NUL-terminated
            // inside the same buffer.
            let a = unsafe { &*node };
            if !a.Description.is_null()
                && let Ok(d) = unsafe { a.Description.to_string() }
            {
                let carries_nothing = [IfOperStatusDown, IfOperStatusLowerLayerDown, IfOperStatusNotPresent].contains(&a.OperStatus);
                out.push(Adapter {
                    description: d,
                    may_carry: !carries_nothing,
                });
            }
            node = a.Next;
        }
        return out;
    }
    log::warn!("network adapters: the list kept growing");
    Vec::new()
}

#[cfg(not(windows))]
fn adapters() -> Vec<Adapter> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connected(names: &[&str]) -> Vec<Adapter> {
        names
            .iter()
            .map(|name| Adapter {
                description: (*name).to_owned(),
                may_carry: true,
            })
            .collect()
    }

    #[test]
    fn aqtion_and_aquantia_adapters_are_found_whatever_their_case() {
        let names = connected(&["Intel(R) Ethernet Controller I226-V", "Marvell AQtion 10Gbit Network Adapter"]);
        assert_eq!(needs_limited(&names), Some("Marvell AQtion 10Gbit Network Adapter"));
        assert!(needs_limited(&connected(&["Aquantia AQC107 NBase-T/IEEE 802.3bz Ethernet Controller"])).is_some());
        assert!(needs_limited(&connected(&["MARVELL AQTION 5GBIT"])).is_some());
    }

    /// An AQtion port left unplugged next to the adapter in use carries no
    /// download: the downloads keep the adaptive pace. Plugged in, or in a
    /// state Windows does not call down, it limits them as before.
    #[test]
    fn only_an_aqtion_whose_link_may_carry_limits_the_downloads() {
        let mut adapters = connected(&["Intel(R) Ethernet Controller (3) I225-V", "Marvell AQtion 10Gbit Network Adapter"]);
        adapters[1].may_carry = false;
        assert_eq!(needs_limited(&adapters), None);
        assert_eq!(
            resolve(DownloadConnections::Automatic, 24, needs_limited(&adapters)),
            AssetConnections::Adaptive
        );
        adapters[1].may_carry = true;
        assert_eq!(needs_limited(&adapters), Some("Marvell AQtion 10Gbit Network Adapter"));
        // a second AQtion port connected while the first is down
        adapters[1].may_carry = false;
        adapters.extend(connected(&["Marvell AQtion 10Gbit Network Adapter #2"]));
        assert_eq!(needs_limited(&adapters), Some("Marvell AQtion 10Gbit Network Adapter #2"));
    }

    #[test]
    fn other_adapters_keep_the_adaptive_pace() {
        let names = [
            "Realtek PCIe 2.5GbE Family Controller",
            "Intel(R) Wi-Fi 6E AX211 160MHz",
            "Hyper-V Virtual Ethernet Adapter",
            "Software Loopback Interface 1",
        ];
        assert_eq!(needs_limited(&connected(&names)), None);
        assert_eq!(needs_limited(&[]), None);
    }

    #[test]
    fn without_the_adapter_each_choice_keeps_its_mode() {
        use DownloadConnections::*;
        assert_eq!(resolve(Automatic, 60, None), AssetConnections::Adaptive);
        assert_eq!(resolve(Adaptive, 60, None), AssetConnections::Adaptive);
        assert_eq!(resolve(Limited, 60, None), AssetConnections::Limited);
        for n in [2, 18, 60, 192] {
            assert_eq!(resolve(Custom, n, None), AssetConnections::Custom(n as usize));
        }
    }

    #[test]
    fn with_the_adapter_no_choice_goes_past_the_limited_one() {
        use DownloadConnections::*;
        let aqtion = Some("Marvell AQtion 10Gbit Network Adapter");
        assert_eq!(resolve(Automatic, 60, aqtion), AssetConnections::Limited);
        assert_eq!(resolve(Limited, 60, aqtion), AssetConnections::Limited);
        // "follow the connection" saved before: limited, the setting itself
        // is left as it was
        assert_eq!(resolve(Adaptive, 60, aqtion), AssetConnections::Limited);
        // a custom number: 24 at most, a lower one as it is
        assert_eq!(custom_range(aqtion), 2..=24);
        assert_eq!(resolve(Custom, 192, aqtion), AssetConnections::Custom(24));
        assert_eq!(resolve(Custom, 6, aqtion), AssetConnections::Custom(6));
    }
}

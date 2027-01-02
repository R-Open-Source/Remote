//! User-initiated discovery of Reign's public Route listener. No credentials,
//! persistent trust, or application requests are involved. Only the native
//! network configuration supplies destinations. A match is NOT a trusted host.
use reign_client::{NativeClient, route::address::DEFAULT_PORT};
use std::{collections::HashSet, net::Ipv4Addr, time::Duration};
use tokio::{task::JoinSet, time::timeout};

const LIMIT: usize = 12;
const WINDOW: usize = 32;
// Leave room for the second TLS flight. A healthy mobile connection can
// take more than 500 ms even when the server answers immediately.
const WAIT: Duration = Duration::from_millis(1250);

#[cfg(unix)]
fn interfaces() -> impl Iterator<Item = (Ipv4Addr, u8)> {
    use nix::{ifaddrs::getifaddrs, net::if_::InterfaceFlags as Flags};
    getifaddrs().into_iter().flatten().filter_map(|nic| {
        // Stick to Wi-Fi and Ethernet. Cellular, bridges, peer-to-peer,
        // tunnel and loopback adapters are not LAN discovery domains.
        if !nic.flags.contains(Flags::IFF_UP | Flags::IFF_BROADCAST)
            || nic
                .flags
                .intersects(Flags::IFF_LOOPBACK | Flags::IFF_POINTOPOINT)
            || !["en", "eth", "wl"]
                .iter()
                .any(|p| nic.interface_name.starts_with(p))
        {
            return None;
        }
        let ip = nic.address?.as_sockaddr_in()?.ip();
        let mask = u32::from(nic.netmask?.as_sockaddr_in()?.ip());
        let prefix = mask.leading_ones();
        (mask == u32::MAX.checked_shl(32 - prefix).unwrap_or(0)).then_some((ip, prefix as u8))
    })
}

#[cfg(windows)]
fn interfaces() -> impl Iterator<Item = (Ipv4Addr, u8)> {
    use netdev::interface::types::InterfaceType::*;
    netdev::get_interfaces()
        .into_iter()
        .filter(|nic| {
            nic.is_up()
                && !nic.is_point_to_point()
                && !nic.is_loopback()
                && matches!(
                    nic.if_type,
                    Ethernet | Wireless80211 | GigabitEthernet | FastEthernetT | FastEthernetFx
                )
        })
        .flat_map(|nic| {
            nic.ipv4
                .into_iter()
                .map(|net| (net.addr(), net.prefix_len()))
        })
}

// Even on a large LAN only consider the device's own /24, or the actual
// network when smaller. Never widen a prefix. Interleave Wi-Fi and Ethernet.
fn local_addresses(nics: impl Iterator<Item = (Ipv4Addr, u8)>) -> Vec<Ipv4Addr> {
    let mut unique = HashSet::new();
    let mut networks = Vec::new();
    let mut endpoints = Vec::new();
    for (local, prefix) in nics {
        if !local.is_private() || !(1..=30).contains(&prefix) {
            continue;
        }
        let size = 1u32 << (32 - prefix.max(24));
        let base = u32::from(local) & !(size - 1);
        if !networks.contains(&(base, size)) && networks.len() < 2 {
            networks.push((base, size));
            endpoints.push(local);
        }
    }
    for offset in 1..255 {
        for &(base, size) in &networks {
            if offset < size - 1 {
                endpoints.push(Ipv4Addr::from(base + offset));
            }
        }
    }
    endpoints.retain(|ip| unique.insert(*ip));
    endpoints
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchEnd {
    Complete,
    NoNetwork,
    Permission,
    TimedOut,
}

/// This is the same Reign SDK probe used before first pairing. It requests
/// Route/1 and deliberately terminates TLS after receiving the candidate root.
/// Selection always goes through the normal independent pin check afterwards.
async fn candidate(address: String) -> Result<Option<String>, SearchEnd> {
    match timeout(WAIT, NativeClient::discover(&address)).await {
        Ok(Ok(_)) => Ok(Some(address)),
        Ok(Err(e))
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|err| err.kind() == std::io::ErrorKind::PermissionDenied) =>
        {
            Err(SearchEnd::Permission)
        }
        _ => Ok(None),
    }
}

async fn find(
    addresses: impl IntoIterator<Item = String>,
    mut found: impl FnMut(String),
) -> SearchEnd {
    let mut checks = JoinSet::new();
    let mut addresses = addresses.into_iter();
    let mut accepted = 0;
    let mut denied = false;
    loop {
        while checks.len() < WINDOW {
            let Some(address) = addresses.next() else {
                break;
            };
            checks.spawn(candidate(address));
        }
        match checks.join_next().await {
            None => {
                return if denied && accepted == 0 {
                    SearchEnd::Permission
                } else {
                    SearchEnd::Complete
                };
            }
            Some(Ok(Ok(Some(address)))) => {
                found(address);
                accepted += 1;
                if accepted == LIMIT {
                    return SearchEnd::Complete;
                }
            }
            Some(Ok(Err(SearchEnd::Permission))) => denied = true,
            _ => {}
        }
    }
}

/// Only Reign's fixed Route endpoint is eligible. Dropping this future also
/// drops the JoinSet and cancels outstanding SDK discovery calls.
pub async fn discover(found: impl FnMut(String)) -> SearchEnd {
    let mut local = local_addresses(interfaces());
    let no_lan = local.is_empty();
    if cfg!(any(target_os = "macos", windows)) {
        local.insert(0, Ipv4Addr::LOCALHOST);
    }
    let urls = local
        .into_iter()
        .map(|ip| format!("route://{ip}:{DEFAULT_PORT}"));
    let end = timeout(Duration::from_secs(21), find(urls, found))
        .await
        .unwrap_or(SearchEnd::TimedOut);
    if no_lan && end == SearchEnd::Complete {
        SearchEnd::NoNetwork
    } else {
        end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_private_lan_and_never_widen_the_actual_network() {
        let local =
            |ip: &str, prefix| local_addresses(std::iter::once((ip.parse().unwrap(), prefix)));
        for ip in [
            "127.0.0.1",
            "198.51.100.16",
            "100.64.0.2",
            "169.254.12.1",
            "224.0.0.251",
            "0.0.0.0",
            "8.8.8.8",
        ] {
            assert!(local(ip, 24).is_empty(), "{ip}");
        }
        for prefix in [0, 31, 32, 33] {
            assert!(local("192.168.10.1", prefix).is_empty());
        }
        let narrow = local("192.168.1.130", 30);
        assert_eq!(
            narrow,
            [
                Ipv4Addr::new(192, 168, 1, 130),
                Ipv4Addr::new(192, 168, 1, 129)
            ]
        );
        let wide = local("10.42.8.99", 8);
        assert_eq!(wide.len(), 254);
        assert!(wide.iter().all(|ip| ip.octets()[..3] == [10, 42, 8]));
        assert_eq!(wide[0], Ipv4Addr::new(10, 42, 8, 99));
    }

    #[test]
    fn overlapping_adapters_are_deduplicated_and_bounded() {
        let result = local_addresses(
            [
                (Ipv4Addr::new(172, 18, 0, 2), 24),
                (Ipv4Addr::new(172, 18, 0, 3), 24),
                (Ipv4Addr::new(192, 168, 10, 4), 28),
                (Ipv4Addr::new(10, 25, 0, 3), 16),
            ]
            .into_iter(),
        );
        assert_eq!(result.len(), 254 + 14);
        assert_eq!(result.iter().collect::<HashSet<_>>().len(), result.len());
        assert!(result.iter().all(|ip| !matches!(ip.octets()[0], 10)));
    }

    #[tokio::test]
    async fn open_port_is_not_a_server() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = format!("route://{}", listener.local_addr().unwrap());
        let plain = tokio::spawn(async move {
            let (s, _) = listener.accept().await.unwrap();
            s.writable().await.unwrap();
            let _ = s.try_write(b"HTTP/1.0 200 OK\r\n\r\n");
        });
        let end = find([addr], |_| panic!("plain TCP must not appear")).await;
        assert_eq!(end, SearchEnd::Complete);
        plain.await.unwrap();
    }

    #[tokio::test]
    async fn cancellation_closes_pending_route_discovery() {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = format!("route://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(find([addr], |_| panic!("no candidate expected")));
        let (mut stream, _) = timeout(Duration::from_secs(2), listener.accept())
            .await
            .unwrap()
            .unwrap();
        task.abort();
        let _ = task.await;
        let mut data = Vec::new();
        let _ = timeout(Duration::from_secs(2), stream.read_to_end(&mut data))
            .await
            .unwrap();
    }

    #[tokio::test]
    #[ignore = "requires a disposable Reign on loopback"]
    async fn real_local_reign_is_discoverable_without_login() {
        let port: u16 = std::env::var("REMOTE_TEST_REIGN_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let address = format!("route://127.0.0.1:{port}");
        let mut hits = vec![];
        let end = find([address.clone()], |hit| hits.push(hit)).await;
        assert_eq!(end, SearchEnd::Complete);
        assert_eq!(hits, [address]);

        // Relay only this disposable loopback listener. A delayed TLS
        // response previously made a reachable Android server disappear.
        let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let slow = format!("route://{}", proxy.local_addr().unwrap());
        let relay = tokio::spawn(async move {
            let (mut incoming, _) = proxy.accept().await.unwrap();
            tokio::time::sleep(Duration::from_millis(600)).await;
            let mut upstream = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .unwrap();
            let _ = tokio::io::copy_bidirectional(&mut incoming, &mut upstream).await;
        });
        hits.clear();
        let end = find([slow.clone()], |hit| hits.push(hit)).await;
        assert_eq!(end, SearchEnd::Complete);
        assert_eq!(hits, [slow]);
        relay.abort();
        let _ = relay.await;
    }
}

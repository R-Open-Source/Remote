use std::net::IpAddr;

/// Apply the same policy when publishing and dialing. A peer cannot supply a
/// scope ID for one of our interfaces, so link-local addresses are unusable.
pub(crate) fn eligible(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !v4.is_loopback()
                && !v4.is_link_local()
                && !v4.is_documentation()
                && !matches!(
                    v4.octets(),
                    [0 | 224..=255, ..] | [192, 0, 0, _] | [192, 88, 99, _] | [198, 18..=19, ..]
                )
        }
        // Allow native unicast and ULA only. Exclude special-use, documentation
        // and transition prefixes, including encapsulated IPv4 destinations.
        IpAddr::V6(v6) => {
            v6.is_unique_local()
                || (matches!(v6.segments()[0], 0x2000..=0x3fff)
                    && !matches!(
                        v6.segments(),
                        [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..]
                    ))
        }
    }
}

#[cfg(unix)]
fn interfaces() -> impl Iterator<Item = IpAddr> {
    use nix::{ifaddrs::getifaddrs, net::if_::InterfaceFlags};

    // Enumeration failure leaves the session eligible for Relay.
    getifaddrs().into_iter().flatten().filter_map(|interface| {
        if !interface.flags.contains(InterfaceFlags::IFF_UP)
            || interface.flags.contains(InterfaceFlags::IFF_LOOPBACK)
        {
            return None;
        }
        let addr = interface.address?;
        addr.as_sockaddr_in()
            .map(|a| IpAddr::V4(a.ip()))
            .or_else(|| addr.as_sockaddr_in6().map(|a| IpAddr::V6(a.ip())))
    })
}

#[cfg(windows)]
fn interfaces() -> impl Iterator<Item = IpAddr> {
    netdev::get_interfaces()
        .into_iter()
        .filter(|interface| interface.is_up() && !interface.is_loopback())
        .flat_map(|interface| interface.ip_addrs())
}

pub(crate) fn local_ips() -> Vec<IpAddr> {
    let mut ips: Vec<_> = interfaces().filter(|ip| eligible(*ip)).collect();
    ips.sort_unstable();
    ips.dedup();
    ips
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_lan_vpn_and_public_unicast() {
        for ip in [
            "10.1.2.3",
            "172.16.0.2",
            "192.168.0.5",
            "100.64.12.3",
            "fd7a:115c:a1e0::1",
            "8.8.8.8",
            "2606:4700:4700::1111",
        ] {
            assert!(eligible(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn rejects_non_peer_destinations() {
        for ip in [
            "0.0.0.0",
            "0.1.2.3",
            "127.0.0.2",
            "169.254.169.254",
            "224.0.0.5",
            "255.255.255.255",
            "192.0.2.3",
            "198.18.1.2",
            "::",
            "::1",
            "ff02::1",
            "fe80::2",
            "::ffff:127.0.0.1",
            "64:ff9b::7f00:1",
            "2002:7f00:1::",
            "2001:db8::1",
            "3fff:fff::1",
        ] {
            assert!(!eligible(ip.parse().unwrap()), "{ip}");
        }
    }
}

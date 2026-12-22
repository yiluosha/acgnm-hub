//! Which machines may talk to us: only those on the same private network as this one.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Iface {
    pub ip: Ipv4Addr,
    pub mask: Ipv4Addr,
}

pub fn is_private(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

pub fn interfaces() -> Vec<Iface> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(a) if !a.ip.is_loopback() => Some(Iface { ip: a.ip, mask: a.netmask }),
            _ => None,
        })
        .collect()
}

/// Private addresses of this machine, the one used for the normal network connection first.
pub fn own_addresses() -> Vec<Ipv4Addr> {
    // Connecting a UDP socket sends nothing; it only asks the system which address it would use.
    let main = UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("192.0.2.1:9").and_then(|_| s.local_addr())).ok().map(|a| a.ip());
    let mut v: Vec<Ipv4Addr> = interfaces().into_iter().map(|i| i.ip).filter(|ip| is_private(*ip) && !ip.is_link_local()).collect();
    v.sort_by_key(|ip| (Some(IpAddr::V4(*ip)) != main, *ip));
    v.dedup();
    v
}

/// `local` is the address the peer connected to. Both must be on one private subnet of this machine, so a
/// public address, a port forwarded by a router, or a neighbour network doesn't get in.
pub fn may_connect(peer: SocketAddr, local: SocketAddr, ifaces: &[Iface]) -> bool {
    let (IpAddr::V4(p), IpAddr::V4(l)) = (peer.ip(), local.ip()) else { return false };
    if p.is_loopback() && l.is_loopback() {
        return true;
    }
    is_private(l) && ifaces.iter().any(|i| i.ip == l && u32::from(i.mask) != 0 && u32::from(i.ip) & u32::from(i.mask) == u32::from(p) & u32::from(i.mask))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_private_subnet() {
        let ifs = [
            Iface { ip: Ipv4Addr::new(192, 168, 1, 10), mask: Ipv4Addr::new(255, 255, 255, 0) },
            Iface { ip: Ipv4Addr::new(140, 113, 5, 6), mask: Ipv4Addr::new(255, 255, 255, 0) },
        ];
        let ok = |p: &str, l: &str| may_connect(format!("{p}:5000").parse().unwrap(), format!("{l}:8730").parse().unwrap(), &ifs);
        assert!(ok("192.168.1.22", "192.168.1.10"));
        assert!(ok("127.0.0.1", "127.0.0.1"));
        assert!(!ok("192.168.2.22", "192.168.1.10"), "another subnet");
        assert!(!ok("8.8.8.8", "192.168.1.10"), "port forwarded from the internet");
        assert!(!ok("140.113.5.7", "140.113.5.6"), "public address, even if nearby");
        assert!(!ok("192.168.1.22", "192.168.1.99"), "not an address of ours");
    }
}

use mdns_sd::{ServiceDaemon, ServiceInfo};
use std::collections::HashMap;
use std::net::IpAddr;

pub const SERVICE_TYPE: &str = "_ecosystem._tcp.local.";

pub struct DiscoveryAdvertiser {
    daemon: ServiceDaemon,
    fullname: String,
}

fn is_virtual_or_unusable_iface(name: &str, ip: IpAddr) -> bool {
    let ipv4 = match ip {
        IpAddr::V4(v4) => v4,
        IpAddr::V6(_) => return true,
    };
    if ipv4.is_loopback() || ipv4.is_link_local() || ipv4.is_unspecified() {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    const VIRTUAL_MARKERS: &[&str] = &[
        "vethernet",
        "wsl",
        "docker",
        "hyper-v",
        "virbr",
        "vbox",
        "vmware",
        "tailscale",
        "zerotier",
        "br-",
        "wg",
        "tun",
        "tap",
    ];
    VIRTUAL_MARKERS.iter().any(|m| lower.contains(m))
}

fn select_lan_ipv4_addrs() -> Vec<String> {
    let mut selected = Vec::new();
    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (name, ip) in ifaces {
            if !is_virtual_or_unusable_iface(&name, ip) {
                let s = ip.to_string();
                if !selected.contains(&s) {
                    selected.push(s);
                }
            }
        }
    }
    if selected.is_empty() {
        if let Ok(ip) = local_ip_address::local_ip() {
            selected.push(ip.to_string());
        } else {
            selected.push("127.0.0.1".to_string());
        }
    }
    selected
}

impl DiscoveryAdvertiser {
    /// Advertises `_ecosystem._tcp.local.` on the LAN so Android Phones and Android TVs
    /// can discover this PC without manual IP entry.
    pub fn start(
        device_id: &str,
        device_name: &str,
        port: u16,
        fingerprint: &str,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let daemon = ServiceDaemon::new()?;
        let host_label = format!("{}.local.", sanitize_hostname(device_name));
        let addrs = select_lan_ipv4_addrs();
        let ip_list = addrs.join(",");

        let mut properties = HashMap::new();
        properties.insert("device_id".to_string(), device_id.to_string());
        properties.insert("device_type".to_string(), "pc".to_string());
        properties.insert("fingerprint".to_string(), fingerprint.to_string());
        properties.insert("proto".to_string(), "1.1".to_string());
        properties.insert("protocol".to_string(), "2".to_string());

        let service_info = ServiceInfo::new(
            SERVICE_TYPE,
            device_name,
            &host_label,
            addrs.as_slice(),
            port,
            Some(properties),
        )?
        .enable_addr_auto();

        let fullname = service_info.get_fullname().to_string();
        daemon.register(service_info)?;
        println!(
            "[Ecosystem][mDNS] Registered {} at [{}]:{} (fp: {})",
            fullname, ip_list, port, fingerprint
        );

        Ok(Self { daemon, fullname })
    }

    pub fn shutdown(self) {
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

fn sanitize_hostname(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    if cleaned.is_empty() {
        "ecosystem-pc".to_string()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn filters_virtual_loopback_link_local_and_ipv6_interfaces() {
        assert!(is_virtual_or_unusable_iface(
            "lo",
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))
        ));
        assert!(is_virtual_or_unusable_iface(
            "eth0",
            IpAddr::V4(Ipv4Addr::new(169, 254, 1, 10))
        ));
        assert!(is_virtual_or_unusable_iface(
            "vEthernet (WSL)",
            IpAddr::V4(Ipv4Addr::new(172, 24, 16, 1))
        ));
        assert!(is_virtual_or_unusable_iface(
            "docker0",
            IpAddr::V4(Ipv4Addr::new(172, 17, 0, 1))
        ));
        assert!(is_virtual_or_unusable_iface(
            "wlan0",
            IpAddr::V6(Ipv6Addr::LOCALHOST)
        ));
        assert!(!is_virtual_or_unusable_iface(
            "wlan0",
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 42))
        ));
        assert!(!is_virtual_or_unusable_iface(
            "Wi-Fi",
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 42))
        ));
    }
}

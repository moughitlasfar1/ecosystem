use mdns_sd::{ServiceDaemon, ServiceInfo};
use std::collections::HashMap;

pub const SERVICE_TYPE: &str = "_ecosystem._tcp.local.";

pub struct DiscoveryAdvertiser {
    daemon: ServiceDaemon,
    fullname: String,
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
        let ip = local_ip_address::local_ip()
            .map(|addr| addr.to_string())
            .unwrap_or_else(|_| "127.0.0.1".to_string());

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
            &ip,
            port,
            Some(properties),
        )?;

        let fullname = service_info.get_fullname().to_string();
        daemon.register(service_info)?;
        println!(
            "[Ecosystem][mDNS] Registered {} at {}:{} (fp: {})",
            fullname, ip, port, fingerprint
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

//! Options for the Render Bridge server the app manages, saved as
//! `server.json` in the installation folder. The server reads the same file
//! (`load_server_options` in `comfy_mcp_server.py`) and applies the same
//! limits; a variable set in the environment that starts it wins.

use std::fs;
use std::io::{self, Read};
use std::net::Ipv4Addr;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub(crate) const FILE: &str = "server.json";
const MAX_BYTES: u64 = 64 * 1024;

/// Name, unit, default, minimum and maximum, in the server's order.
pub(crate) const LIMITS: [(&str, &str, f64, f64, f64); 7] = [
    ("idle_unload_min", "minutes", 10.0, 0.0, 1440.0),
    ("job_timeout_min", "minutes", 15.0, 1.0, 1440.0),
    ("queue_wait_max_min", "minutes", 240.0, 1.0, 10080.0),
    ("download_link_days", "days", 1.0, 0.01, 30.0),
    ("upload_max_mb", "MiB", 2048.0, 1.0, 65536.0),
    ("min_free_vram_gb", "GB", 2.0, 0.0, 256.0),
    ("min_free_ram_gb", "GB", 8.0, 0.0, 1024.0),
];

/// Whether an option belongs to the memory safety net.
pub(crate) fn is_memory_option(name: &str) -> bool {
    name.starts_with("min_free_")
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ServerOptions {
    /// Desktop-only timeout, configured in server.json.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_stop_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_unload_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_timeout_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_wait_max_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_link_days: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_max_mb: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_free_vram_gb: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_free_ram_gb: Option<f64>,
    /// Let a job run partly in system RAM when the GPU is short. Unset means
    /// on, the server's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ram_fallback: Option<bool>,
    /// A private IPv4 address of this computer to listen on as well as
    /// 127.0.0.1, so agents on other devices can connect. Empty: this PC only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub network_address: String,
    /// Ask Ollama and LM Studio on this computer to unload their models
    /// before each image job, so both fit on one GPU.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unload_local_llms: bool,
}

impl ServerOptions {
    pub(crate) fn value(&self, name: &str) -> Option<f64> {
        match name {
            "idle_unload_min" => self.idle_unload_min,
            "job_timeout_min" => self.job_timeout_min,
            "queue_wait_max_min" => self.queue_wait_max_min,
            "download_link_days" => self.download_link_days,
            "upload_max_mb" => self.upload_max_mb,
            "min_free_vram_gb" => self.min_free_vram_gb,
            "min_free_ram_gb" => self.min_free_ram_gb,
            _ => None,
        }
    }

    pub(crate) fn value_mut(&mut self, name: &str) -> Option<&mut Option<f64>> {
        match name {
            "idle_unload_min" => Some(&mut self.idle_unload_min),
            "job_timeout_min" => Some(&mut self.job_timeout_min),
            "queue_wait_max_min" => Some(&mut self.queue_wait_max_min),
            "download_link_days" => Some(&mut self.download_link_days),
            "upload_max_mb" => Some(&mut self.upload_max_mb),
            "min_free_vram_gb" => Some(&mut self.min_free_vram_gb),
            "min_free_ram_gb" => Some(&mut self.min_free_ram_gb),
            _ => None,
        }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self
            .idle_stop_min
            .is_some_and(|value| !(0.0..=1440.0).contains(&value))
        {
            return Err("idle_stop_min must be a number from 0 to 1440.".into());
        }
        for (name, _, _, low, high) in LIMITS {
            if let Some(value) = self.value(name)
                && !(value.is_finite() && (low..=high).contains(&value))
            {
                return Err(format!(
                    "{} must be a number from {low} to {high}.",
                    label(name)
                ));
            }
        }
        if !self.network_address.is_empty() && !private_network_address(&self.network_address) {
            return Err("Choose a private IPv4 address of this computer for network access, such as 192.168.x.x, 10.x.x.x, or a Tailscale 100.x.x.x address.".into());
        }
        Ok(())
    }
}

/// The environment variable that overrides an option.
pub(crate) fn variable(name: &str) -> &'static str {
    match name {
        "idle_unload_min" => "IDLE_UNLOAD_MIN",
        "job_timeout_min" => "JOB_TIMEOUT_MIN",
        "queue_wait_max_min" => "QUEUE_WAIT_MAX_MIN",
        "download_link_days" => "DOWNLOAD_LINK_DAYS",
        "min_free_vram_gb" => "MIN_FREE_VRAM_GB",
        "min_free_ram_gb" => "MIN_FREE_RAM_GB",
        _ => "UPLOAD_MAX_MB",
    }
}

/// A readable name for an option.
pub(crate) fn label(name: &str) -> &'static str {
    match name {
        "idle_unload_min" => "Unload models after idle",
        "job_timeout_min" => "Job time limit",
        "queue_wait_max_min" => "Longest queue wait",
        "download_link_days" => "Download links last",
        "upload_max_mb" => "Largest upload",
        "min_free_vram_gb" => "Keep this much VRAM free",
        "min_free_ram_gb" => "Keep this much RAM free",
        _ => "Setting",
    }
}

/// Home and office networks, and the shared range Tailscale uses.
pub(crate) fn private_network_address(value: &str) -> bool {
    let Ok(address) = value.parse::<Ipv4Addr>() else {
        return false;
    };
    let [a, b, ..] = address.octets();
    a == 10
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 100 && (64..=127).contains(&b))
}

pub(crate) fn load(data: &Path) -> Result<ServerOptions, String> {
    let unreadable = || "The server options file could not be read.".to_owned();
    let file = match fs::File::open(data.join(FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(ServerOptions::default());
        }
        Err(_) => return Err(unreadable()),
    };
    let mut content = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut content)
        .map_err(|_| unreadable())?;
    if content.len() as u64 > MAX_BYTES {
        return Err(unreadable());
    }
    let options: ServerOptions = serde_json::from_slice(&content).map_err(|_| {
        "The server options file is not valid. Save the server options again.".to_owned()
    })?;
    options.validate()?;
    Ok(options)
}

pub(crate) fn save(data: &Path, options: &ServerOptions) -> Result<(), String> {
    options.validate()?;
    let path = data.join(FILE);
    if *options == ServerOptions::default() {
        return match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err("The server options could not be saved.".into()),
        };
    }
    let mut content = serde_json::to_vec_pretty(options)
        .map_err(|_| "The server options could not be saved.".to_owned())?;
    content.push(b'\n');
    crate::setup::atomic_write(&path, &content)
        .map_err(|_| "The server options could not be saved.".into())
}

#[cfg(windows)]
pub(crate) fn set_memory_options(
    data: &Path,
    ram_fallback: bool,
    min_free_ram_gb: Option<f64>,
) -> Result<ServerOptions, String> {
    let mut options = load(data)?;
    options.ram_fallback = (!ram_fallback).then_some(false);
    if let Some(reserve) = min_free_ram_gb {
        options.min_free_ram_gb = Some(reserve);
    }
    save(data, &options)?;
    Ok(options)
}

/// The address other devices use, when network access is on.
pub(crate) fn network_mcp_url(options: &ServerOptions, port: u16) -> Option<String> {
    (!options.network_address.is_empty())
        .then(|| format!("http://{}:{port}/mcp", options.network_address))
}

/// A private IPv4 address of one of this computer's network adapters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalAddress {
    pub address: String,
    /// The adapter is Tailscale's, which encrypts the connection. Other
    /// 100.64.0.0/10 addresses can be a provider's shared network.
    pub tailscale: bool,
}

/// IPv4 addresses of this computer's network adapters that are private.
#[cfg(windows)]
pub(crate) fn local_private_addresses() -> Vec<LocalAddress> {
    use windows::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
    use windows::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
        GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    let mut buffer: Vec<u64>;
    let mut attempts = 0;
    loop {
        buffer = vec![0; (size as usize).div_ceil(8)];
        let result = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_INET.0),
                flags,
                None,
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
            )
        };
        if result == ERROR_BUFFER_OVERFLOW.0 && attempts < 3 {
            attempts += 1;
            continue;
        }
        if result != 0 {
            return Vec::new();
        }
        break;
    }
    let mut found: Vec<LocalAddress> = Vec::new();
    // The list lives in `buffer`, which outlives this walk.
    let mut adapter = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    unsafe {
        while let Some(current) = adapter.as_ref() {
            if current.OperStatus == IfOperStatusUp {
                // Both names are NUL-terminated strings inside `buffer`.
                let named = |name: windows::core::PWSTR| {
                    !name.is_null()
                        && name
                            .to_string()
                            .is_ok_and(|text| text.contains("Tailscale"))
                };
                let tailscale = named(current.Description) || named(current.FriendlyName);
                let mut unicast = current.FirstUnicastAddress;
                while let Some(entry) = unicast.as_ref() {
                    let socket = entry.Address.lpSockaddr;
                    if !socket.is_null() && (*socket).sa_family == AF_INET {
                        let address = &*socket.cast::<SOCKADDR_IN>();
                        let ip = Ipv4Addr::from(u32::from_be(address.sin_addr.S_un.S_addr));
                        let text = ip.to_string();
                        if private_network_address(&text)
                            && !found.iter().any(|known| known.address == text)
                        {
                            found.push(LocalAddress {
                                address: text,
                                tailscale,
                            });
                        }
                    }
                    unicast = entry.Next;
                }
            }
            adapter = current.Next;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn memory_options_preserve_other_settings_and_reject_invalid_updates() {
        let data = tempfile::tempdir().unwrap();
        let original = ServerOptions {
            idle_stop_min: Some(12.0),
            min_free_ram_gb: Some(10.0),
            ..ServerOptions::default()
        };
        save(data.path(), &original).unwrap();
        let saved = set_memory_options(data.path(), false, None).unwrap();
        assert_eq!(saved.ram_fallback, Some(false));
        assert_eq!(saved.min_free_ram_gb, Some(10.0));
        assert_eq!(saved.idle_stop_min, original.idle_stop_min);
        assert!(set_memory_options(data.path(), true, Some(-1.0)).is_err());
        assert_eq!(load(data.path()).unwrap(), saved);
        let updated = set_memory_options(data.path(), true, Some(12.5)).unwrap();
        assert_eq!(updated.ram_fallback, None);
        assert_eq!(updated.min_free_ram_gb, Some(12.5));
        assert_eq!(load(data.path()).unwrap(), updated);
    }

    #[test]
    fn saves_only_changed_options_and_reads_them_back() {
        let data = tempfile::tempdir().unwrap();
        assert_eq!(load(data.path()).unwrap(), ServerOptions::default());
        let options = ServerOptions {
            idle_unload_min: Some(0.0),
            network_address: "192.168.1.20".into(),
            ..ServerOptions::default()
        };
        save(data.path(), &options).unwrap();
        let text = fs::read_to_string(data.path().join(FILE)).unwrap();
        assert!(text.contains("idle_unload_min") && !text.contains("upload_max_mb"));
        assert_eq!(load(data.path()).unwrap(), options);
        save(data.path(), &ServerOptions::default()).unwrap();
        assert!(!data.path().join(FILE).exists());
    }

    #[test]
    fn refuses_public_addresses_and_out_of_range_values() {
        for address in [
            "8.8.8.8",
            "0.0.0.0",
            "127.0.0.1",
            "172.32.0.1",
            "100.128.0.1",
            "fd00::1",
            "x",
        ] {
            let options = ServerOptions {
                network_address: address.into(),
                ..ServerOptions::default()
            };
            assert!(options.validate().is_err(), "{address}");
        }
        for address in [
            "10.1.2.3",
            "172.16.0.1",
            "192.168.0.9",
            "100.64.0.1",
            "100.127.255.1",
        ] {
            assert!(private_network_address(address), "{address}");
        }
        let options = ServerOptions {
            download_link_days: Some(31.0),
            ..ServerOptions::default()
        };
        assert!(options.validate().is_err());
        let data = tempfile::tempdir().unwrap();
        fs::write(data.path().join(FILE), br#"{"mcp_host":"0.0.0.0"}"#).unwrap();
        assert!(load(data.path()).is_err());
        assert!(save(data.path(), &options).is_err());
    }
}

use std::collections::BTreeSet;

use crate::catalog::Hardware;
use crate::rules::Env;

pub fn vendors<I>(pnp_ids: I) -> BTreeSet<Hardware>
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    pnp_ids
        .into_iter()
        .filter_map(|id| {
            let id = id.as_ref().to_ascii_uppercase();
            let start = id.find("VEN_")? + 4;
            match id.get(start..start + 4)? {
                "10DE" => Some(Hardware::Nvidia),
                "1002" => Some(Hardware::Amd),
                "8086" => Some(Hardware::Intel),
                _ => None,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Detected {
    pub devices: Vec<Device>,
    pub env: Env,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Gpu,
    Cpu,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub kind: DeviceKind,
    pub name: String,
    pub vendor: Option<Hardware>,
}

pub fn devices(adapters: &[(String, String)], cpu: Option<(String, String)>) -> Vec<Device> {
    let mut found: Vec<Device> = Vec::new();
    for (name, id) in adapters {
        let device = Device {
            kind: DeviceKind::Gpu,
            name: name.trim().to_owned(),
            vendor: vendors([id]).into_iter().next(),
        };
        let pci = id.get(..4).is_some_and(|p| p.eq_ignore_ascii_case(r"PCI\"));
        if pci && !device.name.is_empty() && !found.contains(&device) {
            found.push(device);
        }
    }
    if let Some((vendor, name)) = cpu {
        let name = name.trim();
        if !name.is_empty() {
            found.push(Device {
                kind: DeviceKind::Cpu,
                name: name.to_owned(),
                vendor: (vendor.trim() == "GenuineIntel").then_some(Hardware::Intel),
            });
        }
    }
    found
}

pub fn vendors_of(devices: &[Device]) -> BTreeSet<Hardware> {
    devices.iter().filter_map(|d| d.vendor).collect()
}

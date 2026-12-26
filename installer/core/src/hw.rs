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
    pub pnp: Vec<PnpDevice>,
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PnpDevice {
    pub name: String,
    pub class: String,
    pub hardware: Vec<String>,
    pub compatible: Vec<String>,
    pub problem: Option<u32>,
    pub date: String,
    pub version: String,
}

fn intel(id: &str) -> bool {
    let id = id.to_ascii_uppercase();
    vendors([&id]).contains(&Hardware::Intel) || id.contains("VID_8086") || id.contains("VID_8087")
}

pub fn vendors_of(devices: &[Device], pnp: &[PnpDevice]) -> BTreeSet<Hardware> {
    let mut found: BTreeSet<Hardware> = devices.iter().filter_map(|d| d.vendor).collect();
    if pnp.iter().flat_map(|d| &d.hardware).any(|id| intel(id)) {
        found.insert(Hardware::Intel);
    }
    found
}

pub fn adapters(pnp: &[PnpDevice]) -> Vec<(String, String)> {
    pnp.iter()
        .filter(|d| d.class.eq_ignore_ascii_case("Display"))
        .filter_map(|d| Some((d.name.clone(), d.hardware.first()?.clone())))
        .collect()
}

pub fn multi_sz(buf: &[u16]) -> Vec<String> {
    buf.split(|&c| c == 0)
        .take_while(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

pub fn filetime_date(ticks: u64) -> String {
    let days = (ticks / 864_000_000_000) as i64 - 134_774 + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

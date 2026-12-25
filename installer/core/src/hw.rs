use std::collections::BTreeSet;

use crate::catalog::Hardware;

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

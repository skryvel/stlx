//! Which GPU this launch gets, and whether anything is steering it.
//!
//! **Not a hardware inventory.** `inxi` and `vulkaninfo` enumerate a machine
//! well and nobody needs a worse copy. What they cannot say is which of it
//! applies to *this game*: the kernel driver actually bound, and whether some
//! variable in the launch is quietly pointing it somewhere else.
//!
//! Everything is read, never guessed. The driver comes from the card's own
//! `uevent`, the model name from the system's `pci.ids`, and the Mesa
//! workarounds from the files Mesa ships — the same discipline that keeps the
//! input-device driver honest.

use crate::engine::input::LaunchInput;
use crate::snapshot::{ChainLink, EngineError, GraphicsCard};

/// Variables that override a graphics default — which GPU, which driver,
/// which ICD, which GL version, which experimental features.
///
/// The report already lists every variable; the point of naming these is that
/// "is this thing under some configuration?" should not require reading 170
/// rows to answer. Rendering picks them out of the environment already
/// captured, so this costs nothing in the snapshot.
pub const OVERRIDES: &[&str] = &[
    "DRI_PRIME",
    "MESA_VK_DEVICE_SELECT",
    "MESA_LOADER_DRIVER_OVERRIDE",
    "MESA_GL_VERSION_OVERRIDE",
    "MESA_GLSL_VERSION_OVERRIDE",
    "VK_DRIVER_FILES",
    "VK_ICD_FILENAMES",
    "VK_LOADER_DRIVERS_SELECT",
    "AMD_VULKAN_ICD",
    "RADV_PERFTEST",
    "RADV_DEBUG",
    "__GLX_VENDOR_LIBRARY_NAME",
    "__NV_PRIME_RENDER_OFFLOAD",
    "__VK_LAYER_NV_optimus",
    "vblank_mode",
    "mesa_glthread",
];

pub fn inspect(
    input: &LaunchInput,
    chain: &[ChainLink],
) -> (Vec<GraphicsCard>, Vec<String>, Vec<EngineError>) {
    let mut errors = Vec::new();
    let cards = cards(input, &mut errors);
    let workarounds = mesa_workarounds(input, chain);
    (cards, workarounds, errors)
}

fn cards(input: &LaunchInput, errors: &mut Vec<EngineError>) -> Vec<GraphicsCard> {
    let dir = input.resolve("/sys/class/drm");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        errors.push(EngineError::new("gpu", format!("no {}", dir.display())));
        return Vec::new();
    };

    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        // `card1` is a card; `card1-DP-1` is a connector on it. Only the bare
        // form has a device behind it.
        .filter(|n| {
            n.starts_with("card") && n[4..].chars().all(|c| c.is_ascii_digit()) && n.len() > 4
        })
        .collect();
    names.sort();

    let ids = PciIds::load(input);

    names
        .into_iter()
        .map(|card| {
            let uevent = std::fs::read_to_string(dir.join(&card).join("device").join("uevent"))
                .unwrap_or_default();
            let field = |key: &str| {
                uevent
                    .lines()
                    .find_map(|l| l.strip_prefix(key))
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty())
            };
            let pci_id = field("PCI_ID=").map(|v| v.to_ascii_lowercase());
            let name = pci_id.as_deref().and_then(|id| ids.lookup(id));

            GraphicsCard { card, driver: field("DRIVER="), pci_id, name }
        })
        .collect()
}

/// Mesa's per-application workaround files, and whether one names this game.
///
/// Mesa ships several hundred `executable="…"` overrides — forced GL versions,
/// disabled extensions, driver quirks. When one applies to the game in front
/// of you, that is a fact worth having and nothing else surfaces it.
///
/// Deliberately a *mention*, not a parse: this reports which file names the
/// executable, and leaves reading the rule to whoever opens it. Claiming to
/// have understood XML we did not parse would be worse than saying less.
fn mesa_workarounds(input: &LaunchInput, chain: &[ChainLink]) -> Vec<String> {
    let Some(exe) = chain
        .iter()
        .find(|l| l.role == "game")
        .and_then(|l| l.path.rsplit('/').next())
        .filter(|e| !e.is_empty())
    else {
        return Vec::new();
    };

    let needle = format!("executable=\"{exe}\"");
    let mut files: Vec<String> = Vec::new();

    let mut candidates = vec![input.resolve("/etc/drirc")];
    if let Some(home) = input.env.get("HOME") {
        candidates.push(input.resolve(format!("{home}/.drirc")));
    }
    if let Ok(entries) = std::fs::read_dir(input.resolve("/usr/share/drirc.d")) {
        candidates.extend(entries.filter_map(|e| e.ok()).map(|e| e.path()));
    }
    candidates.sort();

    for path in candidates {
        if std::fs::read_to_string(&path).is_ok_and(|t| t.contains(&needle)) {
            files.push(path.display().to_string());
        }
    }
    files
}

/// The system's PCI id table, if it has one.
///
/// Optional by design: without it a card is reported by its hex id, which is
/// still an answer. Distros package this as `hwdata` or `pci.ids` and it is
/// usually present, but a container may not have it.
struct PciIds(Option<String>);

impl PciIds {
    fn load(input: &LaunchInput) -> Self {
        for path in ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"]
        {
            if let Ok(text) = std::fs::read_to_string(input.resolve(path)) {
                return PciIds(Some(text));
            }
        }
        PciIds(None)
    }

    /// `1002:744c` becomes `Navi 31 [Radeon RX 7900 XT/…]`.
    fn lookup(&self, pci_id: &str) -> Option<String> {
        let text = self.0.as_deref()?;
        let (vendor, device) = pci_id.split_once(':')?;
        lookup_in(text, vendor, device)
    }
}

/// The file is vendor lines at column 0, device lines indented by one tab, and
/// subsystem lines by two. So: find the vendor, then scan its block only —
/// device ids are not unique across vendors.
fn lookup_in(text: &str, vendor: &str, device: &str) -> Option<String> {
    let mut in_vendor = false;
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if !line.starts_with('\t') {
            if in_vendor {
                return None; // ran past the vendor's block
            }
            in_vendor = line.split_whitespace().next() == Some(vendor);
            continue;
        }
        if in_vendor
            && !line.starts_with("\t\t")
            && let Some(rest) = line.strip_prefix('\t')
            && let Some((id, name)) = rest.split_once("  ")
            && id.trim() == device
        {
            return Some(name.trim().to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // Trimmed from a real /usr/share/hwdata/pci.ids, keeping the shapes that
    // matter: two vendors, a subsystem line, and a device id that appears
    // under both vendors with different meanings.
    const IDS: &str = "\
# Comment line
1002  Advanced Micro Devices, Inc. [AMD/ATI]
\t744c  Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]
\t\t1002 0e3b  Radeon RX 7900 XTX
\t73df  Navi 22 [Radeon RX 6700/6700 XT]
10de  NVIDIA Corporation
\t744c  Something Else Entirely
\t2684  AD102 [GeForce RTX 4090]";

    #[test]
    fn a_card_is_named_from_the_system_table() {
        assert_eq!(
            lookup_in(IDS, "1002", "744c").as_deref(),
            Some("Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]")
        );
        assert_eq!(lookup_in(IDS, "10de", "2684").as_deref(), Some("AD102 [GeForce RTX 4090]"));
    }

    #[test]
    fn a_device_id_is_only_looked_up_under_its_own_vendor() {
        // 744c exists under both vendors here and means different things. A
        // scan that ignored the vendor block would name an AMD card after an
        // NVIDIA one, which is exactly the sort of confident wrongness §5.1
        // forbids.
        assert_eq!(lookup_in(IDS, "10de", "744c").as_deref(), Some("Something Else Entirely"));
    }

    #[test]
    fn a_subsystem_line_is_not_mistaken_for_a_device() {
        // Two tabs, not one. Matching it would report the board rather than
        // the chip, under an id that is not the device id at all.
        assert_eq!(lookup_in(IDS, "1002", "0e3b"), None);
    }

    #[test]
    fn an_unknown_id_yields_nothing_rather_than_a_guess() {
        assert_eq!(lookup_in(IDS, "1002", "ffff"), None);
        assert_eq!(lookup_in(IDS, "beef", "744c"), None);
    }

    #[test]
    fn no_table_still_reports_the_card() {
        // A container without hwdata: the hex id is less friendly but it is
        // not a failure, and the driver — the part that answers "wrong
        // driver" — does not come from this file anyway.
        assert_eq!(PciIds(None).lookup("1002:744c"), None);
    }

    #[test]
    fn a_launch_with_no_sysfs_says_so_rather_than_reporting_no_gpu() {
        let input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        let (cards, _, errors) = inspect(&input, &[]);
        assert!(cards.is_empty());
        assert_eq!(errors.len(), 1, "no GPUs found and no GPUs looked for are different");
    }
}

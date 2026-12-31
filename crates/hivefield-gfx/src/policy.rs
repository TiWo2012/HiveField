//! Device-selection policy shared by all backends.
//!
//! The rule that matters: a CPU (software) Vulkan device is never selected
//! implicitly. It is used only when the user explicitly asked for software
//! rendering *and* no hardware device is usable.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    DiscreteGpu,
    IntegratedGpu,
    VirtualGpu,
    Cpu,
    Other,
}

impl DeviceKind {
    /// Lower is preferred.
    pub fn rank(self) -> u8 {
        match self {
            DeviceKind::DiscreteGpu => 0,
            DeviceKind::IntegratedGpu => 1,
            DeviceKind::VirtualGpu => 2,
            DeviceKind::Other => 3,
            DeviceKind::Cpu => 4,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceCandidate {
    pub index: usize,
    pub name: String,
    pub kind: DeviceKind,
    pub api_version: (u32, u32, u32),
    /// Device can present to the window system we were given (or, for
    /// offscreen work, can be used at all).
    pub supports_surface: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectError {
    NoDevices,
    NoSuitableDevice { considered: usize },
    SoftwareRequiresFlag { name: String },
}

impl fmt::Display for SelectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SelectError::NoDevices => write!(f, "no graphics devices were found"),
            SelectError::NoSuitableDevice { considered } => write!(
                f,
                "none of the {considered} graphics device(s) meets the requirements (graphics + present queues, swapchain support)"
            ),
            SelectError::SoftwareRequiresFlag { name } => write!(
                f,
                "only a software graphics device is available ({name}); \
                 software rendering is never enabled implicitly — \
                 pass --software-vulkan to allow it explicitly"
            ),
        }
    }
}

impl std::error::Error for SelectError {}

/// Minimum API version accepted (Vulkan 1.1-era feature floor, also provided
/// by MoltenVK and software rasterisers).
pub const MIN_API_VERSION: (u32, u32, u32) = (1, 1, 0);

fn version_at_least(version: (u32, u32, u32), min: (u32, u32, u32)) -> bool {
    version >= min
}

/// Choose the device to render with.
///
/// * Devices without surface support or below [`MIN_API_VERSION`] are ignored.
/// * Hardware devices are preferred by kind: discrete, integrated, virtual,
///   other; ties break on the lower index.
/// * A CPU device is returned only when `allow_software` is true and no
///   hardware device is usable. Otherwise `SoftwareRequiresFlag` is returned
///   so the caller can surface the flag in its error message.
pub fn select_device(
    candidates: &[DeviceCandidate],
    allow_software: bool,
) -> Result<usize, SelectError> {
    if candidates.is_empty() {
        return Err(SelectError::NoDevices);
    }
    let usable = |c: &&DeviceCandidate| {
        c.supports_surface && version_at_least(c.api_version, MIN_API_VERSION)
    };
    let mut hardware: Vec<&DeviceCandidate> = candidates
        .iter()
        .filter(usable)
        .filter(|c| c.kind != DeviceKind::Cpu)
        .collect();
    if let Some(best) = hardware.drain(..).min_by_key(|c| (c.kind.rank(), c.index)) {
        return Ok(best.index);
    }
    let software = candidates
        .iter()
        .filter(usable)
        .filter(|c| c.kind == DeviceKind::Cpu)
        .min_by_key(|c| c.index);
    match software {
        Some(dev) if allow_software => Ok(dev.index),
        Some(dev) => Err(SelectError::SoftwareRequiresFlag {
            name: dev.name.clone(),
        }),
        None => Err(SelectError::NoSuitableDevice {
            considered: candidates.len(),
        }),
    }
}

/// True when the process was launched with the explicit software-rendering
/// flag (`--software-vulkan` or `--software`).
pub fn software_flag_from_args<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter()
        .any(|a| matches!(a.as_ref(), "--software-vulkan" | "--software"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(
        index: usize,
        name: &str,
        kind: DeviceKind,
        api: (u32, u32, u32),
        surface: bool,
    ) -> DeviceCandidate {
        DeviceCandidate {
            index,
            name: name.into(),
            kind,
            api_version: api,
            supports_surface: surface,
        }
    }

    #[test]
    fn empty_list_is_no_devices() {
        assert_eq!(select_device(&[], false), Err(SelectError::NoDevices));
        assert_eq!(select_device(&[], true), Err(SelectError::NoDevices));
    }

    #[test]
    fn prefers_discrete_over_integrated_regardless_of_order() {
        let list = vec![
            dev(0, "igpu", DeviceKind::IntegratedGpu, (1, 3, 0), true),
            dev(1, "dgpu", DeviceKind::DiscreteGpu, (1, 3, 0), true),
        ];
        assert_eq!(select_device(&list, false), Ok(1));
    }

    #[test]
    fn ignores_devices_without_surface_support() {
        let list = vec![
            dev(
                0,
                "dgpu-no-surface",
                DeviceKind::DiscreteGpu,
                (1, 3, 0),
                false,
            ),
            dev(1, "igpu", DeviceKind::IntegratedGpu, (1, 3, 0), true),
        ];
        assert_eq!(select_device(&list, false), Ok(1));
    }

    #[test]
    fn ignores_too_old_api_versions() {
        let list = vec![
            dev(0, "ancient", DeviceKind::DiscreteGpu, (1, 0, 0), true),
            dev(1, "ok", DeviceKind::Other, (1, 1, 0), true),
        ];
        assert_eq!(select_device(&list, false), Ok(1));
    }

    #[test]
    fn software_is_never_chosen_implicitly() {
        let list = vec![dev(0, "llvmpipe", DeviceKind::Cpu, (1, 3, 0), true)];
        assert_eq!(
            select_device(&list, false),
            Err(SelectError::SoftwareRequiresFlag {
                name: "llvmpipe".into()
            })
        );
        assert_eq!(select_device(&list, true), Ok(0));
    }

    #[test]
    fn software_is_used_with_flag_only_when_no_hardware_works() {
        let list = vec![
            dev(0, "llvmpipe", DeviceKind::Cpu, (1, 3, 0), true),
            dev(1, "dgpu", DeviceKind::DiscreteGpu, (1, 3, 0), true),
        ];
        assert_eq!(select_device(&list, true), Ok(1));
        assert_eq!(select_device(&list, false), Ok(1));
    }

    #[test]
    fn falls_back_to_software_with_flag_when_hardware_is_unusable() {
        let list = vec![
            dev(0, "dgpu-old", DeviceKind::DiscreteGpu, (1, 0, 0), true),
            dev(1, "swiftshader", DeviceKind::Cpu, (1, 3, 0), true),
        ];
        assert_eq!(
            select_device(&list, false),
            Err(SelectError::SoftwareRequiresFlag {
                name: "swiftshader".into()
            })
        );
        assert_eq!(select_device(&list, true), Ok(1));
    }

    #[test]
    fn only_unsuitable_devices_reports_no_suitable() {
        let list = vec![dev(0, "old", DeviceKind::DiscreteGpu, (1, 0, 0), true)];
        assert_eq!(
            select_device(&list, false),
            Err(SelectError::NoSuitableDevice { considered: 1 })
        );
        assert_eq!(
            select_device(&list, true),
            Err(SelectError::NoSuitableDevice { considered: 1 })
        );
    }

    #[test]
    fn error_messages_name_the_flag() {
        let err = SelectError::SoftwareRequiresFlag {
            name: "SwiftShader".into(),
        };
        let msg = err.to_string();
        assert!(msg.contains("--software-vulkan"), "{msg}");
        assert!(msg.contains("SwiftShader"), "{msg}");
    }

    #[test]
    fn software_flag_parsing() {
        assert!(software_flag_from_args(["hivefield", "--software-vulkan"]));
        assert!(software_flag_from_args(["hivefield", "--software"]));
        assert!(!software_flag_from_args(["hivefield", "--tui"]));
        assert!(!software_flag_from_args(["hivefield", "--software=1"]));
    }
}

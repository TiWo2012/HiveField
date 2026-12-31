//! The software-device gate, exercised in its own test process because it
//! overrides the Vulkan loader's ICD selection for the whole process.
//!
//! Set `HF_VK_TEST_CPU_ICD` to a CPU-only Vulkan ICD json (SwiftShader or
//! lavapipe). Without one the test is skipped.

use hivefield_gfx::Rhi;
use hivefield_gfx_vk::{VkBackend, VkOptions};

fn cpu_icd() -> Option<String> {
    if let Ok(p) = std::env::var("HF_VK_TEST_CPU_ICD") {
        if std::path::Path::new(&p).exists() {
            return Some(p);
        }
    }
    let fallback =
        "/home/xenex/.cache/ms-playwright/chromium-1255/chrome-linux64/vk_swiftshader_icd.json";
    std::path::Path::new(fallback)
        .exists()
        .then(|| fallback.to_string())
}

#[test]
fn cpu_device_is_refused_without_the_explicit_flag() {
    let Some(icd) = cpu_icd() else {
        eprintln!("skipping: no CPU Vulkan ICD available (set HF_VK_TEST_CPU_ICD)");
        return;
    };
    std::env::set_var("VK_ICD_FILENAMES", &icd);
    std::env::set_var("VK_DRIVER_FILES", &icd);

    let refused = VkBackend::new(
        &VkOptions {
            allow_software: false,
            app_name: "hivefield-test".into(),
            validation: false,
        },
        None,
    );
    match refused {
        Ok(_) => panic!("software Vulkan device was accepted without --software-vulkan"),
        Err(e) => {
            let msg = e.to_string();
            assert!(
                msg.contains("--software-vulkan"),
                "error must name the flag: {msg}"
            );
            assert!(
                msg.contains("SwiftShader") || msg.contains("llvmpipe") || msg.contains("CPU"),
                "error should name the device: {msg}"
            );
        }
    }

    let allowed = VkBackend::new(
        &VkOptions {
            allow_software: true,
            app_name: "hivefield-test".into(),
            validation: false,
        },
        None,
    )
    .expect("explicit software flag must allow the CPU device");
    let info = allowed.device_info();
    assert!(info.software, "{info:?}");
    assert!(info.software_allowed, "{info:?}");
    let diag = allowed.diagnostics();
    assert!(
        diag.iter().any(|(k, v)| k == "software" && v == "true"),
        "{diag:?}"
    );
    assert!(
        diag.iter()
            .any(|(k, v)| k == "software_allowed" && v == "true"),
        "{diag:?}"
    );
}

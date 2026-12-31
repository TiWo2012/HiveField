//! Instance, window-surface and device creation.

use std::ffi::{c_char, c_void, CStr, CString};

use ash::vk;
use hivefield_gfx::{
    select_device, DeviceCandidate, DeviceInfo, DeviceKind, GfxError, GfxResult, WindowTarget,
};
#[cfg(target_os = "linux")]
use raw_window_handle::RawDisplayHandle;
use raw_window_handle::RawWindowHandle;

use crate::{vk_err, VkBackend, VkOptions};

fn cstring(s: &str) -> CString {
    CString::new(s).expect("static string contains no NUL")
}

fn instance_extension_available(entry: &ash::Entry, name: &CStr) -> bool {
    unsafe {
        entry
            .enumerate_instance_extension_properties(None)
            .map(|exts| {
                exts.iter().any(|e| {
                    let n = CStr::from_ptr(e.extension_name.as_ptr());
                    n == name
                })
            })
            .unwrap_or(false)
    }
}

/// Serialises backend creation. MoltenVK's lazy global config and layer
/// initialisation use non-atomic double-checked locking, so concurrent
/// `VkBackend::new` calls on macOS (e.g. parallel tests) can observe a
/// half-initialised layer with no instance extensions enabled.
static CREATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn create_backend(
    options: &VkOptions,
    window: Option<WindowTarget>,
) -> GfxResult<VkBackend> {
    let _guard = CREATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { create_backend_inner(options, window) }
}

unsafe fn create_backend_inner(
    options: &VkOptions,
    window: Option<WindowTarget>,
) -> GfxResult<VkBackend> {
    let entry = ash::Entry::load().map_err(|e| {
        GfxError::Backend(format!(
            "could not load the Vulkan loader (libvulkan): {e}. Install a Vulkan runtime/driver."
        ))
    })?;
    let app_name = cstring(&options.app_name);
    let engine_name = cstring("hivefield");
    let app_info = vk::ApplicationInfo::default()
        .application_name(&app_name)
        .application_version(vk::make_api_version(0, 0, 2, 0))
        .engine_name(&engine_name)
        .engine_version(vk::make_api_version(0, 0, 2, 0))
        .api_version(vk::make_api_version(0, 1, 1, 0));

    // Surface extensions are enabled up front for the current platform so a
    // window surface can be created before device selection. Unknown/absent
    // extensions are skipped here; surface creation fails cleanly if the one
    // actually needed is missing.
    let mut wanted: Vec<CString> = vec![cstring("VK_KHR_surface")];
    #[cfg(target_os = "linux")]
    {
        wanted.push(cstring("VK_KHR_xlib_surface"));
        wanted.push(cstring("VK_KHR_xcb_surface"));
        wanted.push(cstring("VK_KHR_wayland_surface"));
    }
    #[cfg(target_os = "windows")]
    {
        wanted.push(cstring("VK_KHR_win32_surface"));
    }
    #[cfg(target_os = "macos")]
    {
        wanted.push(cstring("VK_MVK_macos_surface"));
        wanted.push(cstring("VK_KHR_portability_enumeration"));
    }
    let mut extensions: Vec<*const c_char> = Vec::new();
    let mut enabled_names: Vec<String> = Vec::new();
    for name in &wanted {
        if instance_extension_available(&entry, name.as_c_str()) {
            extensions.push(name.as_ptr());
            enabled_names.push(name.to_string_lossy().into_owned());
        }
    }
    if !enabled_names.iter().any(|n| n == "VK_KHR_surface") {
        return Err(GfxError::Backend(
            "Vulkan loader exposes no VK_KHR_surface".into(),
        ));
    }

    let validation_layer = cstring("VK_LAYER_KHRONOS_validation");
    let mut layers: Vec<*const c_char> = Vec::new();
    if options.validation {
        let available = entry
            .enumerate_instance_layer_properties()
            .map(|ls| {
                ls.iter()
                    .any(|l| CStr::from_ptr(l.layer_name.as_ptr()) == validation_layer.as_c_str())
            })
            .unwrap_or(false);
        if available {
            layers.push(validation_layer.as_ptr());
        } else {
            log::warn!("HF_VK_VALIDATION set but VK_LAYER_KHRONOS_validation is not installed");
        }
    }

    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut create_flags = vk::InstanceCreateFlags::empty();
    #[cfg(target_os = "macos")]
    if enabled_names
        .iter()
        .any(|n| n == "VK_KHR_portability_enumeration")
    {
        create_flags |= vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR;
    }

    let create_info = vk::InstanceCreateInfo::default()
        .application_info(&app_info)
        .enabled_extension_names(&extensions)
        .enabled_layer_names(&layers)
        .flags(create_flags);
    let instance = entry
        .create_instance(&create_info, None)
        .map_err(|e| GfxError::Backend(format!("vkCreateInstance: {e:?}")))?;
    let surface_loader = ash::khr::surface::Instance::new(&entry, &instance);

    let debug_utils = if !layers.is_empty() {
        create_debug_messenger(&entry, &instance)
    } else {
        None
    };

    let mut xcb_conns: Vec<*mut c_void> = Vec::new();
    let pending_window_surface = match window {
        Some(target) => {
            let extent = vk::Extent2D {
                width: target.width.max(1),
                height: target.height.max(1),
            };
            Some(create_window_surface(
                &entry,
                &instance,
                &target,
                extent,
                &mut xcb_conns,
            )?)
        }
        None => None,
    };

    // Enumerate devices and let the shared policy pick one.
    let physical_devices = instance
        .enumerate_physical_devices()
        .map_err(|e| GfxError::Backend(format!("vkEnumeratePhysicalDevices: {e:?}")))?;
    let mut candidates = Vec::new();
    let mut props_by_index = Vec::new();
    for pd in &physical_devices {
        let props = instance.get_physical_device_properties(*pd);
        let queue_families = instance.get_physical_device_queue_family_properties(*pd);
        let kind = match props.device_type {
            vk::PhysicalDeviceType::DISCRETE_GPU => DeviceKind::DiscreteGpu,
            vk::PhysicalDeviceType::INTEGRATED_GPU => DeviceKind::IntegratedGpu,
            vk::PhysicalDeviceType::VIRTUAL_GPU => DeviceKind::VirtualGpu,
            vk::PhysicalDeviceType::CPU => DeviceKind::Cpu,
            _ => DeviceKind::Other,
        };
        let has_graphics = queue_families
            .iter()
            .any(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS));
        let present = match pending_window_surface {
            Some(surface) => queue_families.iter().enumerate().any(|(i, q)| {
                q.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                    && surface_loader
                        .get_physical_device_surface_support(*pd, i as u32, surface)
                        .unwrap_or(false)
            }),
            None => has_graphics,
        };
        let has_swapchain = instance
            .enumerate_device_extension_properties(*pd)
            .map(|exts| {
                exts.iter()
                    .any(|e| CStr::from_ptr(e.extension_name.as_ptr()) == c"VK_KHR_swapchain")
            })
            .unwrap_or(false);
        let api = (
            vk::api_version_major(props.api_version),
            vk::api_version_minor(props.api_version),
            vk::api_version_patch(props.api_version),
        );
        let index = candidates.len();
        candidates.push(DeviceCandidate {
            index,
            name: crate::cstr_to_string(&props.device_name),
            kind,
            api_version: api,
            supports_surface: present && has_swapchain,
        });
        props_by_index.push((props, queue_families));
    }

    let selected_index = select_device(&candidates, options.allow_software).map_err(|e| {
        let mut msg = e.to_string();
        if !candidates.is_empty() {
            msg.push_str(" — devices: ");
            msg.push_str(
                &candidates
                    .iter()
                    .map(|c| {
                        format!(
                            "{} [{:?}, {}.{}.{}]",
                            c.name, c.kind, c.api_version.0, c.api_version.1, c.api_version.2
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
            );
        }
        if enabled_names.is_empty() {
            msg.push_str(" (no Vulkan surface extensions were enabled)");
        }
        GfxError::Backend(msg)
    })?;
    let physical_device = physical_devices[selected_index];
    let candidate = &candidates[selected_index];
    let (props, queue_families) = &props_by_index[selected_index];

    // Queue family: graphics + present (when a window surface exists).
    let queue_family = queue_families
        .iter()
        .enumerate()
        .find(|(i, q)| {
            q.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                && match pending_window_surface {
                    Some(surface) => surface_loader
                        .get_physical_device_surface_support(physical_device, *i as u32, surface)
                        .unwrap_or(false),
                    None => true,
                }
        })
        .map(|(i, _)| i as u32)
        .ok_or_else(|| GfxError::Backend("no graphics+present queue family".into()))?;

    #[cfg(not(target_os = "macos"))]
    let device_exts = [cstring("VK_KHR_swapchain")];
    #[cfg(target_os = "macos")]
    let device_exts = {
        let mut exts = vec![cstring("VK_KHR_swapchain")];
        // MoltenVK advertises the portability subset and requires it enabled.
        let has_subset = instance
            .enumerate_device_extension_properties(physical_device)
            .map(|exts| {
                exts.iter().any(|e| {
                    CStr::from_ptr(e.extension_name.as_ptr()) == c"VK_KHR_portability_subset"
                })
            })
            .unwrap_or(false);
        if has_subset {
            exts.push(cstring("VK_KHR_portability_subset"));
        }
        exts
    };
    let device_ext_ptrs: Vec<*const c_char> = device_exts.iter().map(|e| e.as_ptr()).collect();
    let priorities = [1.0f32];
    let queue_info = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(queue_family)
        .queue_priorities(&priorities)];
    let device_info = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_info)
        .enabled_extension_names(&device_ext_ptrs);
    let device = instance
        .create_device(physical_device, &device_info, None)
        .map_err(|e| GfxError::Backend(format!("vkCreateDevice: {e:?}")))?;
    let queue = device.get_device_queue(queue_family, 0);
    let swapchain_loader = ash::khr::swapchain::Device::new(&instance, &device);

    let command_pool = device
        .create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(queue_family)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
            None,
        )
        .map_err(|e| vk_err("vkCreateCommandPool", e))?;

    // Descriptor set layout: binding 0 = sampled image, binding 1 = sampler
    // (naga maps WGSL `texture_2d` + `sampler` to separate Vulkan bindings).
    let bindings = [
        vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
        vk::DescriptorSetLayoutBinding::default()
            .binding(1)
            .descriptor_type(vk::DescriptorType::SAMPLER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
    ];
    let descriptor_set_layout = device
        .create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
            None,
        )
        .map_err(|e| vk_err("vkCreateDescriptorSetLayout", e))?;

    let pool_sizes = [
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::SAMPLED_IMAGE,
            descriptor_count: 4096,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::SAMPLER,
            descriptor_count: 4096,
        },
    ];
    let descriptor_pool = device
        .create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo::default()
                .max_sets(4096)
                .pool_sizes(&pool_sizes),
            None,
        )
        .map_err(|e| vk_err("vkCreateDescriptorPool", e))?;

    let render_passes = crate::resources::RenderPasses::create(&device)?;

    let mem_props = instance.get_physical_device_memory_properties(physical_device);

    let software = candidate.kind == DeviceKind::Cpu;
    let mut extra_diag = vec![
        ("instance_extensions".into(), enabled_names.join(", ")),
        ("queue_family".into(), queue_family.to_string()),
    ];
    if let Ok(exts) = instance.enumerate_device_extension_properties(physical_device) {
        let names: Vec<String> = exts
            .iter()
            .filter_map(|e| {
                CStr::from_ptr(e.extension_name.as_ptr())
                    .to_str()
                    .ok()
                    .map(String::from)
            })
            .collect();
        if names.iter().any(|n| n == "VK_KHR_portability_subset") {
            extra_diag.push(("portability_subset".into(), "true".into()));
        }
    }

    #[cfg(target_os = "macos")]
    let macos_surface_loader = ash::mvk::macos_surface::Instance::new(&entry, &instance);

    let backend = VkBackend {
        entry,
        instance,
        surface_loader,
        swapchain_loader,
        physical_device,
        device,
        queue,
        queue_family,
        command_pool,
        mem_props,
        info: DeviceInfo {
            backend: "vulkan".into(),
            name: candidate.name.clone(),
            kind: candidate.kind,
            api_version: candidate.api_version,
            driver: format!(
                "vendor 0x{:04x} device 0x{:04x}",
                props.vendor_id, props.device_id
            ),
            software,
            software_allowed: options.allow_software,
        },
        extra_diag,
        descriptor_set_layout,
        descriptor_pool,
        render_passes,
        next_id: 1,
        buffers: Vec::new(),
        textures: Vec::new(),
        pipelines: Vec::new(),
        surfaces: Vec::new(),
        pending_window_surface,
        xcb_conns,
        active: None,
        #[cfg(target_os = "macos")]
        macos_surface_loader,
        debug_utils,
    };
    Ok(backend)
}

unsafe fn create_debug_messenger(
    entry: &ash::Entry,
    instance: &ash::Instance,
) -> Option<(ash::ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)> {
    let loader = ash::ext::debug_utils::Instance::new(entry, instance);
    let info = vk::DebugUtilsMessengerCreateInfoEXT::default()
        .message_severity(
            vk::DebugUtilsMessageSeverityFlagsEXT::ERROR
                | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING,
        )
        .message_type(
            vk::DebugUtilsMessageTypeFlagsEXT::GENERAL
                | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION
                | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE,
        )
        .pfn_user_callback(Some(debug_callback));
    let messenger = loader.create_debug_utils_messenger(&info, None).ok()?;
    Some((loader, messenger))
}

unsafe extern "system" fn debug_callback(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _ty: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    _user: *mut c_void,
) -> vk::Bool32 {
    if data.is_null() {
        return vk::FALSE;
    }
    let msg = unsafe { CStr::from_ptr((*data).p_message) }.to_string_lossy();
    if severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) {
        log::error!("vulkan validation: {msg}");
    } else {
        log::warn!("vulkan validation: {msg}");
    }
    vk::FALSE
}

#[cfg(target_os = "linux")]
pub(crate) mod xcb {
    //! Minimal libxcb FFI: just enough to open a connection for
    //! `vkCreateXcbSurfaceKHR` when the Vulkan loader has no Xlib WSI.
    use std::ffi::{c_char, c_int, c_void};

    #[link(name = "xcb")]
    unsafe extern "C" {
        fn xcb_connect(displayname: *const c_char, screenp: *mut c_int) -> *mut c_void;
        fn xcb_connection_has_error(connection: *mut c_void) -> c_int;
        fn xcb_disconnect(connection: *mut c_void);
    }

    pub(crate) fn connect_default() -> Option<*mut c_void> {
        unsafe {
            std::env::var_os("DISPLAY")?;
            let conn = xcb_connect(std::ptr::null(), std::ptr::null_mut());
            if conn.is_null() || xcb_connection_has_error(conn) != 0 {
                if !conn.is_null() {
                    xcb_disconnect(conn);
                }
                return None;
            }
            Some(conn)
        }
    }

    pub(crate) unsafe fn disconnect(conn: *mut c_void) {
        unsafe { xcb_disconnect(conn) };
    }
}

fn has_instance_proc(entry: &ash::Entry, instance: &ash::Instance, name: &std::ffi::CStr) -> bool {
    unsafe {
        entry
            .get_instance_proc_addr(instance.handle(), name.as_ptr())
            .is_some()
    }
}

/// Create a VkSurfaceKHR for a native window described by raw handles.
pub(crate) unsafe fn create_window_surface(
    entry: &ash::Entry,
    instance: &ash::Instance,
    target: &WindowTarget,
    extent: vk::Extent2D,
    xcb_conns: &mut Vec<*mut c_void>,
) -> GfxResult<vk::SurfaceKHR> {
    unsafe {
        match (target.display, target.window) {
            #[cfg(target_os = "linux")]
            (RawDisplayHandle::Xlib(d), RawWindowHandle::Xlib(w)) => {
                if has_instance_proc(entry, instance, c"vkCreateXlibSurfaceKHR") {
                    let dpy = d
                        .display
                        .map(|p| p.as_ptr())
                        .ok_or_else(|| GfxError::Backend("Xlib display handle is null".into()))?;
                    let loader = ash::khr::xlib_surface::Instance::new(entry, instance);
                    let info = vk::XlibSurfaceCreateInfoKHR::default()
                        .dpy(dpy)
                        .window(w.window);
                    return loader
                        .create_xlib_surface(&info, None)
                        .map_err(|e| vk_err("vkCreateXlibSurfaceKHR", e));
                }
                // No Xlib WSI (e.g. SwiftShader): the XID is valid on any
                // connection to the same display, so open an XCB connection
                // and use VK_KHR_xcb_surface instead.
                if has_instance_proc(entry, instance, c"vkCreateXcbSurfaceKHR") {
                    let conn = xcb::connect_default().ok_or_else(|| {
                        GfxError::Backend("Vulkan exposes neither Xlib nor usable XCB surface support (check DISPLAY)".into())
                    })?;
                    xcb_conns.push(conn);
                    let loader = ash::khr::xcb_surface::Instance::new(entry, instance);
                    let info = vk::XcbSurfaceCreateInfoKHR::default()
                        .connection(conn)
                        .window(w.window as u32);
                    return loader
                        .create_xcb_surface(&info, None)
                        .map_err(|e| vk_err("vkCreateXcbSurfaceKHR", e));
                }
                Err(GfxError::Backend(
                    "the Vulkan instance exposes neither VK_KHR_xlib_surface nor VK_KHR_xcb_surface".into(),
                ))
            }
            #[cfg(target_os = "linux")]
            (RawDisplayHandle::Xcb(d), RawWindowHandle::Xcb(w)) => {
                if has_instance_proc(entry, instance, c"vkCreateXcbSurfaceKHR") {
                    let conn = d
                        .connection
                        .map(|p| p.as_ptr())
                        .ok_or_else(|| GfxError::Backend("Xcb connection handle is null".into()))?;
                    let loader = ash::khr::xcb_surface::Instance::new(entry, instance);
                    let info = vk::XcbSurfaceCreateInfoKHR::default()
                        .connection(conn)
                        .window(w.window.get());
                    return loader
                        .create_xcb_surface(&info, None)
                        .map_err(|e| vk_err("vkCreateXcbSurfaceKHR", e));
                }
                Err(GfxError::Backend(
                    "the Vulkan instance does not expose VK_KHR_xcb_surface".into(),
                ))
            }
            #[cfg(target_os = "linux")]
            (RawDisplayHandle::Wayland(d), RawWindowHandle::Wayland(w)) => {
                let loader = ash::khr::wayland_surface::Instance::new(entry, instance);
                let info = vk::WaylandSurfaceCreateInfoKHR::default()
                    .display(d.display.as_ptr())
                    .surface(w.surface.as_ptr());
                loader
                    .create_wayland_surface(&info, None)
                    .map_err(|e| vk_err("vkCreateWaylandSurfaceKHR", e))
            }
            #[cfg(target_os = "windows")]
            (_, RawWindowHandle::Win32(w)) => {
                #[link(name = "kernel32")]
                unsafe extern "system" {
                    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
                }
                let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
                let loader = ash::khr::win32_surface::Instance::new(entry, instance);
                let info = vk::Win32SurfaceCreateInfoKHR::default()
                    .hinstance(hinstance as isize)
                    .hwnd(w.hwnd.get() as isize);
                loader
                    .create_win32_surface(&info, None)
                    .map_err(|e| vk_err("vkCreateWin32SurfaceKHR", e))
            }
            #[cfg(target_os = "macos")]
            (_, RawWindowHandle::AppKit(w)) => {
                let loader = ash::mvk::macos_surface::Instance::new(entry, instance);
                let info = vk::MacOSSurfaceCreateInfoMVK::default().view(w.ns_view.as_ptr());
                loader
                    .create_mac_os_surface(&info, None)
                    .map_err(|e| vk_err("vkCreateMacOSSurfaceMVK", e))
            }
            _ => {
                let _ = extent;
                Err(GfxError::Unsupported(format!(
                    "window handle pair {:?}/{:?} is not supported by the Vulkan backend",
                    target.display, target.window
                )))
            }
        }
    }
}

#[allow(dead_code)]
fn _unused(_: &CString) {}

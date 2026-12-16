use crate::UserEvent;
use crate::input_delivery::PendingInputs;
#[cfg(windows)]
use deadlib_platform::input::WindowsPadBackend;
use deadsync_input::devices::GamepadBackend;
use deadlib_window::event_loop::EventLoopProxy;

/// Startup settings for the platform and `StepManiaX` input backends.
pub struct InputBackendConfig {
    pub data_dir: std::path::PathBuf,
    #[cfg(windows)]
    pub windows_pad_backend: WindowsPadBackend,
    pub smx_input: bool,
    pub smx_p1_serial: Option<String>,
    pub smx_p2_serial: Option<String>,
}

#[inline(always)]
fn native_input_host() -> deadlib_input_native::BackendHost {
    deadlib_input_native::backend_host(
        deadsync_config::pad_order::pad_index_for_uuid_saved,
        |vendor, product| {
            deadsync_smx::native_smx_owns_device(
                vendor,
                product,
                deadsync_config::runtime::get().smx_input,
            )
        },
    )
    .with_axis_fix(deadsync_config::runtime::get().axis_fix)
}

/// Launch input workers and connect their events to the application loop.
pub fn launch_input_backends(
    proxy: EventLoopProxy<UserEvent>,
    pending: PendingInputs,
    config: InputBackendConfig,
) {
    #[cfg(windows)]
    {
        let windows_pad_backend = config.windows_pad_backend;
        let proxy_pad = proxy.clone();
        let pending_pad = pending.clone();
        let proxy_sys = proxy.clone();
        let proxy_key = proxy.clone();
        let pending_key = pending.clone();
        let input_host = native_input_host();
        std::thread::spawn(move || {
            deadlib_input_native::run_windows_backend(
                windows_pad_backend,
                move |event| {
                    let _ = proxy_pad.send_event(UserEvent::Pad(event, pending_pad.track()));
                },
                move |event| {
                    let _ = proxy_sys.send_event(UserEvent::GamepadSystem(
                        event.map_backend(GamepadBackend::Native),
                    ));
                },
                move |event| {
                    let _ = proxy_key.send_event(UserEvent::Key(event, pending_key.track()));
                },
                input_host,
            );
        });
    }
    #[cfg(target_os = "linux")]
    {
        let proxy_pad = proxy.clone();
        let pending_pad = pending.clone();
        let proxy_sys = proxy.clone();
        let proxy_key = proxy.clone();
        let pending_key = pending.clone();
        let input_host = native_input_host();
        std::thread::spawn(move || {
            deadlib_input_native::run_linux_backend(
                move |event| {
                    let _ = proxy_pad.send_event(UserEvent::Pad(event, pending_pad.track()));
                },
                move |event| {
                    let _ = proxy_sys.send_event(UserEvent::GamepadSystem(
                        event.map_backend(GamepadBackend::Native),
                    ));
                },
                move |event| {
                    let _ = proxy_key.send_event(UserEvent::Key(event, pending_key.track()));
                },
                input_host,
            );
        });
    }
    #[cfg(target_os = "freebsd")]
    {
        let proxy_pad = proxy.clone();
        let pending_pad = pending.clone();
        let proxy_sys = proxy.clone();
        let proxy_key = proxy.clone();
        let pending_key = pending.clone();
        let input_host = native_input_host();
        std::thread::spawn(move || {
            deadlib_input_native::run_freebsd_backend(
                move |event| {
                    let _ = proxy_pad.send_event(UserEvent::Pad(event, pending_pad.track()));
                },
                move |event| {
                    let _ = proxy_sys.send_event(UserEvent::GamepadSystem(
                        event.map_backend(GamepadBackend::Native),
                    ));
                },
                move |event| {
                    let _ = proxy_key.send_event(UserEvent::Key(event, pending_key.track()));
                },
                input_host,
            );
        });
    }
    #[cfg(target_os = "macos")]
    {
        let proxy_pad = proxy.clone();
        let pending_pad = pending.clone();
        let proxy_sys = proxy.clone();
        let proxy_key = proxy.clone();
        let pending_key = pending.clone();
        let input_host = native_input_host();
        std::thread::spawn(move || {
            deadlib_input_native::run_macos_backend(
                move |event| {
                    let _ = proxy_pad.send_event(UserEvent::Pad(event, pending_pad.track()));
                },
                move |event| {
                    let _ = proxy_sys.send_event(UserEvent::GamepadSystem(
                        event.map_backend(GamepadBackend::Native),
                    ));
                },
                move |event| {
                    let _ = proxy_key.send_event(UserEvent::Key(event, pending_key.track()));
                },
                input_host,
            );
        });
    }

    let _ = deadsync_input::set_button_labeler(|id, code| {
        deadsync_reflex::trigger_label(id, code).or_else(|| deadsync_smx::trigger_label(id, code))
    });
    let reflex_pad = proxy.clone();
    let pending_reflex = pending.clone();
    let reflex_sys = proxy.clone();
    deadsync_reflex::start(
        &config.data_dir,
        move |event| {
            let _ = reflex_pad.send_event(UserEvent::Pad(event, pending_reflex.track()));
        },
        move |event| {
            let _ = reflex_sys.send_event(UserEvent::GamepadSystem(
                event.map_backend(|()| GamepadBackend::Reflex),
            ));
        },
    );

    if config.smx_input
        && deadsync_smx::init(deadsync_smx::InitConfig {
            p1_serial: config.smx_p1_serial,
            p2_serial: config.smx_p2_serial,
        })
    {
        let proxy_pad = proxy.clone();
        let pending_pad = pending.clone();
        deadsync_smx::add_input_listener(Box::new(move |event| {
            let _ = proxy_pad.send_event(UserEvent::Pad(event, pending_pad.track()));
        }));
        deadsync_smx::add_sys_listener(Box::new(move |event| {
            let _ = proxy.send_event(UserEvent::GamepadSystem(
                event.map_backend(|()| GamepadBackend::Smx),
            ));
        }));
    }
}

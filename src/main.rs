#[macro_use]
extern crate tracing;

use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::FromRawFd;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::{env, mem};

use calloop::EventLoop;
use clap::{CommandFactory, Parser};
use clap_complete::Shell;
use clap_complete_nushell::Nushell;
use directories::ProjectDirs;
use sd_notify::NotifyState;
use smithay::reexports::wayland_server::Display;
use swayward::cli::{Cli, CompletionShell, Sub};
#[cfg(feature = "dbus")]
use swayward::dbus;
use swayward::swayward::State;
use swayward::utils::spawning::{
    spawn, spawn_sh, store_and_increase_nofile_rlimit, CHILD_DISPLAY, CHILD_ENV,
    REMOVE_ENV_RUST_BACKTRACE, REMOVE_ENV_RUST_LIB_BACKTRACE,
};
use swayward::utils::{cause_panic, version, watcher, xwayland, IS_SYSTEMD_SERVICE};
use swayward_config::{Config, ConfigPath};
use tracing_subscriber::EnvFilter;

const DEFAULT_LOG_FILTER: &str = "swayward=debug,smithay::backend::renderer::gles=error";

#[cfg(feature = "profile-with-tracy-allocations")]
#[global_allocator]
static GLOBAL: tracy_client::ProfiledAllocator<std::alloc::System> =
    tracy_client::ProfiledAllocator::new(std::alloc::System, 100);

fn init_process() {
    // Set backtrace defaults if not set.
    if env::var_os("RUST_BACKTRACE").is_none() {
        env::set_var("RUST_BACKTRACE", "1");
        REMOVE_ENV_RUST_BACKTRACE.store(true, Ordering::Relaxed);
    }
    if env::var_os("RUST_LIB_BACKTRACE").is_none() {
        env::set_var("RUST_LIB_BACKTRACE", "0");
        REMOVE_ENV_RUST_LIB_BACKTRACE.store(true, Ordering::Relaxed);
    }

    let directives = env::var("RUST_LOG").unwrap_or_else(|_| DEFAULT_LOG_FILTER.to_owned());
    let env_filter = EnvFilter::builder().parse_lossy(directives);
    tracing_subscriber::fmt()
        .compact()
        .with_writer(io::stderr)
        .with_env_filter(env_filter)
        .with_ansi_sanitization(false)
        .init();

    if IS_SYSTEMD_SERVICE.load(Ordering::Relaxed) {
        #[cfg(not(feature = "systemd"))]
        warn!(
            "running as a systemd service, but systemd support is compiled out. \
             Are you sure you did not forget to set `--features systemd`?"
        );
    }
}

fn run_subcommand(subcommand: Option<Sub>) -> Result<bool, Box<dyn std::error::Error>> {
    if let Some(subcommand) = subcommand {
        match subcommand {
            Sub::Validate { config, strict } => {
                tracy_client::Client::start();

                let config = config_path(config).load().config?;
                // Command strings are opaque to the KDL decoder; without this
                // a bad one is first reported when its key is pressed.
                let problems = config.sway_command_problems();
                for problem in &problems {
                    if strict {
                        error!("{problem}");
                    } else {
                        warn!("{problem}");
                    }
                }
                if strict && !problems.is_empty() {
                    return Err(format!(
                        "config has {} sway command(s) that would be refused",
                        problems.len()
                    )
                    .into());
                }
                info!("config is valid");
                return Ok(true);
            }
            Sub::Msg { .. } => {
                return Err("the legacy msg client was removed; use swaymsg".into());
            }
            Sub::Panic => cause_panic(),
            Sub::Completions { shell } => {
                match shell {
                    CompletionShell::Nushell => {
                        clap_complete::generate(
                            Nushell,
                            &mut Cli::command(),
                            "swayward",
                            &mut io::stdout(),
                        );
                    }
                    other => {
                        let generator = Shell::try_from(other).unwrap();
                        clap_complete::generate(
                            generator,
                            &mut Cli::command(),
                            "swayward",
                            &mut io::stdout(),
                        );
                    }
                }
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn configure_session_environment(session: bool) {
    if session {
        // If we're starting as a session, assume that the intention is to start on a TTY unless
        // this is a WSL environment. Remove DISPLAY, WAYLAND_DISPLAY or WAYLAND_SOCKET from our
        // environment if they are set, since they will cause the winit backend to be selected
        // instead.
        if env::var_os("WSL_DISTRO_NAME").is_none() {
            if env::var_os("DISPLAY").is_some() {
                warn!("running as a session but DISPLAY is set, removing it");
                env::remove_var("DISPLAY");
            }
            if env::var_os("WAYLAND_DISPLAY").is_some() {
                warn!("running as a session but WAYLAND_DISPLAY is set, removing it");
                env::remove_var("WAYLAND_DISPLAY");
            }
            if env::var_os("WAYLAND_SOCKET").is_some() {
                warn!("running as a session but WAYLAND_SOCKET is set, removing it");
                env::remove_var("WAYLAND_SOCKET");
            }
        }

        // Set the current desktop for xdg-desktop-portal.
        env::set_var("XDG_CURRENT_DESKTOP", "swayward");
        // Ensure the session type is set to Wayland for xdg-autostart and Qt apps.
        env::set_var("XDG_SESSION_TYPE", "wayland");
    }
}

fn publish_environment(state: &mut State) {
    // Set WAYLAND_DISPLAY for children.
    let socket_name = state.swayward.socket_name.as_deref().unwrap();
    env::set_var("WAYLAND_DISPLAY", socket_name);
    info!(
        "listening on Wayland socket: {}",
        socket_name.to_string_lossy()
    );

    // Set sway-compatible IPC socket variables for children.
    if let Some(ipc) = &state.swayward.ipc_server {
        let socket_path = ipc.socket_path.as_deref().unwrap();
        for (name, value) in ipc_socket_environment(socket_path) {
            env::set_var(name, value);
        }
        info!("IPC listening on: {}", socket_path.to_string_lossy());
    }

    // Setup xwayland-satellite integration.
    xwayland::satellite::setup(state);
    if let Some(satellite) = &state.swayward.satellite {
        let name = satellite.display_name();
        *CHILD_DISPLAY.write().unwrap() = Some(name.to_owned());
        env::set_var("DISPLAY", name);
        info!("listening on X11 socket: {name}");
    } else {
        // Avoid spawning children in the host X11.
        env::remove_var("DISPLAY");
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Must be set before the spawnserver early-return so the spawnserver creates
    // transient systemd scopes for spawned apps.
    if env::var_os("NOTIFY_SOCKET").is_some() {
        IS_SYSTEMD_SERVICE.store(true, Ordering::Relaxed);
    }

    if std::env::args_os()
        .next()
        .is_some_and(|a| a == "swayward-spawnserver")
    {
        return swayward::utils::spawning::run_spawnserver().map_err(Into::into);
    }

    init_process();
    run()
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let headless_outputs = headless_output_count(env::var_os("WLR_HEADLESS_OUTPUTS").as_deref())?;

    // Get NOTIFY_FD early, remove it from environment, and mark it CLOEXEC before spawning
    // any children or the spawnserver so they do not inherit the readiness pipe.
    let notify_fd = match take_notify_fd() {
        Ok(fd) => fd,
        Err(err) => {
            warn!("error reading NOTIFY_FD: {err:?}");
            None
        }
    };

    configure_session_environment(cli.session);

    if run_subcommand(cli.subcommand)? {
        return Ok(());
    }

    // Needs to be done before starting Tracy, so that it applies to Tracy's threads.
    swayward::utils::signals::block_early().unwrap();

    // Avoid starting Tracy for the `swayward msg` code path since starting/stopping Tracy is a bit
    // slow.
    tracy_client::Client::start();

    // In on-demand mode, we must shut down Tracy manually to terminate the connection cleanly.
    // Do it from a Drop impl here, so that it runs after the Drop code for all of the state created
    // below, because some of those Drop impls themselves create Tracy spans.
    let _shutdown_tracy = ShutdownTracy;

    info!("starting version {}", &version());

    // Load the config.
    let config_path = config_path(cli.config);
    env::remove_var("SWAYWARD_CONFIG");
    let (config_created_at, config_load_result) = config_path.load_or_create();
    let config_errored = config_load_result.config.is_err();
    let mut config = config_load_result.config.unwrap_or_else(|err| {
        warn!("{err:?}");
        Config::load_default()
    });
    let config_includes = config_load_result.includes;

    let spawn_at_startup = mem::take(&mut config.spawn_at_startup);
    let spawn_sh_at_startup = mem::take(&mut config.spawn_sh_at_startup);
    *CHILD_ENV.write().unwrap() = mem::take(&mut config.environment);

    store_and_increase_nofile_rlimit();

    // Create the main event loop.
    let mut event_loop = EventLoop::<State>::try_new().unwrap();

    // Handle Ctrl+C and other signals.
    swayward::utils::signals::listen(&event_loop.handle());

    // Create the compositor.
    let display = Display::new().unwrap();

    // Increase the buffer size so that it's harder to crash a frozen client with a 1000 Hz mouse.
    set_default_max_buffer_size(&display, 1024 * 1024);

    let mut state = State::new(
        config,
        event_loop.handle(),
        event_loop.get_signal(),
        display,
        swayward::swayward::StartupOptions {
            headless: headless_outputs.is_some(),
            create_wayland_socket: true,
            ipc_mode: swayward::swayward::IpcMode::Ambient,
            is_session_instance: cli.session,
        },
    )?;

    if let Some(count) = headless_outputs {
        let (backend, swayward) = (&mut state.backend, &mut state.swayward);
        backend.headless().add_startup_outputs(swayward, count);
        state.focus_configured_monitor();
    }

    publish_environment(&mut state);

    if cli.session {
        // We're starting as a session. Import our variables.
        import_environment();

        // Inhibit power key handling so we can suspend on it.
        #[cfg(feature = "dbus")]
        if !state
            .swayward
            .config
            .borrow()
            .input
            .disable_power_key_handling
        {
            if let Err(err) = state.swayward.inhibit_power_key() {
                warn!("error inhibiting power key: {err:?}");
            }
        }
    }

    #[cfg(feature = "dbus")]
    dbus::DBusServers::start(&mut state, cli.session);

    #[cfg(feature = "dbus")]
    if cli.session {
        state.swayward.a11y.start();
    }

    if env::var_os("SWAYWARD_DISABLE_SYSTEM_MANAGER_NOTIFY").is_none_or(|x| x != "1") {
        // Notify systemd we're ready.
        if let Err(err) = sd_notify::notify(&[NotifyState::Ready]) {
            warn!("error notifying systemd: {err:?}");
        };

        // Send ready notification to the NOTIFY_FD file descriptor.
        if let Some(mut notif) = notify_fd {
            if let Err(err) = notif.write_all(b"READY=1\n") {
                warn!("error notifying fd: {err:?}");
            }
        }
    } else {
        drop(notify_fd);
    }

    // GET_VERSION reports the config a client can re-read. Set it from the
    // path that was actually loaded, including one created on first run.
    if let Some(server) = &state.swayward.ipc_server {
        if let Some(path) = config_created_at.or_else(|| config_path.resolved()) {
            server.set_loaded_config_file_name(path.to_string_lossy().into_owned());
        }
    }

    watcher::setup(&mut state, &config_path, config_includes);

    // Spawn commands from cli and auto-start.
    spawn(cli.command, None);

    for elem in spawn_at_startup {
        spawn(elem.command, None);
    }
    for elem in spawn_sh_at_startup {
        spawn_sh(elem.command, None);
    }

    // Show the config error notification right away if needed.
    if config_errored {
        state.swayward.config_error_notification.show();
    } else if let Some(path) = config_created_at {
        state.swayward.config_error_notification.show_created(path);
    }

    // Run the compositor.
    event_loop
        .run(None, &mut state, |state| state.refresh_and_flush_clients())
        .unwrap();

    Ok(())
}

fn ipc_socket_environment(path: &std::path::Path) -> [(&'static str, &std::path::Path); 2] {
    [("SWAYSOCK", path), ("I3SOCK", path)]
}

fn headless_output_count(value: Option<&std::ffi::OsStr>) -> Result<Option<u8>, String> {
    value
        .map(|value| {
            value
                .to_str()
                .and_then(|value| value.parse().ok())
                .ok_or_else(|| "WLR_HEADLESS_OUTPUTS must be an integer from 0 to 255".to_owned())
        })
        .transpose()
}

fn import_environment() {
    let variables = [
        "WAYLAND_DISPLAY",
        "DISPLAY",
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_TYPE",
        "SWAYSOCK",
        "I3SOCK",
    ]
    .join(" ");

    let mut init_system_import = String::new();
    if cfg!(feature = "systemd") {
        write!(
            init_system_import,
            "systemctl --user import-environment {variables};"
        )
        .unwrap();
    }
    if cfg!(feature = "dinit") {
        write!(init_system_import, "dinitctl setenv {variables};").unwrap();
    }

    let rv = Command::new("/bin/sh")
        .args([
            "-c",
            &format!(
                "{init_system_import}\
                 hash dbus-update-activation-environment 2>/dev/null && \
                 dbus-update-activation-environment {variables}"
            ),
        ])
        .spawn();
    // Wait for the import process to complete, otherwise services will start too fast without
    // environment variables available.
    match rv {
        Ok(mut child) => match child.wait() {
            Ok(status) => {
                if !status.success() {
                    warn!("import environment shell exited with {status}");
                }
            }
            Err(err) => {
                warn!("error waiting for import environment shell: {err:?}");
            }
        },
        Err(err) => {
            warn!("error spawning shell to import environment: {err:?}");
        }
    }
}

fn env_config_path() -> Option<PathBuf> {
    env::var_os("SWAYWARD_CONFIG")
        .filter(|x| !x.is_empty())
        .map(PathBuf::from)
}

fn default_config_path() -> Option<PathBuf> {
    let Some(dirs) = ProjectDirs::from("", "", "swayward") else {
        warn!("error retrieving home directory");
        return None;
    };

    let mut path = dirs.config_dir().to_owned();
    path.push("config.kdl");
    Some(path)
}

fn system_config_path() -> PathBuf {
    PathBuf::from("/etc/swayward/config.kdl")
}

fn config_path(cli_path: Option<PathBuf>) -> ConfigPath {
    if let Some(explicit) = cli_path.or_else(env_config_path) {
        return ConfigPath::Explicit(explicit);
    }

    let system_path = system_config_path();

    if let Some(user_path) = default_config_path() {
        ConfigPath::Regular {
            user_path,
            system_path,
        }
    } else {
        // Couldn't find the home directory, or whatever.
        ConfigPath::Explicit(system_path)
    }
}

fn take_notify_fd() -> anyhow::Result<Option<File>> {
    let fd: i32 = match env::var("NOTIFY_FD") {
        Ok(notify_fd) => notify_fd.parse()?,
        Err(env::VarError::NotPresent) => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    env::remove_var("NOTIFY_FD");
    anyhow::ensure!(fd >= 0, "NOTIFY_FD must be non-negative, got {fd}");
    let file = unsafe { File::from_raw_fd(fd) };
    swayward::utils::spawning::set_cloexec(&file)?;
    Ok(Some(file))
}

// The wayland-server crate has set_default_max_buffer_size() under a libwayland_1_23 feature, but
// this hard-requires libwayland-server >= 1.23 which is not present on e.g. Ubuntu 24.04. Since
// calling this is an optional enhancement, do it optionally at runtime.
fn set_default_max_buffer_size(display: &Display<State>, size: usize) {
    use std::ffi::c_void;

    unsafe {
        // RTLD_NOLOAD ensures we only get a handle to the libwayland-server that wayland-rs has
        // already loaded into this process, rather than potentially pulling in a different copy.
        let lib = libc::dlopen(
            c"libwayland-server.so.0".as_ptr(),
            libc::RTLD_LAZY | libc::RTLD_NOLOAD,
        );
        if lib.is_null() {
            // It's not really expected that this can happen, maybe if some distro changes the
            // library name?
            warn!("cannot set default max buffer size: libwayland-server.so.0 is not loaded");
            return;
        }

        let sym = libc::dlsym(lib, c"wl_display_set_default_max_buffer_size".as_ptr());
        if sym.is_null() {
            // Expected on libwayland-server < 1.23.
            trace!("wl_display_set_default_max_buffer_size is missing; skipping");
        } else {
            let func: unsafe extern "C" fn(*mut c_void, libc::size_t) = std::mem::transmute(sym);
            let display_ptr = display.handle().backend_handle().display_ptr();
            func(display_ptr.cast(), size);
        }

        libc::dlclose(lib);
    }
}

struct ShutdownTracy;
impl Drop for ShutdownTracy {
    fn drop(&mut self) {
        #[cfg(feature = "profile-with-tracy-ondemand")]
        unsafe {
            tracy_client::sys::___tracy_shutdown_profiler();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_socket_is_advertised_under_both_sway_names() {
        let path = std::path::Path::new("/tmp/swayward-test.sock");
        assert_eq!(
            ipc_socket_environment(path),
            [("SWAYSOCK", path), ("I3SOCK", path)]
        );
    }

    /// A refused bind command is a warning unless `--strict` is passed.
    #[test]
    fn validate_fails_on_refused_commands_only_when_strict() {
        let dir = env::temp_dir().join(format!("swayward-validate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.kdl");
        std::fs::write(&path, r#"binds { Mod+A { command "kil"; }; }"#).unwrap();
        let validate = |strict: &[&str]| {
            let args = ["swayward", "validate", "-c", path.to_str().unwrap()];
            let cli = Cli::try_parse_from(args.iter().chain(strict)).unwrap();
            run_subcommand(cli.subcommand).map_err(|error| error.to_string())
        };
        let default = validate(&[]);
        let strict = validate(&["--strict"]);
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(default, Ok(true));
        assert_eq!(
            strict,
            Err("config has 1 sway command(s) that would be refused".to_owned())
        );
    }

    #[test]
    fn wlr_headless_outputs_selects_headless_backend() {
        assert_eq!(
            headless_output_count(Some(std::ffi::OsStr::new("2"))).unwrap(),
            Some(2)
        );
        assert_eq!(headless_output_count(None).unwrap(), None);
        assert!(headless_output_count(Some(std::ffi::OsStr::new("invalid"))).is_err());
        assert!(headless_output_count(Some(std::ffi::OsStr::new("256"))).is_err());
    }
}

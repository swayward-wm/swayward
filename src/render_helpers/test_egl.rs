//! The one way tests open a surfaceless [`EGLDisplay`].
//!
//! Smithay keeps a process-wide set of live `EGLDisplay`s and, on a cache hit,
//! upgrades the stored `Weak` while holding its mutex
//! (`backend/egl/display.rs:273-280`). If the last `Arc` for that entry is
//! dropped in between, the upgrade unwraps on `None`, and the panic poisons the
//! mutex, so every later `EGLDisplay::new()` in the process panics too. The
//! suite builds and drops renderers on many threads at once, which is enough to
//! hit it: one run in ten failed with 16 tests down, 15 of them collateral.
//!
//! The fix is to hold one display open for the lifetime of the test process, so
//! the cached entry can never reach zero. That only works if the keepalive is
//! in place *before* the first other display is created, so every test call
//! site goes through [`surfaceless_display`], which installs the keepalive
//! first and serialises display creation behind the same lock.

use std::sync::Mutex;

use anyhow::Context as _;
use smithay::backend::egl::native::EGLSurfacelessDisplay;
use smithay::backend::egl::EGLDisplay;

/// Holds the process-wide keepalive display. Also serialises `EGLDisplay::new`.
static KEEPALIVE: Mutex<Option<EGLDisplay>> = Mutex::new(None);

/// Opens a surfaceless [`EGLDisplay`], with the keepalive already installed.
pub fn surfaceless_display() -> anyhow::Result<EGLDisplay> {
    let mut keepalive = KEEPALIVE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if keepalive.is_none() {
        *keepalive = Some(
            unsafe { EGLDisplay::new(EGLSurfacelessDisplay) }
                .context("error creating the keepalive EGL display")?,
        );
    }
    unsafe { EGLDisplay::new(EGLSurfacelessDisplay) }.context("error creating EGL display")
}

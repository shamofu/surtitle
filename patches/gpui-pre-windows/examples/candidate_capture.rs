//! Capture the visible client area of the UI E2E's isolated Surtitle fixture.
#[cfg(windows)]
#[path = "../src/desktop_crop.rs"]
mod desktop_crop;
// Use the same adapter and D3D11 device setup as the native composition tests.
#[cfg(windows)]
#[allow(
    dead_code,
    reason = "the observer needs only the adapter, device and context"
)]
#[path = "../src/directx_devices.rs"]
mod directx_devices;
#[cfg(windows)]
#[path = "candidate_capture/windows.rs"]
mod observer;

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    observer::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Candidate capture requires an interactive Windows desktop.");
    std::process::exit(1);
}

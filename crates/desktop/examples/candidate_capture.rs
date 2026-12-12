//! Capture the visible client area of the UI E2E's isolated Surtitle fixture.
#[cfg(windows)]
#[path = "../tests/support/desktop_crop.rs"]
mod desktop_crop;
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

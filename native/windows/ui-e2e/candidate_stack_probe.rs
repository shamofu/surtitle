// Compile with the fixture's Rust debug settings so CDB must resolve this frame from its PDB.
use std::ffi::{c_char, c_void};
use std::io::{self, Read, Write};
use std::ptr::null;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateWindowExA(
        ex_style: u32,
        class: *const c_char,
        title: *const c_char,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: isize,
        menu: isize,
        instance: isize,
        param: *const c_void,
    ) -> isize;
    fn DestroyWindow(hwnd: isize) -> i32;
}

struct HiddenWindow(isize);

impl HiddenWindow {
    fn new(owner: isize) -> io::Result<Self> {
        const WS_POPUP: u32 = 0x8000_0000;
        // SAFETY: STATIC is a predefined USER32 class. Both windows belong to this thread.
        let hwnd = unsafe {
            CreateWindowExA(
                0,
                c"STATIC".as_ptr(),
                null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                owner,
                0,
                0,
                null(),
            )
        };
        if hwnd == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(hwnd))
        }
    }
}

impl Drop for HiddenWindow {
    fn drop(&mut self) {
        // SAFETY: The probe releases each unique handle on its creating thread.
        unsafe { DestroyWindow(self.0) };
    }
}

#[inline(never)]
fn wait_for_candidate_stack_preflight() -> io::Result<()> {
    let main = HiddenWindow::new(0)?;
    let popup = HiddenWindow::new(main.0)?;
    // SAFETY: GetCurrentThreadId has no arguments and returns the calling thread's ID.
    let thread_id = unsafe { GetCurrentThreadId() };
    writeln!(io::stdout(), "{thread_id} {} {}", main.0, popup.0)?;
    io::stdout().flush()?;
    // Keep both windows alive without pumping messages until the parent releases the probe.
    io::stdin().read_exact(&mut [0])
}

fn main() -> io::Result<()> {
    wait_for_candidate_stack_preflight()
}

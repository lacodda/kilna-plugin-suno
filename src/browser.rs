//! Opening the person's browser on Suno's sign-in page.

use std::process::{Command, Stdio};

/// Keep kilna's pipes to this plugin out of what the plugin starts.
///
/// The plugin's stdin, stdout and stderr are kilna's pipes, handed down
/// inheritable; a browser the plugin starts would inherit them and hold
/// them open for as long as it runs, and kilna would wait on a run that has
/// ended. So the plugin's own handles go no further.
#[cfg(windows)]
pub fn keep_pipes_home() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    for handle in [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ] {
        if handle.is_null() {
            continue;
        }
        // SAFETY: the handle is this process's own standard handle, open for
        // its whole life; only its inherit flag changes. A handle that is not
        // one - no console, nothing attached - fails the call, which changes
        // nothing.
        #[allow(unsafe_code)]
        unsafe {
            SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
        }
    }
}

#[cfg(not(windows))]
pub fn keep_pipes_home() {}

/// Open `url` in the person's default browser.
pub fn open(url: &str) -> Result<(), String> {
    keep_pipes_home();
    let mut command = launcher(url);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|cause| {
            format!("the browser could not be opened ({cause}); open this address by hand")
        })
}

#[cfg(windows)]
fn launcher(url: &str) -> Command {
    // Not `cmd /c start`: cmd reads the `&` between the address's fields as
    // the end of the command.
    let mut command = Command::new("rundll32");
    command.args(["url.dll,FileProtocolHandler", url]);
    command
}

#[cfg(target_os = "macos")]
fn launcher(url: &str) -> Command {
    let mut command = Command::new("open");
    command.arg(url);
    command
}

#[cfg(all(unix, not(target_os = "macos")))]
fn launcher(url: &str) -> Command {
    let mut command = Command::new("xdg-open");
    command.arg(url);
    command
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn the_plugin_s_own_handles_are_not_handed_down() {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::{GetHandleInformation, HANDLE_FLAG_INHERIT};
        super::keep_pipes_home();
        for handle in [
            std::io::stdout().as_raw_handle(),
            std::io::stderr().as_raw_handle(),
        ] {
            let mut flags = 0u32;
            // SAFETY: as above - the process's own handle, read only.
            #[allow(unsafe_code)]
            let read = unsafe { GetHandleInformation(handle, &mut flags) };
            if read != 0 {
                assert_eq!(flags & HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

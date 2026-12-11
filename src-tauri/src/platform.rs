//! Small platform differences between macOS and Windows.

use std::path::PathBuf;

/// Keeps child processes (git, the agent) from flashing a console window on Windows.
pub fn no_console_window<C: AsCommand>(cmd: &mut C) {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.set_creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

pub trait AsCommand {
    #[cfg(windows)]
    fn set_creation_flags(&mut self, flags: u32);
}

impl AsCommand for std::process::Command {
    #[cfg(windows)]
    fn set_creation_flags(&mut self, flags: u32) {
        use std::os::windows::process::CommandExt;
        self.creation_flags(flags);
    }
}

impl AsCommand for tokio::process::Command {
    #[cfg(windows)]
    fn set_creation_flags(&mut self, flags: u32) {
        self.creation_flags(flags);
    }
}

/// Apps started from the macOS Finder or Dock get a minimal PATH
/// (`/usr/bin:/bin:/usr/sbin:/sbin`), so `npx`, Homebrew tools and agent CLIs
/// aren't found. Ask the user's login shell for the PATH they actually use.
pub fn fix_path_env() {
    #[cfg(target_os = "macos")]
    {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let out = std::process::Command::new(shell)
            .args(["-ilc", "printf '__PATH__%s__PATH__' \"$PATH\""])
            .stdin(std::process::Stdio::null())
            .output();
        if let Ok(out) = out {
            let s = String::from_utf8_lossy(&out.stdout);
            if let Some(path) = s.split("__PATH__").nth(1) {
                if !path.is_empty() {
                    std::env::set_var("PATH", path);
                }
            }
        }
    }
}

/// Finds a program on PATH. On Windows this also finds `npx.cmd` for `npx`,
/// which `Command::new` alone would not.
pub fn resolve_program(program: &str) -> Option<PathBuf> {
    let p = PathBuf::from(program);
    if p.components().count() > 1 {
        return p.exists().then_some(p);
    }
    which::which(program).ok()
}

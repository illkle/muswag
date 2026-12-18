//! Package-manager hints for mpv setup. Discovery only checks the filesystem.
//! A terminal is always opened empty. The user can review and paste the command.
use anyhow::{Context, Result};
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Manager {
    Brew,
    WinGet,
    Scoop,
    Chocolatey,
    Apt,
    Dnf,
    Pacman,
    Zypper,
}
use Manager::*;

impl Manager {
    pub fn name(self) -> &'static str {
        match self {
            Brew => "Homebrew",
            WinGet => "WinGet",
            Scoop => "Scoop",
            Chocolatey => "Chocolatey",
            Apt => "APT",
            Dnf => "DNF",
            Pacman => "pacman",
            Zypper => "zypper",
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            Brew => "brew install mpv",
            WinGet => {
                "winget install --id mpv-player.mpv-CI.MSVC --exact --source winget --scope user"
            }
            Scoop => "scoop install extras/mpv",
            Chocolatey => "choco install mpv",
            Apt => "sudo apt install mpv",
            Dnf => "sudo dnf install mpv",
            Pacman => "sudo pacman -S mpv",
            Zypper => "sudo zypper install mpv",
        }
    }

    fn program(self) -> &'static str {
        match self {
            Brew => "brew",
            WinGet => "winget.exe",
            Scoop => "scoop.cmd",
            Chocolatey => "choco.exe",
            Apt => "apt",
            Dnf => "dnf",
            Pacman => "pacman",
            Zypper => "zypper",
        }
    }
}

#[derive(Default)]
pub struct Installers {
    pub methods: Vec<Manager>,
    /// Available for platforms with a documented package manager bootstrap.
    pub prerequisite: Option<&'static str>,
    terminal: Option<PathBuf>,
}

fn managers(os: &str, exists: impl Fn(&str) -> bool) -> Installers {
    let choices: &[Manager] = match os {
        "macos" => &[Brew],
        "windows" => &[WinGet, Scoop, Chocolatey],
        "linux" => &[Apt, Dnf, Pacman, Zypper],
        _ => &[],
    };
    let mut methods: Vec<_> = choices
        .iter()
        .copied()
        .filter(|m| exists(m.program()))
        .collect();
    let mut prerequisite = None;
    if methods.is_empty() {
        match os {
            "macos" => {
                methods.push(Brew);
                prerequisite = Some("https://brew.sh/");
            }
            "windows" => {
                methods.push(WinGet);
                prerequisite = Some("https://learn.microsoft.com/windows/package-manager/winget/");
            }
            _ => {}
        }
    }
    Installers {
        methods,
        prerequisite,
        terminal: None,
    }
}

fn executable(p: &Path) -> bool {
    if !p.is_absolute() || !p.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    true
}

impl Installers {
    pub fn detect() -> Self {
        let mut dirs: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .collect();
        if cfg!(windows) {
            if let Some(local) = env::var_os("LOCALAPPDATA") {
                dirs.push(PathBuf::from(local).join("Microsoft/WindowsApps"));
            }
            if let Some(home) = env::home_dir() {
                dirs.push(home.join("scoop/shims"));
            }
            dirs.push(PathBuf::from("C:/ProgramData/chocolatey/bin"));
        } else {
            dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
        }
        let find = |name: &str| dirs.iter().map(|d| d.join(name)).find(|p| executable(p));
        let mut found = managers(env::consts::OS, |name| find(name).is_some());
        if found.prerequisite.is_some() || found.methods.is_empty() {
            return found;
        }
        found.terminal = match env::consts::OS {
            "macos" => Some(PathBuf::from("/usr/bin/open")),
            "windows" => {
                env::var_os("SystemRoot").map(|d| PathBuf::from(d).join("System32/cmd.exe"))
            }
            "linux"
                if env::var_os("DISPLAY").is_some() || env::var_os("WAYLAND_DISPLAY").is_some() =>
            {
                [
                    "xdg-terminal-exec",
                    "x-terminal-emulator",
                    "ptyxis",
                    "gnome-terminal",
                    "konsole",
                    "xfce4-terminal",
                    "kitty",
                    "alacritty",
                    "wezterm",
                    "foot",
                    "xterm",
                ]
                .into_iter()
                .filter(|name| match *name {
                    "foot" => env::var_os("WAYLAND_DISPLAY").is_some(),
                    "xterm" => env::var_os("DISPLAY").is_some(),
                    _ => true,
                })
                .find_map(find)
            }
            _ => None,
        }
        .filter(|path| executable(path));
        found
    }

    pub fn has_terminal(&self) -> bool {
        self.terminal.is_some()
    }

    /// The caller must receive an explicit request to open a terminal.
    /// No install string, script, or privileged command is passed to the child.
    pub fn open_terminal(&self) -> Result<()> {
        let mut command = Command::new(self.terminal.as_ref().context("No terminal found")?);
        #[cfg(target_os = "macos")]
        command.args(["-a", "Terminal"]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.arg("/d").creation_flags(0x00000010); // CREATE_NEW_CONSOLE
        }
        let mut child = command
            .spawn()
            .context("Could not open a terminal. Paste the command in your terminal.")?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_suggest_installed_linux_managers() {
        let linux = managers("linux", |name| matches!(name, "dnf" | "pacman"));
        assert_eq!(linux.methods, [Dnf, Pacman]);
        assert_eq!(linux.methods[1].command(), "sudo pacman -S mpv");
        assert!(managers("linux", |_| false).methods.is_empty());
    }

    #[test]
    fn mac_and_windows_include_bootstrap_guides_only_when_needed() {
        for (os, method) in [("macos", Brew), ("windows", WinGet)] {
            let help = managers(os, |_| false);
            assert_eq!(help.methods, [method]);
            assert!(help.prerequisite.is_some());
            assert!(!help.has_terminal());
            assert!(help.open_terminal().is_err());
            assert!(managers(os, |_| true).prerequisite.is_none());
        }
        assert_eq!(
            managers("windows", |_| true).methods,
            [WinGet, Scoop, Chocolatey]
        );
        assert_eq!(managers("windows", |n| n == "scoop.cmd").methods, [Scoop]);
        assert!(WinGet.command().ends_with("--scope user"));
    }
}

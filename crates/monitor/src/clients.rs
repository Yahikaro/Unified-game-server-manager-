//! Game client detection by executable name and command line.
//!
//! Only unambiguous markers are used: a dedicated server binary of the same
//! game either has another file name or a distinctive command-line flag.

pub struct Rule {
    /// Detection id reported as `game`.
    pub game: &'static str,
    /// Display label.
    pub label: &'static str,
    /// Executable file stems, lowercase, without `.exe`.
    pub exe: &'static [&'static str],
    /// If non-empty, the command line (lowercase) must contain one of these.
    pub cmd_any: &'static [&'static str],
    /// The command line (lowercase) must contain none of these.
    pub cmd_none: &'static [&'static str],
}

impl Rule {
    pub fn needs_cmd(&self) -> bool {
        !self.cmd_any.is_empty() || !self.cmd_none.is_empty()
    }
}

pub static RULES: &[Rule] = &[
    Rule {
        game: "minecraft-java",
        label: "Minecraft (Java Edition)",
        exe: &["java", "javaw"],
        cmd_any: &[
            "net.minecraft.client.main.main",
            "net.fabricmc.loader.impl.launch.knot.knotclient",
            "org.quiltmc.loader.impl.launch.knot.knotclient",
            "--launchtarget forgeclient",
            "--launchtarget fmlclient",
            "--launchtarget neoforgeclient",
            "--launchtarget forge_client",
            "--launchtarget neoforge_client",
        ],
        cmd_none: &[],
    },
    Rule {
        game: "valheim",
        label: "Valheim",
        exe: &["valheim"],
        cmd_any: &[],
        cmd_none: &[],
    },
    Rule {
        game: "project-zomboid",
        label: "Project Zomboid",
        exe: &["projectzomboid64", "projectzomboid32"],
        cmd_any: &[],
        cmd_none: &[],
    },
    Rule {
        game: "terraria",
        label: "Terraria",
        exe: &["terraria"],
        cmd_any: &[],
        cmd_none: &[],
    },
    Rule {
        game: "factorio",
        label: "Factorio",
        exe: &["factorio"],
        cmd_any: &[],
        cmd_none: &["--start-server"],
    },
    Rule {
        game: "rust",
        label: "Rust",
        exe: &["rustclient"],
        cmd_any: &[],
        cmd_none: &[],
    },
    Rule {
        game: "7-days-to-die",
        label: "7 Days to Die",
        exe: &["7daystodie"],
        cmd_any: &[],
        cmd_none: &[],
    },
];

/// Linux truncates process names (`comm`) to 15 bytes.
const COMM_LEN: usize = 15;

/// Lowercase file stem: `C:\x\JavaW.EXE` -> `javaw`.
pub fn exe_stem(name: &str) -> String {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let lower = file.to_ascii_lowercase();
    match lower.strip_suffix(".exe") {
        Some(s) => s.to_string(),
        None => lower,
    }
}

/// Cheap pre-filter on the process name only: could this process match a rule?
pub fn is_candidate(name: &str) -> bool {
    let stem = exe_stem(name);
    RULES
        .iter()
        .flat_map(|r| r.exe.iter())
        .any(|e| *e == stem || (name.len() == COMM_LEN && !name.contains('.') && e.starts_with(stem.as_str())))
}

/// Full match. `exe_name` is the executable file name (or path), `cmd` the arguments.
pub fn match_client<S: AsRef<str>>(exe_name: &str, cmd: &[S]) -> Option<&'static Rule> {
    let stem = exe_stem(exe_name);
    let mut cmdline: Option<String> = None;
    RULES.iter().find(|r| {
        if !r.exe.contains(&stem.as_str()) {
            return false;
        }
        if !r.needs_cmd() {
            return true;
        }
        let c = cmdline.get_or_insert_with(|| {
            cmd.iter()
                .map(|a| a.as_ref().to_ascii_lowercase())
                .collect::<Vec<_>>()
                .join(" ")
        });
        (r.cmd_any.is_empty() || r.cmd_any.iter().any(|m| c.contains(m))) && !r.cmd_none.iter().any(|m| c.contains(m))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(exe: &str, cmd: &[&str]) -> Option<&'static str> {
        match_client(exe, cmd).map(|r| r.game)
    }

    #[test]
    fn minecraft_markers() {
        let vanilla = ["-Xmx2G", "-cp", "a.jar", "net.minecraft.client.main.Main", "--username", "x"];
        assert_eq!(game(r"C:\Java\bin\javaw.exe", &vanilla), Some("minecraft-java"));
        assert_eq!(game("/usr/lib/jvm/bin/java", &vanilla), Some("minecraft-java"));
        let fabric = ["-cp", "x", "net.fabricmc.loader.impl.launch.knot.KnotClient"];
        assert_eq!(game("JAVAW.EXE", &fabric), Some("minecraft-java"));
        let forge = [
            "cpw.mods.bootstraplauncher.BootstrapLauncher",
            "--launchTarget",
            "forgeclient",
        ];
        assert_eq!(game("java.exe", &forge), Some("minecraft-java"));
        let neo = [
            "cpw.mods.bootstraplauncher.BootstrapLauncher",
            "--launchTarget",
            "neoforgeclient",
        ];
        assert_eq!(game("java.exe", &neo), Some("minecraft-java"));
        // Servers are not clients.
        let forge_server = [
            "cpw.mods.bootstraplauncher.BootstrapLauncher",
            "--launchTarget",
            "forgeserver",
        ];
        assert_eq!(game("java.exe", &forge_server), None);
        assert_eq!(game("java.exe", &["-jar", "server.jar", "nogui"]), None);
        assert_eq!(
            game("java.exe", &["-cp", "x", "net.fabricmc.loader.impl.launch.knot.KnotServer"]),
            None
        );
        // Marker in another program.
        assert_eq!(game("notepad.exe", &vanilla), None);
    }

    #[test]
    fn simple_exes() {
        let none: [&str; 0] = [];
        assert_eq!(game("valheim.exe", &none), Some("valheim"));
        assert_eq!(game("valheim_server.exe", &none), None);
        assert_eq!(game("ProjectZomboid64.exe", &none), Some("project-zomboid"));
        assert_eq!(game("Terraria.exe", &none), Some("terraria"));
        assert_eq!(game("TerrariaServer.exe", &none), None);
        assert_eq!(game("RustClient.exe", &none), Some("rust"));
        assert_eq!(game("RustDedicated.exe", &none), None);
        assert_eq!(game("7DaysToDie.exe", &none), Some("7-days-to-die"));
    }

    #[test]
    fn factorio_server_flag() {
        assert_eq!(game("factorio.exe", &["--fullscreen"]), Some("factorio"));
        assert_eq!(game("factorio.exe", &["--start-server", "save.zip"]), None);
        assert_eq!(game("factorio", &["--start-server-load-latest"]), None);
    }

    #[test]
    fn candidates() {
        assert!(is_candidate("javaw.exe"));
        assert!(is_candidate("java"));
        assert!(is_candidate("Valheim.exe"));
        // Linux comm truncated to 15 bytes.
        assert!(is_candidate("ProjectZomboid6"));
        assert!(!is_candidate("explorer.exe"));
        assert!(!is_candidate("bash"));
    }
}

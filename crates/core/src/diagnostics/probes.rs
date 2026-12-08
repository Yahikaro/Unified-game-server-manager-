//! Interfaces to the machine outside the server directory, with real
//! implementations. Checks only talk to the machine through these, so tests
//! substitute fakes.

use super::java::{JavaInstall, SystemJavaProbe};
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::path::Path;

pub trait PortProbe {
    /// Whether nothing on this machine listens on `port`.
    fn is_free(&self, port: u16, udp: bool) -> bool;
}

pub trait JavaProbe {
    /// Java installations UGSM can use: bundled runtimes, `JAVA_HOME`, `PATH`.
    fn installations(&self, runtimes_dir: &Path) -> Vec<JavaInstall>;
}

pub trait SystemProbe {
    /// Physical memory in MiB; 0 if unknown.
    fn total_ram_mb(&self) -> u64;
    /// Bytes available to the current user on the volume holding `p`
    /// (`p` itself may not exist yet). `None` if unknown.
    fn free_space(&self, p: &Path) -> Option<u64>;
}

pub struct Probes<'a> {
    pub ports: &'a dyn PortProbe,
    pub java: &'a dyn JavaProbe,
    pub system: &'a dyn SystemProbe,
}

/// Binds `0.0.0.0:<port>` for a moment; a failed bind means the port is busy.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemPortProbe;

impl PortProbe for SystemPortProbe {
    fn is_free(&self, port: u16, udp: bool) -> bool {
        let addr = (Ipv4Addr::UNSPECIFIED, port);
        if udp {
            UdpSocket::bind(addr).is_ok()
        } else {
            TcpListener::bind(addr).is_ok()
        }
    }
}

/// RAM via `sysinfo`, free space via `fs4`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemSystemProbe;

impl SystemProbe for SystemSystemProbe {
    fn total_ram_mb(&self) -> u64 {
        use sysinfo::{MemoryRefreshKind, RefreshKind, System};
        System::new_with_specifics(RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram()))
            .map(|s| s.total_memory() / (1024 * 1024))
            .unwrap_or(0)
    }

    fn free_space(&self, p: &Path) -> Option<u64> {
        // The directory may not exist yet: ask about its nearest existing ancestor.
        let existing = p.ancestors().find(|a| !a.as_os_str().is_empty() && a.exists())?;
        fs4::available_space(existing).ok()
    }
}

/// All real probes in one place: `SystemProbes::default().probes()`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemProbes {
    pub ports: SystemPortProbe,
    pub java: SystemJavaProbe,
    pub system: SystemSystemProbe,
}

impl SystemProbes {
    pub fn probes(&self) -> Probes<'_> {
        Probes {
            ports: &self.ports,
            java: &self.java,
            system: &self.system,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_tcp_port_is_detected() {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(!SystemPortProbe.is_free(port, false));
        drop(listener);
    }

    #[test]
    fn busy_udp_port_is_detected() {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        assert!(!SystemPortProbe.is_free(port, true));
    }

    #[test]
    fn free_port_is_free() {
        // Ask the OS for a free port, release it, then probe it.
        let port = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        assert!(SystemPortProbe.is_free(port, false));
    }

    #[test]
    fn system_probe_reports_ram_and_space() {
        assert!(SystemSystemProbe.total_ram_mb() > 0);
        let dir = tempfile::tempdir().unwrap();
        assert!(SystemSystemProbe.free_space(dir.path()).is_some());
        // A not-yet-created subdirectory resolves to its existing ancestor.
        assert!(SystemSystemProbe.free_space(&dir.path().join("a/b")).is_some());
    }
}

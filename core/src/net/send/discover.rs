//! Finding the other device without typing its address.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};

use super::device_name;
use crate::env::Env;
use crate::net::address::{self, Interface};
use crate::net::Task;

const SERVICE: &str = "_tools-slint._tcp.local.";
const SEARCH: Duration = Duration::from_secs(20);
const MAX_PEERS: usize = 20;

fn daemon(networks: &[Interface]) -> Option<ServiceDaemon> {
    let local: Vec<IfKind> = networks.iter().map(|interface| IfKind::Addr(interface.ip)).collect();
    if local.is_empty() {
        return None;
    }
    let daemon = ServiceDaemon::new().ok()?;
    daemon.disable_interface(IfKind::All).ok()?;
    daemon.enable_interface(local).ok()?;
    Some(daemon)
}

fn end(daemon: &ServiceDaemon) {
    if let Ok(done) = daemon.shutdown() {
        let _ = done.recv_timeout(Duration::from_millis(500));
    }
}

/// Android only lets through these packets while someone asks for it.
struct Multicast<'a>(&'a dyn Env);

impl<'a> Multicast<'a> {
    fn new(env: &'a dyn Env) -> Self {
        env.set_multicast(true);
        Self(env)
    }
}

impl Drop for Multicast<'_> {
    fn drop(&mut self) {
        self.0.set_multicast(false);
    }
}

/// While it exists, the others find this device.
pub struct Announced<'a> {
    daemon: ServiceDaemon,
    name: String,
    _multicast: Multicast<'a>,
}

impl<'a> Announced<'a> {
    pub fn new(env: &'a dyn Env, name: &str, networks: &[Interface], port: u16) -> Option<Self> {
        let daemon = daemon(networks)?;
        // One part of a name in the network has at most 63 bytes.
        let mut name = device_name(name);
        while name.len() > 50 {
            name.pop();
        }
        let mut id = [0; 4];
        aws_lc_rs::rand::fill(&mut id).ok()?;
        let host = format!("tools-{}.local.", crate::encoding::to_hex(&id).replace(' ', "").to_lowercase());
        let addresses: Vec<IpAddr> = networks.iter().map(|interface| interface.ip).collect();
        let info = ServiceInfo::new(SERVICE, &name, &host, &addresses[..], port, None).ok()?;
        let name = info.get_fullname().to_owned();
        daemon.register(info).ok()?;
        Some(Self { daemon, name, _multicast: Multicast::new(env) })
    }
}

impl Drop for Announced<'_> {
    fn drop(&mut self) {
        if let Ok(done) = self.daemon.unregister(&self.name) {
            let _ = done.recv_timeout(Duration::from_millis(300));
        }
        end(&self.daemon);
    }
}

/// Device that is waiting for files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub name: String,
    pub address: SocketAddr,
}

impl Peer {
    pub fn target(&self) -> String {
        super::receive::describe(self.address.ip(), self.address.port())
    }
}

/// Looks for devices for some seconds.
pub fn search(env: &Arc<dyn Env>) -> Task<Vec<Peer>> {
    let env = env.clone();
    Task::start("discover", Vec::new(), move |handle| {
        let networks: Vec<Interface> = address::interfaces().unwrap_or_default().into_iter().filter(|interface| interface.ip.is_ipv4() && address::is_local(interface.ip)).collect();
        let _multicast = Multicast::new(&*env);
        let Some(daemon) = daemon(&networks) else { return };
        let Ok(events) = daemon.browse(SERVICE) else { return end(&daemon) };
        let start = Instant::now();
        while start.elapsed() < SEARCH && !handle.stop().is_set() {
            match events.recv_timeout(Duration::from_millis(100)) {
                Ok(ServiceEvent::ServiceResolved(service)) => {
                    // The one of a network that this device is also in.
                    let ips: Vec<IpAddr> = service.addresses.iter().map(mdns_sd::ScopedIp::to_ip_addr).filter(|ip| ip.is_ipv4() && address::is_local(*ip)).collect();
                    let near = ips.iter().find(|ip| networks.iter().any(|network| is_near(network, **ip))).or(ips.first());
                    let Some(&ip) = near else { continue };
                    let peer = Peer { name: device_name(&mdns_sd::instance_name_unescaped(&service.fullname)), address: SocketAddr::new(ip, service.port) };
                    handle.update(|peers| {
                        peers.retain(|known| known.address != peer.address);
                        if peers.len() < MAX_PEERS {
                            peers.push(peer);
                        }
                    });
                }
                Ok(ServiceEvent::ServiceRemoved(_, name)) => {
                    let name = device_name(&mdns_sd::instance_name_unescaped(&name));
                    handle.update(|peers| peers.retain(|known| known.name != name));
                }
                _ => {}
            }
        }
        end(&daemon);
    })
}

fn is_near(network: &Interface, ip: IpAddr) -> bool {
    let (IpAddr::V4(own), IpAddr::V4(ip)) = (network.ip, ip) else { return false };
    let mask = u32::MAX.checked_shl(32 - u32::from(network.prefix.min(32))).unwrap_or(0);
    u32::from(own) & mask == u32::from(ip) & mask
}

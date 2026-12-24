//! What needs a local network with other devices. It must never be a real one, so
//! `scripts/isolated-network.sh` runs this in a virtual machine that makes its own:
//! 10.77.0.1 here, a router at 10.77.0.2 with 10.88.0.2 behind it, and 10.77.0.3,
//! which does not answer the ping.
#![cfg(target_os = "linux")]

use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tools_core::env::{Env, NoEnv};
use tools_core::net::ping::{Pinger, Reply};
use tools_core::net::send::{discover, receive};
use tools_core::net::{Stop, address, scan, wake};

/// Never in a real network.
fn check_place() {
    let own: Vec<IpAddr> = address::interfaces().unwrap().into_iter().map(|interface| interface.ip).filter(IpAddr::is_ipv4).collect();
    assert_eq!(own, [IpAddr::V4(Ipv4Addr::new(10, 77, 0, 1))], "run it with scripts/isolated-network.sh");
}

#[test]
#[ignore = "run it with scripts/isolated-network.sh"]
fn finds_the_devices() {
    check_place();
    let found = Mutex::new(scan::Progress::default());
    let network = scan::networks().remove(0);
    let start = Instant::now();
    scan::search(&network, &[], &Stop::default(), &|change| change(&mut found.lock().unwrap())).unwrap();
    let devices = found.into_inner().unwrap().devices;
    println!("{:?} {devices:?}", start.elapsed());
    let ips: Vec<String> = devices.keys().map(ToString::to_string).collect();
    assert_eq!(ips, ["10.77.0.1", "10.77.0.2", "10.77.0.3"]);
    assert!(devices[&Ipv4Addr::new(10, 77, 0, 1)].is_this);
    let router = &devices[&Ipv4Addr::new(10, 77, 0, 2)];
    assert!(router.is_router && router.time.is_some() && router.mac.is_some());
    let quiet = &devices[&Ipv4Addr::new(10, 77, 0, 3)];
    assert!(quiet.mac.is_some() && quiet.time.is_some());
}

#[test]
#[ignore = "run it with scripts/isolated-network.sh"]
fn follows_the_way() {
    check_place();
    let mut pinger = Pinger::new("10.88.0.2".parse().unwrap()).unwrap();
    let mut ping = |jumps| pinger.ping(jumps, Duration::from_secs(1), &Stop::default()).unwrap();
    let first = ping(Some(1));
    assert!(matches!(first, Reply::Expired { from: IpAddr::V4(from), .. } if from == Ipv4Addr::new(10, 77, 0, 2)), "{first:?}");
    assert!(matches!(ping(Some(2)), Reply::Echo { .. }));
    assert!(matches!(ping(Some(30)), Reply::Echo { left: Some(63), .. }));
    let mut none = Pinger::new("10.99.0.1".parse().unwrap()).unwrap();
    let reply = none.ping(None, Duration::from_secs(4), &Stop::default()).unwrap();
    assert!(matches!(reply, Reply::Unreachable { from: Some(_) }), "{reply:?}");
}

#[test]
#[ignore = "run it with scripts/isolated-network.sh"]
fn wakes_everyone() {
    check_place();
    let receiver = UdpSocket::bind("0.0.0.0:9").unwrap();
    receiver.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let sent = wake::send([2, 0, 0, 0, 0, 9], None, 9).unwrap();
    assert_eq!(sent, [Ipv4Addr::new(10, 77, 0, 255)]);
    let mut buffer = [0; 200];
    let (size, from) = receiver.recv_from(&mut buffer).unwrap();
    assert_eq!((size, from.ip()), (102, IpAddr::V4(Ipv4Addr::new(10, 77, 0, 1))));
}

#[test]
#[ignore = "run it with scripts/isolated-network.sh"]
fn devices_find_each_other() {
    check_place();
    let env: Arc<dyn Env> = Arc::new(NoEnv);
    let receiver = receive::start(&env, receive::Options { name: "Sala. de Ana".into(), port: 48650, announce: true });
    let search = discover::search(&env);
    let wait = |ready: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !ready() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(50));
        }
        println!("{:?}", start.elapsed());
    };
    wait(&|| search.look(|peers| peers.len() == 1));
    let peer = search.look(|peers| peers[0].clone());
    assert_eq!((&*peer.name, &*peer.target()), ("Sala. de Ana", "10.77.0.1"));
    drop(receiver);
    // It says goodbye.
    wait(&|| search.look(|peers| peers.is_empty()));
}

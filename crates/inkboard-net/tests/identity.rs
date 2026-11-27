//! A host that keeps its identity secret keeps its network id. Loopback only: nothing leaves the machine.
#![cfg(not(target_arch = "wasm32"))]

use inkboard_net::{Identity, IrohTransport, NetConfig};

fn id_with(identity: Option<Identity>) -> String {
    IrohTransport::host(NetConfig { identity, ..NetConfig::loopback() }).unwrap().local_id().unwrap()
}

#[test]
fn the_same_secret_gives_the_same_host_id() {
    let kept = Identity([7; 32]);
    assert_eq!(id_with(Some(kept.clone())), id_with(Some(kept)));
    assert_ne!(id_with(Some(Identity([7; 32]))), id_with(Some(Identity([8; 32]))));
    assert_ne!(id_with(None), id_with(None), "without a secret, every start is somebody new");
}

#[test]
fn the_secret_never_shows() {
    let cfg = NetConfig { identity: Some(Identity([42; 32])), ..NetConfig::loopback() };
    let shown = format!("{cfg:?}");
    assert!(shown.contains("Identity(..)") && !shown.contains("42"), "{shown}");
}

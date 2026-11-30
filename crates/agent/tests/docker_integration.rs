//! Integration test against a real Docker daemon. Runs only when
//! `QUASAR_DOCKER_TESTS=1` (CI job `docker`); otherwise it is a no-op.
//!
//! It starts a throw-away `alpine` container with the Docker CLI (creation
//! is outside Quasar's allowlist on purpose), then exercises every allowlisted
//! operation through `BollardEngine`, and cleans up whatever happens.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test code

use std::process::Command;
use std::time::Duration;

use futures_util::StreamExt;
use quasar_agent::docker::{BollardEngine, ContainerEngine};
use quasar_core::containers::{ContainerId, ContainerOp, ContainerState};

const NAME: &str = "quasar-it-alpine";

struct Cleanup;

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = Command::new("docker").args(["rm", "-f", NAME]).output();
    }
}

fn docker(args: &[&str]) -> String {
    let out = Command::new("docker")
        .args(args)
        .output()
        .expect("docker CLI");
    assert!(
        out.status.success(),
        "docker {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

async fn state_of(engine: &BollardEngine, id: ContainerId) -> Option<ContainerState> {
    engine
        .list()
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.id == id)
        .map(|c| c.state)
}

async fn wait_state(engine: &BollardEngine, id: ContainerId, want: ContainerState) {
    for _ in 0..50 {
        if state_of(engine, id).await == Some(want) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("container never reached {want:?}");
}

#[tokio::test]
async fn allowlist_against_real_docker() {
    if std::env::var("QUASAR_DOCKER_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set QUASAR_DOCKER_TESTS=1 to run against a real Docker daemon");
        return;
    }
    let _cleanup = Cleanup;
    let _ = Command::new("docker").args(["rm", "-f", NAME]).output();
    let full = docker(&[
        "run",
        "-d",
        "--name",
        NAME,
        "alpine:3",
        "sh",
        "-c",
        "i=0; while true; do echo tick $i; i=$((i+1)); sleep 0.2; done",
    ]);
    let id = ContainerId::parse(&full).expect("full container id");

    let engine = BollardEngine::connect().await.expect("Docker reachable");

    // List: present, running, name without the slash.
    let c = engine
        .list()
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.id == id)
        .unwrap();
    assert_eq!((c.name.as_str(), c.state), (NAME, ContainerState::Running));
    assert!(c.image.starts_with("alpine"));

    // Logs: follow with tail.
    let mut logs = engine.logs(id, 5);
    let first = tokio::time::timeout(Duration::from_secs(10), logs.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(first.text.starts_with("tick"), "{first:?}");
    drop(logs);

    // Stats: cumulative counters advance.
    let mut stats = engine.stats(id);
    let a = tokio::time::timeout(Duration::from_secs(10), stats.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let b = tokio::time::timeout(Duration::from_secs(10), stats.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(b.system_total >= a.system_total && a.mem_limit > 0);
    drop(stats);

    // Pause / unpause / stop / start / restart / kill.
    engine.act(id, ContainerOp::Pause).await.unwrap();
    wait_state(&engine, id, ContainerState::Paused).await;
    engine.act(id, ContainerOp::Unpause).await.unwrap();
    wait_state(&engine, id, ContainerState::Running).await;
    engine.act(id, ContainerOp::Stop).await.unwrap();
    wait_state(&engine, id, ContainerState::Exited).await;
    engine.act(id, ContainerOp::Start).await.unwrap();
    wait_state(&engine, id, ContainerState::Running).await;
    engine.act(id, ContainerOp::Restart).await.unwrap();
    wait_state(&engine, id, ContainerState::Running).await;

    // Remove without force refuses a running container (allowlist semantics).
    assert!(engine.act(id, ContainerOp::Remove).await.is_err());
    engine.act(id, ContainerOp::Kill).await.unwrap();
    wait_state(&engine, id, ContainerState::Exited).await;
    engine.act(id, ContainerOp::Remove).await.unwrap();
    for _ in 0..25 {
        if state_of(&engine, id).await.is_none() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("container was not removed");
}

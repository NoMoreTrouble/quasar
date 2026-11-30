//! End-to-end tests of the container features against a fake Docker engine:
//! list and stats, role enforcement, protocol-enforced confirmation, replay,
//! unknown containers, logs, Docker unavailable, audit log.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test code

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{FakeEngine, TestAgent, WAIT, cid, fast_config, id};
use quasar_agent::client::Client;
use quasar_agent::docker::ContainerEngine;
use quasar_core::auth::Role;
use quasar_core::containers::{
    ActionOutcome, ActionRequest, ContainerList, ContainerOp, ContainerState,
};
use quasar_core::protocol::{ErrorCode, Payload};
use quasar_security::DeviceIdentity;
use tokio::time::timeout;

async fn agent_with(roles: &[(&DeviceIdentity, Role)]) -> (TestAgent, Arc<FakeEngine>) {
    let engine = FakeEngine::new();
    let dyn_engine: Arc<dyn ContainerEngine> = engine.clone();
    let agent = TestAgent::start_with(fast_config(), roles, Some(dyn_engine)).await;
    (agent, engine)
}

async fn connect(agent: &TestAgent, me: &DeviceIdentity) -> Client {
    let mut c = Client::connect(agent.addr, me, Some(agent.agent_key), "tester")
        .await
        .unwrap();
    // Watching keeps the session alive and gives the agent a current list.
    c.watch_containers(Duration::from_millis(250))
        .await
        .unwrap();
    let _ = next_list(&mut c, |_| true).await;
    c
}

async fn next_list(c: &mut Client, ok: impl Fn(&ContainerList) -> bool) -> ContainerList {
    timeout(WAIT, async {
        loop {
            if let Payload::Containers(l) = c.next_event().await.unwrap()
                && ok(&l)
            {
                return l;
            }
        }
    })
    .await
    .expect("no matching container list")
}

/// Sends an action and returns the reply (skipping stream messages).
async fn act(
    c: &mut Client,
    request_id: u32,
    op: ContainerOp,
    n: u8,
    confirm: Option<[u8; 16]>,
) -> Payload {
    c.container_action(ActionRequest {
        request_id,
        container: cid(n),
        op,
        confirm,
    })
    .await
    .unwrap();
    timeout(WAIT, async {
        loop {
            if let p @ (Payload::ActionResult { .. }
            | Payload::ConfirmRequired { .. }
            | Payload::Error(_)) = c.next_event().await.unwrap()
            {
                return p;
            }
        }
    })
    .await
    .expect("no action reply")
}

fn outcome(p: &Payload) -> &ActionOutcome {
    match p {
        Payload::ActionResult { outcome, .. } => outcome,
        other => panic!("expected ActionResult, got {other:?}"),
    }
}

#[tokio::test]
async fn viewer_sees_list_with_stats_but_cannot_act() {
    let me = id();
    let (agent, engine) = agent_with(&[(&me, Role::Viewer)]).await;
    let mut c = connect(&agent, &me).await;
    let list = next_list(&mut c, |l| {
        l.containers
            .iter()
            .any(|x| x.name == "web" && x.cpu_permille.is_some())
    })
    .await;
    assert!(list.available);
    assert_eq!(list.containers[0].name, "web", "running containers first");
    assert_eq!(list.containers[0].state, ContainerState::Running);
    assert_eq!(list.containers[0].cpu_permille, Some(100));
    assert_eq!(
        list.containers[1].cpu_permille, None,
        "no stats for stopped containers"
    );

    let r = act(&mut c, 1, ContainerOp::Stop, 1, None).await;
    assert_eq!(outcome(&r), &ActionOutcome::Forbidden);
    assert_eq!(engine.actions().len(), 0, "nothing must reach Docker");
    agent.stop().await;
}

#[tokio::test]
async fn operator_controls_but_cannot_destroy() {
    let me = id();
    let (agent, engine) = agent_with(&[(&me, Role::Operator)]).await;
    let mut c = connect(&agent, &me).await;
    assert_eq!(
        outcome(&act(&mut c, 1, ContainerOp::Stop, 1, None).await),
        &ActionOutcome::Ok
    );
    assert_eq!(
        outcome(&act(&mut c, 2, ContainerOp::Remove, 2, None).await),
        &ActionOutcome::Forbidden
    );
    assert_eq!(
        outcome(&act(&mut c, 3, ContainerOp::Kill, 1, None).await),
        &ActionOutcome::Forbidden
    );
    assert_eq!(engine.actions(), vec![(cid(1), ContainerOp::Stop)]);
    agent.stop().await;
}

#[tokio::test]
async fn destructive_actions_need_a_one_time_confirmation() {
    let me = id();
    let (agent, engine) = agent_with(&[(&me, Role::Admin)]).await;
    let mut c = connect(&agent, &me).await;

    // Step 1: no token → ConfirmRequired, nothing executed.
    let Payload::ConfirmRequired {
        request_id,
        token,
        expires_in_s,
    } = act(&mut c, 10, ContainerOp::Remove, 2, None).await
    else {
        panic!("expected ConfirmRequired");
    };
    assert_eq!((request_id, expires_in_s), (10, 30));
    assert_eq!(engine.actions().len(), 0);

    // A token for another container is refused (and consumed).
    assert_eq!(
        outcome(&act(&mut c, 11, ContainerOp::Remove, 1, Some(token)).await),
        &ActionOutcome::InvalidConfirmation
    );
    // So is a forged token.
    let Payload::ConfirmRequired { token, .. } =
        act(&mut c, 12, ContainerOp::Remove, 2, None).await
    else {
        panic!()
    };
    let mut forged = token;
    forged[0] ^= 1;
    assert_eq!(
        outcome(&act(&mut c, 13, ContainerOp::Remove, 2, Some(forged)).await),
        &ActionOutcome::InvalidConfirmation
    );

    // Proper flow: request → confirm → done; the token cannot be reused.
    let Payload::ConfirmRequired { token, .. } =
        act(&mut c, 14, ContainerOp::Remove, 2, None).await
    else {
        panic!()
    };
    assert_eq!(
        outcome(&act(&mut c, 15, ContainerOp::Remove, 2, Some(token)).await),
        &ActionOutcome::Ok
    );
    assert_eq!(
        outcome(&act(&mut c, 16, ContainerOp::Remove, 2, Some(token)).await),
        &ActionOutcome::InvalidConfirmation
    );
    assert_eq!(engine.actions(), vec![(cid(2), ContainerOp::Remove)]);

    // Docker errors are reported, not hidden (removing a running container).
    let Payload::ConfirmRequired { token, .. } =
        act(&mut c, 17, ContainerOp::Remove, 1, None).await
    else {
        panic!()
    };
    assert!(matches!(
        outcome(&act(&mut c, 18, ContainerOp::Remove, 1, Some(token)).await),
        ActionOutcome::Failed(m) if m.contains("running")
    ));
    agent.stop().await;
}

#[tokio::test]
async fn replayed_request_ids_and_unknown_containers_are_refused() {
    let me = id();
    let (agent, engine) = agent_with(&[(&me, Role::Operator)]).await;
    let mut c = connect(&agent, &me).await;
    assert_eq!(
        outcome(&act(&mut c, 5, ContainerOp::Restart, 1, None).await),
        &ActionOutcome::Ok
    );
    assert_eq!(
        outcome(&act(&mut c, 5, ContainerOp::Restart, 1, None).await),
        &ActionOutcome::Replayed
    );
    assert_eq!(
        outcome(&act(&mut c, 4, ContainerOp::Restart, 1, None).await),
        &ActionOutcome::Replayed
    );
    assert_eq!(
        outcome(&act(&mut c, 6, ContainerOp::Start, 99, None).await),
        &ActionOutcome::NotFound
    );
    assert_eq!(engine.actions().len(), 1);
    agent.stop().await;
}

#[tokio::test]
async fn logs_need_operator_and_stream_lines() {
    let viewer = id();
    let operator = id();
    let (agent, _engine) =
        agent_with(&[(&viewer, Role::Viewer), (&operator, Role::Operator)]).await;

    let mut v = connect(&agent, &viewer).await;
    v.follow_logs(cid(1), 100).await.unwrap();
    let r = timeout(WAIT, async {
        loop {
            match v.next_event().await.unwrap() {
                Payload::Error(code) => return code,
                Payload::Logs { .. } => panic!("viewer must not receive logs"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(r, ErrorCode::Forbidden);

    let mut o = connect(&agent, &operator).await;
    o.follow_logs(cid(1), 100).await.unwrap();
    let mut got = Vec::new();
    timeout(WAIT, async {
        while got.len() < 10 {
            if let Payload::Logs { container, lines } = o.next_event().await.unwrap() {
                assert_eq!(container, cid(1));
                got.extend(lines.into_iter().map(|l| l.text));
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(got[0], "line 0");
    assert_eq!(got[9], "line 9");
    o.stop_logs().await.unwrap();
    agent.stop().await;
}

#[tokio::test]
async fn docker_unavailable_is_reported() {
    let me = id();
    let agent = TestAgent::start(fast_config(), &[(&me, Role::Admin)]).await;
    let mut c = Client::connect(agent.addr, &me, None, "t").await.unwrap();
    c.watch_containers(Duration::from_millis(250))
        .await
        .unwrap();
    let list = next_list(&mut c, |_| true).await;
    assert!(!list.available);
    assert_eq!(
        outcome(&act(&mut c, 1, ContainerOp::Start, 1, None).await),
        &ActionOutcome::Unavailable
    );
    agent.stop().await;
}

#[tokio::test]
async fn every_action_is_audited() {
    let me = id();
    let (agent, _engine) = agent_with(&[(&me, Role::Operator)]).await;
    let mut c = connect(&agent, &me).await;
    act(&mut c, 1, ContainerOp::Stop, 1, None).await;
    act(&mut c, 2, ContainerOp::Remove, 2, None).await; // forbidden for operator
    c.follow_logs(cid(1), 5).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let lines = agent.audit_lines();
    let events: Vec<(String, String)> = lines
        .iter()
        .map(|l| {
            (
                l["event"].as_str().unwrap().to_owned(),
                l["outcome"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert!(
        events.contains(&("container.stop".into(), "ok".into())),
        "{events:?}"
    );
    assert!(
        events.contains(&("container.remove".into(), "forbidden".into())),
        "{events:?}"
    );
    assert!(
        events.contains(&("logs.open".into(), "ok".into())),
        "{events:?}"
    );
    let device = me.public_key().fingerprint().to_string();
    assert!(
        lines
            .iter()
            .all(|l| l["device"] == device.as_str() && l["role"] == "operator")
    );
    assert!(
        lines
            .iter()
            .any(|l| l["target"].as_str().unwrap().contains("web"))
    );
    agent.stop().await;
}

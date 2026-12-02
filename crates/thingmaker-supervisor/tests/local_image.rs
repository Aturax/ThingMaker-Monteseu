//! A local image model through the real session actor: ThingMaker's own
//! image agent (`thingmaker-local-chat --thingmaker-local-image`), as a
//! session or a Local Artist helper runs it.
//!
//! Without an engine the turn fails with a message that says where to set
//! it up. With `THINGMAKER_REAL_IMAGES=<data>/local-models/images` (engine
//! and FLUX.2 [klein] 4B installed) a real picture is made in the workspace.

use std::{path::PathBuf, time::Duration};

use thingmaker_supervisor::{
    acp::LaunchTarget,
    agents::{
        PermissionStance,
        claude::launch::ClaudeLaunchOptions,
        local::{LocalKind, LocalTarget, images},
    },
    supervisor::{AgentLaunch, Provider, SessionActor, SessionActorConfig, SessionEvent, TurnEffect, TurnPhase},
};

fn config(root: &std::path::Path, local_home: &std::path::Path) -> SessionActorConfig {
    let program = PathBuf::from(env!("CARGO_BIN_EXE_thingmaker-local-chat"));
    let mut options = ClaudeLaunchOptions::new(root, program.clone(), vec![images::IMAGE_ARG.to_string()]);
    options.permission_mode = PermissionStance::AcceptEdits;
    options.local = Some(LocalTarget { kind: LocalKind::Image, model: "flux2-klein-4b".into(), served: "flux2-klein-4b".into(), window: 0, home: local_home.to_path_buf() });
    let mut config = SessionActorConfig::new(LaunchTarget::executable(program), AgentLaunch::Claude(options));
    config.timeouts.turn = Duration::from_secs(600);
    config.timeouts.control = Duration::from_secs(5);
    config.timeouts.shutdown = Duration::from_secs(5);
    config
}

async fn settle(subscription: &mut thingmaker_supervisor::supervisor::EventSubscription, within: Duration) -> Vec<SessionEvent> {
    let mut seen = Vec::new();
    let deadline = tokio::time::Instant::now() + within;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let event = tokio::time::timeout(remaining, subscription.recv()).await.unwrap_or_else(|_| panic!("timed out; saw {seen:#?}")).expect("stream open");
        let done = matches!(&event.payload, SessionEvent::Turn(TurnEffect::Settled { .. }));
        seen.push(event.payload.clone());
        if done {
            return seen;
        }
    }
}

fn settled(events: &[SessionEvent]) -> Option<(TurnPhase, Option<String>)> {
    events.iter().find_map(|event| match event {
        SessionEvent::Turn(TurnEffect::Settled { phase, error, .. }) => Some((*phase, error.clone())),
        _ => None,
    })
}

/// Everything the session said, as text to search.
fn said(events: &[SessionEvent]) -> String {
    events.iter().map(|event| serde_json::to_string(event).unwrap_or_default()).collect::<Vec<_>>().join("\n")
}

#[tokio::test]
async fn without_an_engine_the_turn_says_where_to_set_it_up() {
    let root = tempfile::tempdir().unwrap();
    let local_home = tempfile::tempdir().unwrap();
    let config = config(root.path(), local_home.path());
    assert_eq!(config.launch.provider(), Provider::Local);
    let actor = SessionActor::open(config).await.expect("attached");
    let mut subscription = actor.subscribe();
    actor.submit_text("r1", "A lighthouse at dusk").await.expect("accepted");
    let events = settle(&mut subscription, Duration::from_secs(20)).await;
    let (phase, error) = settled(&events).expect("settled");
    assert_ne!(phase, TurnPhase::Succeeded, "saw {events:#?}");
    let text = format!("{error:?} {}", said(&events));
    assert!(text.contains("Local Image Generation"), "the failure names where to set it up: {text}");
    actor.stop().await.expect("stopped");
}

#[tokio::test]
async fn a_real_picture_through_the_session_actor() {
    let Some(images_home) = std::env::var_os("THINGMAKER_REAL_IMAGES").map(PathBuf::from) else { return };
    let local_home = images_home.parent().expect("the images folder sits in the Local Models folder").to_path_buf();
    let root = tempfile::tempdir().unwrap();
    let actor = SessionActor::open(config(root.path(), &local_home)).await.expect("attached");
    let mut subscription = actor.subscribe();
    actor.submit_text("r1", "A tiny green frog on a lily pad, children's book illustration\nSize: 512\nSave as: art/frog.png").await.expect("accepted");
    let events = settle(&mut subscription, Duration::from_secs(600)).await;
    let (phase, error) = settled(&events).expect("settled");
    assert_eq!(phase, TurnPhase::Succeeded, "{error:?}");
    let text = said(&events);
    assert!(text.contains("![A tiny green frog on a lily pad, children's book illustration](art/frog.png)"), "{text}");
    assert!(std::fs::read(root.path().join("art/frog.png")).unwrap().starts_with(b"\x89PNG"));
    actor.stop().await.expect("stopped");
}

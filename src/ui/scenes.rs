//! Ready-made app states for screenshots and UI tests: the demo workspace and a fixed clock.

use super::{DraftKey, NatterApp, PickerTarget, TimeFmt};
use crate::backend::{self, demo, Event};
use crate::slack::socket::Status;

pub const SCENES: &[&str] = &["channel", "thread", "search", "profile", "signin", "picker"];

/// 2026-11-30 10:45 in UTC+1.
pub fn time() -> TimeFmt {
    TimeFmt::fixed(3600, (demo::BASE + 105 * 60) * 1000)
}

/// The demo workspace, signed in, with `#launch-plan` open.
pub fn signed_in(handle: backend::Handle) -> NatterApp {
    let mut app = NatterApp::new(handle, None).with_time(time());
    app.demo = true;
    app.apply(Event::WorkspaceReady {
        info: demo::info(),
        fresh: false,
    });
    app.apply(Event::WorkspaceReady {
        info: demo::second_info(),
        fresh: false,
    });
    app.active = Some(demo::TEAM.into());
    app.apply(Event::Users {
        team: demo::TEAM.into(),
        users: demo::users(),
    });
    app.apply(Event::Emoji {
        team: demo::TEAM.into(),
        emoji: demo::emoji(),
    });
    if let Some(ws) = app.ws_mut() {
        for s in demo::starred() {
            ws.starred.insert(s.to_string());
        }
    }
    app.selected.insert(demo::TEAM.into(), demo::LAUNCH.into());
    app.apply(Event::Conversations {
        team: demo::TEAM.into(),
        conversations: demo::conversations(),
    });
    app.apply(Event::Connection {
        team: demo::TEAM.into(),
        status: Status::Connected,
        note: None,
    });
    if let Some(ws) = app
        .workspaces
        .iter_mut()
        .find(|w| w.info.team_id == "T0DEMO0002")
    {
        ws.set_conversations(vec![]);
        ws.status = Status::Connected;
    }
    app.open_conversation(demo::LAUNCH);
    // A mention in the second workspace, so the rail shows a badge.
    if let Some(ws) = app
        .workspaces
        .iter_mut()
        .find(|w| w.info.team_id == "T0DEMO0002")
    {
        ws.set_conversations(vec![crate::model::Conversation {
            id: "C0GUILDGEN".into(),
            kind: crate::model::ConvKind::Channel,
            name: "general".into(),
            dm_user: None,
            topic: String::new(),
            purpose: String::new(),
            members: 120,
            last_read: String::new(),
            unread: 3,
            mentions: 2,
            latest: String::new(),
            is_general: true,
        }]);
    }
    app
}

/// A named scene, or `None` for an unknown name.
pub fn app(scene: &str) -> Option<NatterApp> {
    let (handle, _rx) = backend::detached();
    let mut app = if scene == "signin" {
        let mut a = NatterApp::new(handle, None).with_time(time());
        a.demo = true;
        a
    } else {
        signed_in(handle)
    };
    match scene {
        "channel" => {
            app.draft_mut(DraftKey {
                team: demo::TEAM.into(),
                channel: demo::LAUNCH.into(),
                thread: None,
            })
            .push_str("Thanks all! I'll post the go/no-go notes here after the call.");
        }
        "thread" => app.open_thread(demo::LAUNCH, demo::THREAD_TS),
        "search" => {
            app.search.query = "load test".into();
            app.run_search();
        }
        "profile" => app.open_profile(demo::mara()),
        "picker" => {
            app.picker = Some(PickerTarget::Reaction {
                channel: demo::LAUNCH.into(),
                ts: demo::THREAD_TS.into(),
            });
        }
        "signin" => {}
        _ => return None,
    }
    Some(app)
}

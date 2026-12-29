//! hall: one reeve per workspace, kept at the door (decision 81).
//!
//! A `pane.move` that would put a live reeve's pane into a workspace where another live reeve's
//! pane already sits is refused. Hall reads reeve's listing for it at that moment, with the
//! command the config names for the reeve tree (`[reeve] listing_command`, decision 49), once
//! per move of a pane into another workspace that already exists, and at no other time. A
//! listing that cannot be read (no command configured, a command that fails, times out or
//! prints what does not read) lets the move through: the guard fails open, and reeve's own seat
//! checks stay the backstop.

use std::path::PathBuf;

use crate::client::reeve_listing::{self, ReeveListing, ReeveListingRead, ReeveListingSpec};
use crate::layout::PaneId;

use super::App;

/// How the server reads the listing at a move: the configured command and its timeout, where
/// it keeps the record of a running read (none in tests), and the hall session whose reeves
/// count, as the client's reeve tree takes it.
#[derive(Debug, Clone)]
pub(crate) struct ReeveMoveGuard {
    spec: ReeveListingSpec,
    runs: Option<PathBuf>,
    session: String,
}

impl ReeveMoveGuard {
    /// None when no listing command is configured: then nothing is guarded.
    pub(crate) fn from_config(config: &crate::config::ReeveConfig) -> Option<Self> {
        ReeveListingSpec::from_config(config).map(|spec| Self {
            spec,
            runs: Some(reeve_listing::runs_dir()),
            session: crate::session::active_name()
                .unwrap_or_else(|| crate::session::DEFAULT_SESSION_NAME.to_owned()),
        })
    }

    #[cfg(test)]
    pub(crate) fn for_test(command: Vec<String>, timeout: std::time::Duration) -> Self {
        Self {
            spec: ReeveListingSpec {
                command,
                interval: timeout,
                timeout,
            },
            runs: None,
            session: "hall-test".to_owned(),
        }
    }

    fn read(&self) -> ReeveListingRead {
        reeve_listing::read_listing_now(&self.spec.command, self.spec.timeout, self.runs.as_deref())
    }
}

/// The live reeve whose pane sits in the workspace a move would bring another live reeve into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReeveHoldingWorkspace {
    pub(crate) name: String,
    pub(crate) pane_id: String,
}

impl App {
    /// Whether moving the pane `pane_id` of workspace `source_ws_idx` into workspace
    /// `target_ws_idx` must be refused, and the reeve that holds the target when it must. Reads
    /// the listing only for a move into another existing workspace; any listing that does not
    /// read lets the move through, logged.
    pub(crate) fn reeve_holding_move_target(
        &self,
        source_ws_idx: usize,
        pane_id: PaneId,
        target_ws_idx: usize,
    ) -> Option<ReeveHoldingWorkspace> {
        if source_ws_idx == target_ws_idx {
            return None;
        }
        let Some(guard) = self.reeve_move_guard.as_ref() else {
            tracing::debug!(
                event = "reeve.move_guard",
                "no [reeve] listing_command configured; pane move not checked"
            );
            return None;
        };
        let listing = match guard.read() {
            Ok(listing) => listing,
            Err(reason) => {
                tracing::warn!(
                    event = "reeve.move_guard",
                    reason = reason.as_str(),
                    "hall let a pane move through unchecked: the reeve listing did not read"
                );
                return None;
            }
        };
        self.reeve_holding_in_listing(
            &listing,
            &guard.session,
            source_ws_idx,
            pane_id,
            target_ws_idx,
        )
    }

    /// The check itself, on a listing read: the moving pane must be a live reeve's of this hall
    /// session, and another live reeve's pane of this session must sit in the target workspace.
    /// A listing's pane id is resolved as `pane get` resolves it, so an id a pane kept from
    /// before an earlier move still names it.
    fn reeve_holding_in_listing(
        &self,
        listing: &ReeveListing,
        session: &str,
        source_ws_idx: usize,
        pane_id: PaneId,
        target_ws_idx: usize,
    ) -> Option<ReeveHoldingWorkspace> {
        let live_reeve_panes = listing
            .reeves
            .iter()
            .filter(|reeve| reeve.live && reeve.session.in_session(session))
            .filter_map(|reeve| {
                let listed = reeve.session.pane_id.as_deref()?;
                let (ws_idx, pane) = self.parse_pane_id(listed)?;
                Some((reeve, ws_idx, pane))
            })
            .collect::<Vec<_>>();
        let moving_is_reeve = live_reeve_panes
            .iter()
            .any(|(_, ws_idx, pane)| *ws_idx == source_ws_idx && *pane == pane_id);
        if !moving_is_reeve {
            return None;
        }
        live_reeve_panes
            .into_iter()
            .find(|(_, ws_idx, pane)| *ws_idx == target_ws_idx && *pane != pane_id)
            .map(|(reeve, ws_idx, pane)| ReeveHoldingWorkspace {
                name: reeve.name.clone(),
                pane_id: self
                    .public_pane_id(ws_idx, pane)
                    .or_else(|| reeve.session.pane_id.clone())
                    .unwrap_or_default(),
            })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::api::schema::{
        ErrorResponse, Method, PaneMoveDestination, PaneMoveParams, Request, ResponseResult,
        SplitDirection, SuccessResponse,
    };
    use crate::config::Config;
    use crate::workspace::Workspace;

    /// An app with one workspace per name, each with one pane.
    fn app(names: &[&str]) -> App {
        let (_api_tx, api_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            &Config::default(),
            crate::app::AppPolicy::TEST,
            None,
            api_rx,
            crate::api::EventHub::default(),
        );
        app.state.workspaces = names.iter().map(|name| Workspace::test_new(name)).collect();
        app.state.ensure_test_terminals();
        app
    }

    fn root(app: &App, ws_idx: usize) -> String {
        let pane = app.state.workspaces[ws_idx].tabs[0].root_pane;
        app.public_pane_id(ws_idx, pane).unwrap()
    }

    /// A listed reeve: its name, its pane, whether it is live and its hall session.
    fn reeve(name: &str, pane_id: &str, live: bool, session: &str) -> serde_json::Value {
        serde_json::json!({
            "name": name,
            "session": { "backend": "hall", "name": session, "pane_id": pane_id },
            "live": live,
        })
    }

    fn hand(id: &str, owner: &str, pane_id: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id, "office": "mason", "owner_reeve": owner, "hand_state": "working",
            "session": { "backend": "hall", "name": "hall-test", "pane_id": pane_id },
        })
    }

    /// Guards `app` with a listing command that prints these reeves and errands.
    fn guard(app: &mut App, reeves: Vec<serde_json::Value>, errands: Vec<serde_json::Value>) {
        let listing = serde_json::json!({ "version": 1, "reeves": reeves, "errands": errands });
        app.reeve_move_guard = Some(ReeveMoveGuard::for_test(
            vec!["printf".into(), "%s".into(), listing.to_string()],
            Duration::from_secs(5),
        ));
    }

    fn move_pane(app: &mut App, pane_id: &str, destination: PaneMoveDestination) -> String {
        app.handle_api_request(Request {
            id: "req".into(),
            method: Method::PaneMove(PaneMoveParams {
                pane_id: pane_id.into(),
                destination,
                focus: false,
            }),
        })
    }

    fn to_tab(app: &App, ws_idx: usize) -> PaneMoveDestination {
        PaneMoveDestination::Tab {
            tab_id: app.public_tab_id(ws_idx, 0).unwrap(),
            target_pane_id: None,
            split: SplitDirection::Right,
            ratio: None,
        }
    }

    fn to_new_tab(app: &App, ws_idx: usize) -> PaneMoveDestination {
        PaneMoveDestination::NewTab {
            workspace_id: Some(app.public_workspace_id(ws_idx)),
            label: None,
        }
    }

    impl App {
        /// The pane's id now, for the id it was known by.
        fn public_pane_id_for_test(&self, pane_id: &str) -> Option<String> {
            let (ws_idx, pane) = self.parse_pane_id(pane_id)?;
            self.public_pane_id(ws_idx, pane)
        }
    }

    fn refused(response: &str) -> ErrorResponse {
        serde_json::from_str(response).unwrap_or_else(|_| panic!("expected refusal: {response}"))
    }

    fn moved(response: &str) {
        let success: SuccessResponse = serde_json::from_str(response)
            .unwrap_or_else(|_| panic!("expected pane move: {response}"));
        let ResponseResult::PaneMove { move_result } = success.result else {
            panic!("expected pane move: {response}");
        };
        assert!(move_result.changed, "{response}");
    }

    /// Two reeves, `aldric` in `home` and `bertil` in `held`, and a third workspace `spare`.
    fn two_reeves() -> (App, String, String) {
        let mut app = app(&["home", "held", "spare"]);
        let (aldric, bertil) = (root(&app, 0), root(&app, 1));
        guard(
            &mut app,
            vec![
                reeve("aldric", &aldric, true, "hall-test"),
                reeve("bertil", &bertil, true, "hall-test"),
            ],
            Vec::new(),
        );
        (app, aldric, bertil)
    }

    #[test]
    fn a_reeve_moved_into_a_tab_of_a_workspace_another_reeve_holds_is_refused() {
        let (mut app, aldric, bertil) = two_reeves();
        let destination = to_tab(&app, 1);
        let refusal = refused(&move_pane(&mut app, &aldric, destination));
        assert_eq!(refusal.error.code, "reeve_workspace_held");
        assert!(
            refusal.error.message.contains("reeve bertil"),
            "{refusal:?}"
        );
        assert!(refusal.error.message.contains(&bertil), "{refusal:?}");
        // Nothing moved.
        assert_eq!(app.parse_pane_id(&aldric).map(|(ws, _)| ws), Some(0));
        assert_eq!(app.state.workspaces[1].tabs[0].panes.len(), 1);
    }

    #[test]
    fn a_reeve_moved_into_a_new_tab_of_a_workspace_another_reeve_holds_is_refused() {
        let (mut app, aldric, _) = two_reeves();
        let destination = to_new_tab(&app, 1);
        let refusal = refused(&move_pane(&mut app, &aldric, destination));
        assert_eq!(refusal.error.code, "reeve_workspace_held");
        assert!(refusal.error.message.contains("bertil"), "{refusal:?}");
        assert_eq!(app.state.workspaces[1].tabs.len(), 1);
    }

    #[test]
    fn a_reeve_that_kept_its_id_from_an_earlier_move_is_still_known() {
        let (mut app, aldric, _) = two_reeves();
        let held = app.public_workspace_id(1);
        // aldric moves to `spare` first, keeping its old id as an alias the listing still names;
        // `home`, left empty, closes.
        let destination = to_tab(&app, 2);
        moved(&move_pane(&mut app, &aldric, destination));
        assert_ne!(app.public_pane_id_for_test(&aldric), Some(aldric.clone()));
        let destination = PaneMoveDestination::NewTab {
            workspace_id: Some(held),
            label: None,
        };
        let refusal = refused(&move_pane(&mut app, &aldric, destination));
        assert_eq!(refusal.error.code, "reeve_workspace_held");
    }

    #[test]
    fn a_reeve_moved_into_a_workspace_with_no_reeve_moves() {
        let (mut app, aldric, _) = two_reeves();
        let destination = to_tab(&app, 2);
        moved(&move_pane(&mut app, &aldric, destination));
    }

    #[test]
    fn a_reeve_moved_into_a_workspace_holding_only_hands_moves() {
        let mut app = app(&["home", "held", "hands"]);
        let (aldric, bertil, hand_pane) = (root(&app, 0), root(&app, 1), root(&app, 2));
        guard(
            &mut app,
            vec![
                reeve("aldric", &aldric, true, "hall-test"),
                reeve("bertil", &bertil, true, "hall-test"),
            ],
            vec![hand("bertil-fix", "bertil", &hand_pane)],
        );
        let destination = to_new_tab(&app, 2);
        moved(&move_pane(&mut app, &aldric, destination));
    }

    #[test]
    fn a_reeve_moved_within_its_own_workspace_moves() {
        let (mut app, aldric, _) = two_reeves();
        app.state.workspaces[0].test_add_tab(Some("second"));
        let destination = PaneMoveDestination::Tab {
            tab_id: app.public_tab_id(0, 1).unwrap(),
            target_pane_id: None,
            split: SplitDirection::Right,
            ratio: None,
        };
        moved(&move_pane(&mut app, &aldric, destination));
        let destination = to_new_tab(&app, 0);
        moved(&move_pane(&mut app, &aldric, destination));
    }

    #[test]
    fn a_reeve_moved_into_a_new_workspace_moves_without_reading_the_listing() {
        let (mut app, aldric, _) = two_reeves();
        // A listing that would fail if read: the move must not need it.
        app.reeve_move_guard = Some(ReeveMoveGuard::for_test(
            vec!["false".into()],
            Duration::from_secs(5),
        ));
        moved(&move_pane(
            &mut app,
            &aldric,
            PaneMoveDestination::NewWorkspace {
                label: None,
                tab_label: None,
            },
        ));
    }

    #[test]
    fn a_pane_that_is_no_reeve_moves_into_a_held_workspace() {
        let (mut app, _, _) = two_reeves();
        let plain = app.state.workspaces[0].test_split(ratatui::layout::Direction::Horizontal);
        app.state.ensure_test_terminals();
        let plain = app.public_pane_id(0, plain).unwrap();
        let destination = to_tab(&app, 1);
        moved(&move_pane(&mut app, &plain, destination));
    }

    #[test]
    fn a_hand_moves_into_a_held_workspace() {
        let mut app = app(&["home", "held"]);
        let (hand_pane, bertil) = (root(&app, 0), root(&app, 1));
        guard(
            &mut app,
            vec![reeve("bertil", &bertil, true, "hall-test")],
            vec![hand("bertil-fix", "bertil", &hand_pane)],
        );
        let destination = to_new_tab(&app, 1);
        moved(&move_pane(&mut app, &hand_pane, destination));
    }

    #[test]
    fn a_reeve_that_is_not_live_counts_for_nothing() {
        for (aldric_live, bertil_live) in [(true, false), (false, true)] {
            let mut app = app(&["home", "held"]);
            let (aldric, bertil) = (root(&app, 0), root(&app, 1));
            guard(
                &mut app,
                vec![
                    reeve("aldric", &aldric, aldric_live, "hall-test"),
                    reeve("bertil", &bertil, bertil_live, "hall-test"),
                ],
                Vec::new(),
            );
            let destination = to_tab(&app, 1);
            moved(&move_pane(&mut app, &aldric, destination));
        }
    }

    #[test]
    fn a_reeve_of_another_hall_session_counts_for_nothing() {
        for (aldric_session, bertil_session) in [("hall-test", "other"), ("other", "hall-test")] {
            let mut app = app(&["home", "held"]);
            let (aldric, bertil) = (root(&app, 0), root(&app, 1));
            guard(
                &mut app,
                vec![
                    reeve("aldric", &aldric, true, aldric_session),
                    reeve("bertil", &bertil, true, bertil_session),
                ],
                Vec::new(),
            );
            let destination = to_tab(&app, 1);
            moved(&move_pane(&mut app, &aldric, destination));
        }
    }

    #[test]
    fn a_herdr_reeve_counts_for_nothing() {
        let mut app = app(&["home", "held"]);
        let (aldric, bertil) = (root(&app, 0), root(&app, 1));
        let mut herdr_reeve = reeve("bertil", &bertil, true, "hall-test");
        herdr_reeve["session"]["backend"] = "herdr".into();
        guard(
            &mut app,
            vec![reeve("aldric", &aldric, true, "hall-test"), herdr_reeve],
            Vec::new(),
        );
        let destination = to_tab(&app, 1);
        moved(&move_pane(&mut app, &aldric, destination));
    }

    #[test]
    fn a_listing_that_does_not_read_lets_the_move_through() {
        let failing: [(Vec<&str>, u64); 5] = [
            (vec!["false"], 5000),
            (vec!["hall-test-no-such-listing-command"], 5000),
            (vec!["printf", "not json"], 5000),
            (vec!["printf", r#"{"version":2,"reeves":[]}"#], 5000),
            (vec!["sleep", "5"], 200),
        ];
        for (command, timeout_ms) in failing {
            let (mut app, aldric, _) = two_reeves();
            app.reeve_move_guard = Some(ReeveMoveGuard::for_test(
                command.iter().map(|arg| (*arg).to_owned()).collect(),
                Duration::from_millis(timeout_ms),
            ));
            let destination = to_tab(&app, 1);
            moved(&move_pane(&mut app, &aldric, destination));
        }
    }

    #[test]
    fn no_listing_command_configured_lets_the_move_through() {
        let (mut app, aldric, _) = two_reeves();
        app.reeve_move_guard = None;
        let destination = to_tab(&app, 1);
        moved(&move_pane(&mut app, &aldric, destination));
    }

    #[test]
    fn the_guard_follows_the_reeve_config() {
        let mut config = crate::config::ReeveConfig::default();
        assert!(ReeveMoveGuard::from_config(&config).is_none());
        config.listing_command = vec!["reeve-listing".into()];
        config.listing_timeout_ms = 750;
        let guard = ReeveMoveGuard::from_config(&config).unwrap();
        assert_eq!(guard.spec.command, vec!["reeve-listing".to_owned()]);
        assert_eq!(guard.spec.timeout, Duration::from_millis(750));
    }

    #[test]
    fn the_guard_is_rebuilt_when_the_config_reloads() {
        let _lock = crate::config::test_config_env_lock().lock().unwrap();
        let dir = std::env::temp_dir().join(format!(
            "hall-reeve-move-guard-reload-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let original_xdg_config_home = std::env::var_os("XDG_CONFIG_HOME");
        let original_xdg_state_home = std::env::var_os("XDG_STATE_HOME");
        std::env::set_var(crate::config::CONFIG_PATH_ENV_VAR, &path);
        // A reload without pane_history clears the session history under the config folder.
        std::env::set_var("XDG_CONFIG_HOME", dir.join("config"));
        // A configured guard keeps its run records under the state folder.
        std::env::set_var("XDG_STATE_HOME", dir.join("state"));

        let mut app = app(&["home", "held"]);
        let (aldric, bertil) = (root(&app, 0), root(&app, 1));
        let aldric_pane = app.state.workspaces[0].tabs[0].root_pane;
        let session = crate::session::active_name()
            .unwrap_or_else(|| crate::session::DEFAULT_SESSION_NAME.to_owned());
        let listing = serde_json::json!({
            "version": 1,
            "reeves": [
                reeve("aldric", &aldric, true, &session),
                reeve("bertil", &bertil, true, &session),
            ],
            "errands": [],
        });
        let with_command = format!(
            "[reeve]\nlisting_command = ['printf', '%s', '{listing}']\nlisting_timeout_ms = 750\n"
        );

        // No command: nothing is guarded.
        std::fs::write(&path, "").unwrap();
        app.reload_config();
        assert!(app.reeve_move_guard.is_none());
        assert_eq!(app.reeve_holding_move_target(0, aldric_pane, 1), None);

        // Reloaded with a command: the guard reads it and refuses.
        std::fs::write(&path, &with_command).unwrap();
        app.reload_config();
        let guard = app.reeve_move_guard.as_ref().expect("guard after reload");
        assert_eq!(guard.spec.timeout, Duration::from_millis(750));
        let destination = to_tab(&app, 1);
        let refusal = refused(&move_pane(&mut app, &aldric, destination));
        assert_eq!(refusal.error.code, "reeve_workspace_held");

        // Reloaded with the command removed: the move goes through.
        std::fs::write(&path, "").unwrap();
        app.reload_config();
        assert!(app.reeve_move_guard.is_none());
        let destination = to_tab(&app, 1);
        moved(&move_pane(&mut app, &aldric, destination));

        std::env::remove_var(crate::config::CONFIG_PATH_ENV_VAR);
        match original_xdg_config_home {
            Some(value) => std::env::set_var("XDG_CONFIG_HOME", value),
            None => std::env::remove_var("XDG_CONFIG_HOME"),
        }
        match original_xdg_state_home {
            Some(value) => std::env::set_var("XDG_STATE_HOME", value),
            None => std::env::remove_var("XDG_STATE_HOME"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

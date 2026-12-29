# Modifications to herdr

Hall is a modified version of herdr v0.9.0 (commit b99002ac99b09e00b4ca692436cb15a6b0d676f1), Apache-2.0; see [NOTICE](NOTICE). Every herdr file hall changes is listed here, kept current with each change. Files hall adds (`crates/`, `scripts/`, hall's own `docs/*.md`, `docs/adr/`, `docs/research/`, `GLOSSARY.md`, `NOTICE`, this file, `tests/hall_separation.rs`, `tests/hall_stop_guard.rs`, `tests/fixtures/hall-endpoint-welcome-1001.json`, `src/client/reeve_listing.rs`, `src/app/reeve_move_guard.rs`, `src/client/shell/reeve_tree.rs`, `src/client/shell/reeve_alerts.rs`, `src/client/shell/tests/reeve_tree.rs`, `src/client/shell/tests/reeve_alerts.rs`, `src/client/changes.rs`, `src/client/shell/changes.rs`, `src/client/shell/changes_render.rs`, `src/client/shell/changes_search.rs` and `src/client/shell/tests/changes.rs`) are hall's own and not listed.

## Repository and build

| File | Change |
|---|---|
| `Cargo.toml` | Package renamed `hall` (binary `hall`), description, `publish = false`; `[workspace]` with `crates/*` beside the root package; `unicode-segmentation` (already in the tree through ratatui) for the Changes view's diff wrap, which measures by grapheme as ratatui draws. |
| `Cargo.lock` | Package renamed; the stand-in's dependencies added; hall's own `unicode-segmentation` dependency, moved from the yanked 1.13.1 to 1.14.0. |
| `.gitignore` | Hall's docs let through herdr's `/docs/*` rule. |
| `.cargo/config.toml` | `RUST_TEST_THREADS=1`: herdr's tests share process-wide state and run upstream under nextest. |
| `build.rs` | External-contributor cargo warning dropped. |
| `README.md` | Replaced by hall's README. |
| `AGENTS.md` | Replaced by hall's; herdr's kept unchanged at `docs/herdr/AGENTS.md` (`CLAUDE.md` still links to `AGENTS.md`). |
| `docs/next/api/herdr-api.schema.json` | Generated schema's protocol number, 1022. |

## Separation (decision 33)

| File | Change |
|---|---|
| `src/config/io.rs` | P1: config and state folders `hall` (release) and `hall-dev` (debug). |
| `src/api/mod.rs` | P3: inbound `HALL_SOCKET_PATH`; `PANE_SOCKET_PATH_ENV_VAR` keeps `HERDR_SOCKET_PATH` for what hall sets into panes. |
| `src/server/socket_paths.rs` | P3: inbound `HALL_CLIENT_SOCKET_PATH`. |
| `src/session.rs` | P3: inbound `HALL_SESSION`; one test's expected guidance text. |
| `src/config.rs` | P3: inbound `HALL_CONFIG_PATH`. |
| `src/main.rs` | P3: the nested guard reads `HALL_ENV` (panes still get `HERDR_ENV`); P4: `hall update` refused, default config text; P5: `--remote` refused; P6: default worktree folder text; `--version` and the help header say hall. |
| `src/integration/env.rs` | P3: panes get `HERDR_SOCKET_PATH` through the outbound constant. |
| `src/app/custom_commands.rs` | P3: custom commands get `HERDR_SOCKET_PATH` through the outbound constant; a test's scratch file is `hall-`. |
| `src/app/api/plugins/panes.rs` | P3: plugin panes get `HERDR_SOCKET_PATH` through the outbound constant. |
| `src/app/api/plugins/runtime.rs` | P3: plugin commands get `HERDR_SOCKET_PATH` through the outbound constant. |
| `src/cli/plugin.rs` | P3: plugin builds scrub both the inbound `HALL_*` and the outbound names. |
| `src/server/autodetect.rs` | P3: the client socket name is the inbound constant. |
| `src/app/mod.rs` | P4: `auto_updates_enabled` is always false. |
| `src/config/model.rs` | P4: `version_check` and `manifest_check` default false; P6: worktree folder `~/.hall/worktrees` (`~/.hall-dev/worktrees` in a debug build); tests to match. |
| `src/update.rs` | P4: `self_update` and the background check refused before any fetch. |
| `src/detect/manifest_update.rs` | P4: agent manifests are never fetched from herdr.dev (only `file://` catalogs, which herdr's tests use). |
| `src/cli/server.rs` | P4: `hall server update-agent-manifests` refused. |
| `src/remote/attach.rs` | P5: herdr's release download and manifest fetch refused; a captured status in a test carries generation 1001. |
| `src/pane_graphics_files.rs` | P6: pane-graphics folder `hall-pane-graphics-<uid>`; a test's scratch folder is `hall-`. |
| `src/server/clipboard_image.rs` | Clipboard image staging folder `hall-clipboard-images-<uid>`, so hall never prunes the live herdr's. |
| `src/cli/integration.rs` | P7: `hall integration install` and `uninstall` refused. |
| `src/integration/mod.rs` | P7: `HALL_REFUSES_INSTALL`. |
| `src/app/api/integrations.rs` | P7: the API's integration install and uninstall refused. |
| `src/protocol/wire.rs` | P8: protocol number 1022. |
| `src/protocol/endpoint.rs` | Endpoint protocol generation 1001, so the client handshake refuses herdr's client and herdr's server refuses hall's; the frozen generation-one fixture test checks the fixture's own 1. |
| `src/cli/spec.rs` | Clap command name `hall`, its about line and subcommand usage lines; tests to match. |
| `src/cli/completion.rs` | Completion scripts are generated for `hall`. |

## Tests

| File | Change |
|---|---|
| `src/platform/unix_common.rs` | Under `cfg(test)`, CLI output leaves SIGPIPE ignored, so one test's print cannot kill the shared unit-test process. |
| `src/app/tab_bar_status.rs` | A test's scratch files are `hall-`. |
| `tests/support/mod.rs` | Protocol 1022, endpoint generation 1001; reads `HALL_SOCKET_PATH`. |
| `tests/server_headless.rs` | As below; a test that a hall server rejects herdr's endpoint generation 1. |
| `tests/api_ping.rs`, `tests/auto_detect.rs`, `tests/broken_pipe.rs`, `tests/client_mode.rs`, `tests/cross_area.rs`, `tests/detach_reattach.rs`, `tests/multi_client.rs`, `tests/cli/agents.rs`, `tests/cli/harness.rs`, `tests/cli/plugins.rs`, `tests/cli/sessions.rs`, `tests/cli/surface.rs` | Binary `hall`, inbound `HALL_*` names, `hall-dev` folders (`hall` in a release build), protocol 1022. |
| `tests/live_handoff.rs` | As above; two tests ignored on macOS, where they fail by platform behaviour (SO_RCVTIMEO after the peer closes; another process's environment of `/bin/sleep`). |
| `tests/machine_setup.rs` | As above; the explicit `--remote` handoff test now checks that `--remote` is refused. |

## Step 1 repair (decision 44)

| File | Change |
|---|---|
| `src/session.rs` | 44a: restart and attach guidance names `hall` (`hall server stop`, `hall session stop <name>`, `hall session attach <name>`, `hall`), the socket-override form included; usage lines; tests to match. |
| `src/main.rs` | 44a: help usage and common commands, usage errors and the nested-guard message name `hall`; the default config's header and worktree folder come from `app_dir_name()` (`hall` or `hall-dev`); 44b: a test that `HALL_ENV` refuses and `HERDR_ENV` alone does not; a default-config test. |
| `src/config.rs` | `app_dir_name()` no longer test-only, for the default config text. |
| `src/config/model.rs` | The worktree-folder test asserts `app_dir_name()`'s folder, so it passes in a release build. |
| `src/cli.rs`, `src/cli/agent.rs`, `src/cli/api.rs`, `src/cli/completion.rs`, `src/cli/integration.rs`, `src/cli/machine.rs`, `src/cli/notification.rs`, `src/cli/server.rs`, `src/cli/server_not_running.rs`, `src/cli/spec.rs`, `src/cli/status.rs`, `src/cli/tab.rs`, `src/cli/workspace.rs`, `src/cli/worktree.rs` | 44a: usage, help and guidance text names `hall` commands, the server-not-running guidance's socket-override form included; tests to match (in `tests/cli/sessions.rs` too). |
| `src/cli/pane.rs` | 44a as above; 44b: the default pane target reads `HALL_PANE_ID` only, never `HERDR_PANE_ID`; a test. |
| `src/cli/plugin.rs` | 44a as above; 44b: plugin builds also scrub `HALL_PANE_ID`, `HALL_TAB_ID` and `HALL_WORKSPACE_ID`. |
| `src/pane.rs` | 44b: panes get `HALL_ENV=1`, `HALL_PANE_ID`, `HALL_TAB_ID` and `HALL_WORKSPACE_ID` beside herdr's names; tests. |
| `src/integration/env.rs`, `src/integration/mod.rs` | 44b: the `HALL_*` pane id names. |
| `src/app/api/plugins/runtime.rs`, `src/app/api/plugins/panes.rs` | 44b: plugin commands and plugin panes get the `HALL_*` names beside herdr's; `HALL_ENV` is protected in plugin panes. |
| `src/integration/registry.rs` | 44a: the integration update notice names `hall integration install`. |
| `src/config/io.rs`, `src/app/mod.rs`, `src/app/actions.rs`, `src/app/state.rs`, `src/server/autodetect.rs`, `src/server/client_shell.rs`, `src/server/headless/bootstrap.rs`, `src/server/socket_paths.rs`, `src/client/errors.rs`, `src/protocol/wire.rs`, `src/remote.rs`, `src/remote/saved.rs`, `src/remote/attach.rs`, `src/update.rs`, `src/ui/release_notes.rs` | 44a: toasts, errors and guidance that give a command name `hall` (`hall config check`, `hall update`, `hall server`, `hall --remote`); tests to match. |
| `src/protocol/endpoint.rs` | 44d: a test of hall's own frozen welcome at generation 1001, beside herdr's generation-one fixture. |
| `src/client/shell/tests/startup_overlays.rs` | A test that the onboarding write ignores `HERDR_CONFIG_PATH` and follows `HALL_CONFIG_PATH`; command text as 44a. |
| `src/client/shell/tests/mod.rs`, `src/client/tests/mod.rs`, `src/server/headless/tests/mod.rs`, `src/server/headless/tests/pane_graphics.rs`, `tests/cli/workspace.rs` | Expected command text as 44a. |
| `skills/herdr/SKILL.md` | 44a and 44b: the skill `hall --skill` prints gives `hall` commands and the `HALL_*` pane names. |
| `tests/support/mod.rs` | Server cleanup works on macOS (process list, argv and environment from `proc_listallpids` and `KERN_PROCARGS2`, as `/proc` gives them on Linux) and matches the `hall` binary, so no test server or `server --handoff-import` outlives a test or writes back into a removed `/tmp/hlh-*` folder; tests. |

## Step 1 second repair (decision 45)

| File | Change |
|---|---|
| `src/api/status.rs`, `src/api/mod.rs` | `HALL_NUMBER_FLOOR` (1000) and `RuntimeStatus::is_hall_server`: a server is hall's only when its protocol and endpoint generation are both at or above the floor; a test. |
| `src/session.rs` | `ensure_hall_server_at` pings first and refuses a server that is not hall's; `hall server stop` and `hall session stop` call it before `server.stop`; `not_hall_server_message`, which gives no stop command; stop tests answer ping as a hall server. |
| `src/cli/server.rs` | `hall server live-handoff` refuses a server that is not hall's before sending the handoff. |
| `src/cli.rs`, `src/cli/protocol_guard.rs` | A CLI request to a server that is not hall's prints `not_hall_server` instead of restart guidance; the agent help footer drops herdr.dev's agent guide and llms.txt. |
| `src/server/autodetect.rs` | The client launch says a server that is not hall's, or whose status is unavailable, is not one hall will attach to, stop or hand off, with no stop command; tests. |
| `src/update.rs` | The (refused) update flow's stop and handoff also refuse a server that is not hall's. |
| `tests/cli/surface.rs` | The help test asserts no herdr.dev link. |

## Step 2 (decision 46)

| File | Change |
|---|---|
| `src/cli/status.rs` | `hall status` says `hall_server: no` and why for a server that is not hall's (`hall_server` in the JSON), and gives `restart_needed` and `server_binary_stale` no value for it instead of restart guidance; tests. It bounds its status request (2 seconds) and says of a listener that does not answer it what the client launch says, instead of hanging; `tests/hall_stop_guard.rs` tests it. |
| `src/server/autodetect.rs` | The client launch says hall cannot confirm a server is hall's when the server does not answer its status check (a silent listener, `WouldBlock` on macOS), instead of the raw error; a test. That message is `unanswered_status_message`, and `STATUS_REQUEST_TIMEOUT` is crate-visible, both shared with `hall status` and every CLI request's protocol ping. |
| `src/api/client.rs` | `ApiClient::status_with_timeout`: `status` with its wait bounded; `status` and it share the ping request and the reply's reading. Once every caller bounds its ping, `status` and `request`, which nothing else used, are removed. |
| `src/cli.rs` | Every CLI request's protocol ping (`ensure_server_protocol_compatible`) is bounded as `hall status`'s is, and a listener that does not answer it gets the same message, instead of hanging; the request itself stays unbounded (`agent wait`). `tests/hall_stop_guard.rs` tests `pane list` and `workspace list`. |
| `src/main.rs` | `main` runs the old body as `run` and prints an error of kind `Other` as its message (`Error: <message>`), not as Rust's `Debug` of the `io::Error`; exit status 1 as before. |

## Step 3: reeve tree (decisions 49 to 60)

| File | Change |
|---|---|
| `src/config/model.rs` | `[reeve]` section (`ReeveConfig`): `listing_command`, `listing_interval_ms` and `listing_timeout_ms`. |
| `src/config.rs` | Exports `ReeveConfig`. |
| `src/config/io.rs` | `reeve` is a known section and reloads live like the others: on reload the client restarts the listing reader with the new command, or stops it and goes back to herdr's sidebar when the command is removed. |
| `src/client/mod.rs` | The `reeve_listing` module; the client loop keeps the listing reader in step with the shell's config (started, restarted on a changed `[reeve]`, stopped when the command goes, and dropped with the loop, which kills and reaps a running listing command on detach), and redraws on each changed read of the current reader. |
| `src/client/events.rs` | `ClientLoopEvent::ReeveListing`, tagged with the reader's generation. |
| `src/client/shell.rs` | The `reeve_tree` module. |
| `src/client/shell/state.rs` | `ClientShellConfig::reeve_tree_session` and `reeve_listing`; `ClientShellLayout::key_help`, kept only while the tree is drawn (one machine); `ShellHitMap::reeve_tabs`; the shell keeps the last good listing, why the latest read failed, and the tree item a navigate walk has selected. |
| `src/client/shell/config.rs` | `from_config` and `apply_live_config` turn the reeve tree on for the client's session when a listing command is configured, off when none is; a reload with a changed command forgets the old command's reads, and a changed interval or timeout keeps them; `layout` keeps the bottom row for the key help line while the tree is shown. |
| `src/client/shell/render.rs` | `ShellRenderState` carries the tree and its selection. |
| `src/client/shell/sidebar.rs` | Herdr's spaces section moved, unchanged, into `render_spaces_section`; the reeve tree is drawn in its place when it is on. |
| `src/client/shell/composition.rs` | The tree is built for each frame; the key help line is drawn. |
| `src/client/shell/input.rs` | In navigate mode ↑ and ↓ walk the tree, enter picks its item and the digits follow the tree's order when the tree is on. |
| `src/client/shell/overlay_input.rs` | `workspace_action_id`: in the tree walk, a hand's row, a tab's row or a pane-less reeve's row names no workspace, so workspace actions do nothing there. |
| `src/client/shell/mouse.rs` | A click on a tab row of the reeve tree focuses that tab. |
| `src/client/shell/actions.rs` | Opening navigate mode starts the tree walk at the focused item. |
| `src/client/shell/tests/mod.rs` | The `reeve_tree` tests. |
| `README.md` | Status line for step 3. |
| `docs/next/website/src/data/config-reference.json` | The `[reeve]` keys, so `scripts/config_reference_check.py` stays in sync. |

## Step 4: alerts (decisions 61 to 65)

| File | Change |
|---|---|
| `src/detect/manifests/claude.toml` | Rule `numbered_choice_overlay` (blocked, priority 845): numbered choices with the cursor on one and no composer, a consent whose footer no other rule knows (Claude in Chrome's `2. Deny (esc)`), with one choice that answers a consent (yes, no, allow, deny, ...) so Claude's own numbered menus stay idle; manifest version `2026.10.14.2`. |
| `src/detect/manifest/tests.rs` | The Chrome consent reads blocked by that rule; a numbered list or the quoted consent above a visible composer stays idle; Claude's rewind menu stays idle. |
| `src/config/model.rs` | `[reeve] alert_focused_reply`, default true. |
| `src/client/shell.rs` | The `reeve_alerts` module. |
| `src/client/shell/state.rs` | `ClientShellConfig::reeve_alert_focused_reply`; the shell keeps the alerts standing on the reeve tree. |
| `src/client/shell/config.rs` | `apply_reeve_config` takes `alert_focused_reply`, at startup and on reload. |
| `src/client/shell/notification_policy.rs` | For a pane the listing names: herdr's done for a hand's pane is dropped, toast and all; with `alert_focused_reply` a reeve's done is current while its pane reads idle and its sound is not skipped for the focused active tab; every alert that passes raises the reeve tree's highlight, apart from the sound; a dialog on such a pane waits for the snapshot to read it blocked whatever the toast delay. |
| `src/client/shell/composition.rs` | Alerts whose trigger has cleared, or whose pane the focus moved onto, are cleared before each frame. |
| `src/client/shell/mouse.rs` | A click on an agent row (the reeve tree's reeve and hand rows among them) clears that pane's alert. |
| `src/client/shell/input.rs` | When the hall window gets focus back, a reeve's reply highlight on the pane in view clears, as herdr counts it seen. |
| `src/client/mod.rs` | A read of the listing gives the sound for hands newly stuck or asking, played through the shell's notification effects. |
| `src/client/notifications.rs` | Every sound the shell asks for is logged at info (`sound.play`, played or muted). |
| `src/client/shell/tests/mod.rs` | The `reeve_alerts` tests. |
| `README.md` | Status line for step 4. |
| `docs/next/website/src/data/config-reference.json` | `reeve.alert_focused_reply`. |

## Step 5: bridge to reeve (decisions 66 to 68)

| File | Change |
|---|---|
| `src/integration/env.rs`, `src/integration/mod.rs` | `HALL_SOCKET_PATH` (this hall's socket), `HALL_BIN_PATH` (the running binary) and `REEVE_BACKEND=hall`, set into every pane after its launch's own env; herdr's outbound names kept; the names' constants exported for the plugin build scrub. |
| `src/pane.rs` | Test: a pane gets those three over any `--env` extra, and keeps `HERDR_SOCKET_PATH` and `HERDR_BIN_PATH`. |
| `src/app/api/plugins/runtime.rs` | Plugin commands get the same three names. |
| `src/app/api/plugins/panes.rs` | Plugin panes get the same three names, protected from the plugin's own env. |
| `src/app/api/plugins/mod.rs` | Tests: a plugin pane's env cannot override the three names; a plugin command gets them. |
| `src/client/shell/notification_policy.rs` | Every herdr request this client rings for is remembered while its pane reads blocked, the listing naming the pane or not, so a hand's later `waiting` on that dialog does not ring it again (window B); `COMPLETION_EVIDENCE_GRACE` shared with the alerts. |
| `src/config/model.rs` | The `[reeve] listing_command` comment names `docs/listing.md`, the settled listing doc. |
| `src/app/custom_commands.rs` | Shell custom commands and tab bar status commands (`custom_command_env`) get the same three names; test. |
| `src/cli/plugin.rs` | Plugin builds also scrub `HALL_BIN_PATH` and `REEVE_BACKEND`; test. |
| `src/logging.rs` | Default log filter `hall=warn` (herdr's `herdr=info` matches no target in the `hall` crate), so hall's warns (a dropped listing entry) are written by default and no info line is; tests. |
| `README.md` | Status line for step 5, hall's side. |

## Hand panes not restored (the liege's choice A, 2026-10-14)

| File | Change |
|---|---|
| `src/terminal/state.rs` | `TerminalState::no_agent_resume`, the `--no-agent-resume` mark. |
| `src/persist/snapshot.rs` | `PaneSnapshot::no_agent_resume`, saved only when set and read as false from older files; tests of the round trip and of an older file. |
| `src/persist/restore.rs` | `drop_no_resume_panes`: before a cold restore, marked panes are dropped from the snapshot (and its pane history), then tabs and workspaces left empty; the active tab, active and selected workspace move to the nearest one kept, and the dropped tab and workspace ids stay reserved. Restored terminals keep the mark (a live handoff, which keeps every pane). Tests: the pruning, an unmarked session left alone, and a restore that drops the hands and still resumes the reeve's claude. |
| `src/persist.rs` | Exports `drop_no_resume_panes`. |
| `src/workspace.rs` | `reserve_public_workspace_ids`, which `reserve_workspace_ids` now calls, for the ids of dropped workspaces. |
| `src/app/mod.rs` | The cold restore calls `drop_no_resume_panes` first; the live handoff does not. |
| `src/app/creation.rs` | `mark_root_pane_no_agent_resume`; `PaneInfo::agent_resume` from the mark. |
| `src/app/api/tabs.rs`, `src/app/api/workspaces.rs`, `src/app/api/worktrees.rs` | `tab.create`, `workspace.create` and `worktree.open` mark the root pane they create when asked: for `worktree.open`, that of each workspace it opens (the worktree's, and the repo parent's when it opens that too), never one it finds already open; tests; test params gain the field. |
| `src/api/schema.rs`, `src/api/schema/tabs.rs`, `src/api/schema/workspaces.rs`, `src/api/schema/worktrees.rs`, `src/api/schema/panes.rs` | `no_agent_resume` on the three create params, left out when false; `PaneInfo::agent_resume`, shown only when false. |
| `src/api/schema/tests.rs`, `src/api/server.rs`, `src/api/subscriptions.rs`, `src/client/shell/tests/mod.rs`, `src/server/headless/tests/mod.rs` | Test values gain the new fields. |
| `src/client/shell/actions.rs`, `src/client/shell/context_menu.rs`, `src/client/shell/overlay_input.rs`, `src/client/shell/worktrees.rs` | The client's own creates send `no_agent_resume: false`. |
| `src/cli/tab.rs`, `src/cli/workspace.rs`, `src/cli/worktree.rs` | `--no-agent-resume` on `tab create`, `workspace create` and `worktree open`; each parse split out (`parse_*_args`, as `src/cli/pane.rs` has them) and tested; usage lines. |
| `src/cli/spec.rs` | The flag in the three commands' help and completions. |
| `docs/next/api/herdr-api.schema.json` | Regenerated with the new fields. |
| `docs/next/website/src/content/docs/cli-reference.mdx` | The flag on the three commands, and what a restore does with a marked pane. |
| `tests/fixtures/endpoint-method-shapes-v1.json` | New digests for `tab.create`, `workspace.create` and `worktree.open`: the added `no_agent_resume` is optional, defaults to false and is left off the wire when false (the client never sets it), so an older client or server reads the same requests. |

## Agent row like the liege's herdr (2026-10-15)

| File | Change |
|---|---|
| `src/ui/sidebar/tokens.rs` | In an agent row, a built-in value that repeats in the row (ignoring case and surrounding space) shows once, so a reeve's workspace and tab of the same name read `Bran`, not `Bran · Bran`: the first repeat with an inline style stays, and a styled token, a custom `$name` token or the machine is never dropped. An unnamed tab shows the workspace's name when the rows show no `workspace`: a workspace's lone tab as `hall`, one of several, labelled by its number, as `hall 1`. `terminal_title_stripped` is left out while the pane has no title, as in herdr; tests. |
| `src/config/sidebar.rs` | The default agent rows are the liege's herdr config with `machine` before the tab, which shows only while more than one machine is connected or still shows cached agents (reconnecting or needing attention), `[["state_icon", "machine", { token = "tab", bold = true, dim = false }], ["terminal_title_stripped"]]`, instead of herdr's `[["state_icon", "machine", "workspace", "tab"], ["agent"]]`; test to match. |
| `src/main.rs` | The default config text's agent rows. |
| `src/client/shell/tests/agents_worktrees_notifications.rs` | A reeve's agent row renders as `○ Bran` over its title and alone with no title, a lone unnamed tab as its workspace, one of several unnamed tabs as its workspace and number, and a hand's row as `○ artificer-agent-row` over its title, the name bold and not dimmed. |
| `src/server/headless/tests/mod.rs` | The test of a title change that needs no sidebar render sets agent rows that show no title, now that the default rows do. |
| `src/client/shell/agent_sidebar.rs` | Tells the agent row tokens whether the tab is unnamed, so a numbered tab can show the workspace's name. |
| `src/client/shell/tests/endpoints.rs` | With two machines connected, the default agent rows name each row's machine, also a machine named like its tab; with a second machine saved but connecting or disabled, they name none, and a reconnecting machine's cached rows keep its name. |
| `src/client/shell/endpoint_agents.rs` | The agent rows of the machines' list name the machine only while more than one machine is connected or still shows cached agents (reconnecting or needing attention), so such a machine keeps its name. |
| `docs/next/website/src/content/docs/configuration.mdx`, `docs/next/website/src/content/docs/agents.mdx` | The new default rows, the unnamed tab's fallback, the missing title, the repeated value, and the `machine` token shown only while more than one machine is connected or still shows cached agents (reconnecting or needing attention). |
| `docs/next/website/src/data/config-reference.json` | The default of `ui.sidebar.agents.rows`. |
| `docs/next/website/src/content/docs/connecting-machines.mdx` | The `machine` token shows while more than one machine is connected or still shows cached agents (reconnecting or needing attention). |

## The walk's selection on a hand whose pane closes (2026-10-28)

| File | Change |
|---|---|
| `src/client/shell/state.rs` | Taking a snapshot passes the reeve tree walk's selection on when the snapshot takes its row away, as a listing read does: a working hand whose pane closes changes no read, so the selection moves to its reeve's row here. Only while the walk is on, so a selection left from a walk ended by esc costs a snapshot no tree builds. |

## Every way into the walk starts it at the focus (2026-10-28)

| File | Change |
|---|---|
| `src/client/shell/overlay_input.rs` | Esc on the close confirm, and dismissing the release notes with nothing focused, start the reeve tree walk at the focus as they enter navigate mode, so a key left from an earlier walk, whose row may be gone, never becomes the selection. |
| `src/client/shell/mobile.rs` | Opening navigate mode from the mobile switch starts the reeve tree walk at the focus too. |
| `src/client/shell/state.rs` | Resuming the mobile switcher into navigate mode starts the reeve tree walk at the focus too. |

## Quick switch (2026-12-26)

| File | Change |
|---|---|
| `src/config/model.rs` | `keys.quick_switch`, default `prefix+a`. |
| `src/config/keybinds.rs` | `quick_switch` in the resolved keybinds; a test of its default. |
| `src/input/keybindings.rs` | The `QuickSwitch` action, resolved from `keys.quick_switch`. |
| `src/input/keybind_help.rs` | The keybind help lists quick switch. |
| `src/main.rs` | The default config text lists `quick_switch`. |
| `src/client/shell/actions.rs` | `QuickSwitch` opens the quick switch. |
| `src/client/shell/state.rs` | The navigator overlay knows it was opened by quick switch, the row it opened on, and when the prefix has just arrived; a navigator row knows whether it matches the search itself or is only a header kept for its children. |
| `src/client/shell/overlay_input.rs` | Quick switch opens the goto navigator already searching, with the previously focused pane highlighted, or the focused pane when there is none or it is gone. In the navigator, quick switch's key (the prefix and then its key, or a direct binding) opens the highlighted row, so pressing it twice jumps to the last pane and back. The prefix waits for the next key only when quick switch is bound after the prefix and the prefix is not itself a key the navigator reads (`ctrl+p`, `ctrl+n`, `ctrl+u`, `ctrl+d`, a typed key, Enter, Esc, an arrow, Backspace, Home, End); any other next key goes on to the navigator as before. Esc closes a quick switch at once, even while searching. An edit that empties a quick switch's search highlights the row it opened on again. In goto and quick switch alike, opening a reeve's workspace row shows the reeve's own pane, as the reeve tree's enter does (decision 53); a workspace with no reeve is focused as before. |
| `src/client/shell/aggregate_navigation.rs` | While a search is typed, in goto and quick switch alike, the highlight starts on the first row that matches itself, so Enter opens the tab or pane typed, not the workspace header kept above it; typing a workspace's own name still highlights the workspace. |
| `src/client/shell/tests/mod.rs`, `src/client/shell/tests/popup_focus_projection.rs` | The `quick_switch` test module; the navigator's new fields. |
| `docs/next/website/src/data/config-reference.json` | `keys.quick_switch`. |
| `docs/next/website/src/content/docs/keyboard.mdx` | Quick switch, and how to send it from Cmd+Shift+A in Ghostty, with the bytes for a changed prefix or key; pressing it again needs a prefix the picker does not read. |

## Quick switch on Cmd+Shift+A and Ctrl+Shift+A (2026-12-26)

| File | Change |
|---|---|
| `src/config/model.rs` | `keys.quick_switch` defaults to `["prefix+a", "cmd+shift+a", "ctrl+shift+a"]`. |
| `src/config/keybinds.rs` | The default test lists the three keys. |
| `src/client/shell/input.rs` | In navigate mode (the reeve tree), a direct `quick_switch` key opens the quick switch, as it does from a pane. |
| `src/main.rs` | The default config text lists the three keys and what the direct ones need. |
| `docs/next/website/src/data/config-reference.json` | `keys.quick_switch`'s new default. |
| `docs/next/website/src/content/docs/keyboard.mdx` | Quick switch on `cmd+shift+a` and `ctrl+shift+a` in hall itself, which terminals send them (the kitty keyboard protocol) and which do not, Ghostty on Linux's own `ctrl+shift+a`; the Ghostty `text:` recipe is gone. |

## Quick switch keys, review mends (2026-12-26)

| File | Change |
|---|---|
| `src/config/keybinds.rs` | A key label puts cmd/super before shift, so `cmd+shift+a` reads as the config and docs write it; a test of the order. |
| `src/input/keybind_help.rs` | The help's quick switch row merges direct keys that differ only in their first modifier, `prefix+a / cmd|ctrl+shift+a`; a test. |
| `src/client/shell/overlays.rs` | The help's key column grows to its widest key only up to 28 columns, so one long key widens its own row, not every row. |
| `src/main.rs` | The default config text says kitty holds `ctrl+shift+a` until `map kitty_mod+a`, and iTerm2's Edit menu may take `cmd+shift+a`. |
| `docs/next/website/src/content/docs/keyboard.mdx` | Which terminals bind the keys themselves: Ghostty on Linux, kitty's `kitty_mod+a` sequences, iTerm2's Select Output of Last Command, and the macOS Service on `cmd+shift+a` while text is selected. |

## Quick switch keys, help filter mend (2026-12-26)

| File | Change |
|---|---|
| `src/input/keybind_help.rs` | The help filter also searches each merged key written out in full, so `cmd+shift+a` and `ctrl+shift+a` find the `cmd|ctrl+shift+a` row; a test. |

## Changes view (2026-12-27)

The full-screen overlay below was replaced the same day by the Changes panel (next section); the rows here say what the view added, and the panel's rows what it is now.

| File | Change |
|---|---|
| `src/config/model.rs` | `keys.changes`, default `prefix+d`. |
| `src/config/keybinds.rs` | `changes` in the resolved keybinds; a test of its default. |
| `src/input/keybindings.rs` | The `Changes` action, resolved from `keys.changes`. |
| `src/input/keybind_help.rs` | The keybind help lists the Changes view. |
| `src/main.rs` | The default config text lists `changes`. |
| `src/client/mod.rs` | The `changes` module; the loop takes the Changes view's scan and diff results, read off the UI thread, and asks for the diff the scan selects; a diff says whether it is an errand copy's uncommitted edit. |
| `src/client/events.rs` | The `ChangesScanned` and `ChangesDiff` loop events; `ChangesDiff` says whether its file is an errand copy's uncommitted edit, since an errand's set can list one path in its commits and in its copy. |
| `src/client/shell_runtime.rs` | The `ChangesScan` and `ChangesDiff` shell actions run git on a thread of their own. |
| `src/client/shell.rs` | The `changes` module. |
| `src/client/shell/state.rs` | The `Changes` overlay and its kind; the two shell actions; the `ChangesPanes` request kind, the server's pane list the view takes its folders from (a snapshot can hold a working directory from before a `cd`); the view's columns, rows and diff scroll in the hit map, and the row its diff was drawn from. |
| `src/client/shell/actions.rs` | `Changes` opens the view; the server's pane list it asks for goes back to it. |
| `src/client/shell/global_menu.rs` | The menu lists "changes", before "detach". |
| `src/client/shell/worktrees.rs` | The worktree result match covers the Changes view's pane list request. |
| `src/client/shell/tests/chrome_context.rs` | The global menu test picks "detach" one row lower, below "changes". |
| `src/client/shell/overlays.rs` | The Changes view is drawn by `changes_render`, and its geometry returned with the overlay; its diff layout type is passed up to the view's state, which keeps it between frames. |
| `src/client/shell/render.rs` | Passes the Changes view's diff layout type on to the shell, where the view's state keeps it. |
| `src/client/shell/composition.rs` | The view's geometry goes to the hit map, and its diff scroll is set to the row the diff was drawn from: kept within the diff, at the same text after a resize, and left alone while the diff column is not drawn. |
| `src/client/shell/mouse.rs` | The mouse goes to the Changes view while it is open: the wheel scrolls the column under it, a click selects a set or a file. |
| `src/client/shell/input_source.rs` | The Changes view asks for ASCII input, as the help does, for its letter keys. |
| `src/client/shell/tests/mod.rs` | The `changes` test module. |
| `src/server/client_commands.rs` | The client's lane takes `pane.list` (read only), so the Changes view reads each pane's working directory as it is now; a client facing an older server uses its snapshot. |
| `tests/fixtures/endpoint-method-shapes-v1.json` | The shape digest of `pane.list`, newly advertised on the client's lane; every existing method's shape is unchanged. |
| `docs/next/website/src/data/config-reference.json` | `keys.changes`. |
| `docs/next/website/src/content/docs/keyboard.mdx` | The Changes view: what it lists (an errand's uncommitted edits under its commits, untracked symlinks, repositories and directories), its keys, its narrow layouts, long lines wrapped at spaces; a landed errand shows only its worktree's uncommitted edits. |

## Changes panel (2026-12-27)

The Changes view becomes a panel on the right edge, full height beside the panes, as a code editor's source control bar; the full-screen overlay is gone.

| File | Change |
|---|---|
| `src/config/model.rs` | `keys.changes` defaults to `ctrl+shift+g` and `prefix+d`; `[ui] changes_width`, default 40. |
| `src/config/keybinds.rs` | The test of `keys.changes`' default covers both keys. |
| `src/main.rs` | The default config text gives both keys and `changes_width`. |
| `src/client/mod.rs` | A panel shown at start scans once the reeve listing arrives. |
| `src/client/shell/state.rs` | The panel's state on the shell; its rectangle in the layout; its geometry, file rows and preview scroll in the hit map; the input context carries its focus; the `Changes` overlay and its kind are gone. |
| `src/client/shell/config.rs` | `changes_width`; the layout gives the panel the right edge, narrowed to leave the panes 40 columns and left out below 24; the preference of whether it shows is saved and read back. |
| `src/client/shell/preferences.rs` | `changes_visible`, whether the panel shows, kept per local endpoint as the sidebar's collapse is. |
| `src/client/shell/actions.rs` | `Changes` shows the panel and gives it the keys, or hides it when it has them. |
| `src/client/shell/input.rs` | While the panel has the keys, they go to it (all but the prefix), and text and pastes do not reach a pane; a prefix command other than the changes key gives the panes the keys back first; the direct changes key works from navigate mode; a panel shown at start scans at the first input; no clipboard image goes to a pane under the preview. |
| `src/client/shell/composition.rs` | Draws the panel, and its preview over the panes while it has the keys, with no pane cursor; its geometry goes to the hit map; where it no longer fits, the panes have the keys again. |
| `src/client/shell/mouse.rs` | The mouse goes to the panel and its preview first: a click on a file selects it and gives the panel the keys, a click on the preview gives it the keys, a click elsewhere gives them back; a drag or a release goes to the panel only when its press did, so a selection or a pane's own drag released over the panel ends as before. |
| `src/client/shell/graphics.rs` | Pane images are hidden under the preview. |
| `src/client/shell/input_source.rs` | The panel asks for ASCII input while it has the keys. |
| `src/client/shell/overlays.rs` | Passes the panel's drawing on; no overlay for the Changes view. |
| `src/client/shell/render.rs` | Passes the panel's drawing on to the composition. |
| `src/input/keybind_help.rs` | The help names the Changes panel. |
| `docs/next/website/src/data/config-reference.json` | `keys.changes`' new default; `ui.changes_width`. |
| `docs/next/website/src/content/docs/keyboard.mdx` | The Changes panel: its keys, focus, preview and width; what a click on the panel, the preview or elsewhere does, and that a drag released over the panel is the panel's only when it began there. |

## Changes panel search (2026-12-27)

`/` in the Changes panel searches the files' paths and changed lines; the index and the search are hall's own files (`src/client/changes.rs`, `src/client/shell/changes_search.rs`).

| File | Change |
|---|---|
| `Cargo.toml` | `memchr` (already in the tree) for the search over the changed lines. |
| `Cargo.lock` | Hall's own `memchr` dependency. |
| `src/client/mod.rs` | The loop takes the search's index (each set's files, read off the UI thread) and its results run off the UI thread, starts the index for an open search once a scan is in, and hands a search too big for a key to the one shared search thread, whose latest-only slot keeps only the newest search waiting. |
| `src/client/events.rs` | The `ChangesIndexed` and `ChangesSearched` loop events. |
| `src/client/shell_runtime.rs` | The `ChangesIndex` and `ChangesSearch` shell actions go to one shared index thread and one shared search thread, each with a latest-only slot: a newer read or search takes the place of one still waiting, and the one running, overtaken, stops. |
| `src/client/shell.rs` | The `changes_search` module. |
| `src/client/shell/state.rs` | The `ChangesIndex` and `ChangesSearch` shell actions. |
| `src/client/shell/input.rs` | Text and pastes go to the panel's query line while it has the keys. |
| `src/client/shell/composition.rs` | The query line's cursor while it has the keys; the preview's scroll to a match, once done, is cleared. |
| `src/input/keybind_help.rs` | The help lists the panel's `/` and its preview's `n`/`N`. |
| `docs/next/website/src/content/docs/keyboard.mdx` | The panel's search: what it matches, its keys, the hit counts, `n`/`N`, and that it reads git once and then searches in memory. |

## Changes preview bleed-through (2026-12-27)

A pane that changed while the Changes preview had the keys wrote its cells and its cursor over the preview.

| File | Change |
|---|---|
| `src/client/shell/surface_patch.rs` | A pane patch takes the full compose while the Changes panel has the keys, as under an overlay, so the preview stays drawn over the panes. |
| `src/client/shell/tests/popup_focus_projection.rs` | Tests that a pane patch under the focused preview recomposes and leaves no pane text or cursor over it. |

## Changes search repairs (2026-12-27)

The search's review findings: content not read under a prefix config, the selection moved by a scan, files after a part's cut never searched, searches that could not be stopped, an empty list on a first key, and a set's unfiltered count.

| File | Change |
|---|---|
| `docs/next/website/src/content/docs/keyboard.mdx` | The panel's search: names show while a big search runs, a set's kept count, the word on files whose content is not searched, and a scan keeping the selected file. |

## Changes search second repairs (2026-12-27)

The second review's findings: files whose diff was cut counted as searched, a git process for each file after a part's cut, reads not stopped on a hide or a scan, a test that did not check the single search thread, the 32 MB wording, and memory with no total across sets.

| File | Change |
|---|---|
| `docs/next/website/src/content/docs/keyboard.mdx` | The panel's search: a part keeps at most 32 MB of changed lines and every set together 128 MB; the word on files searched in part, up to their diff's cut; the files after a cut read in one more `git diff`; a hide or `r` stopping a read still running. |

## Changes search third repairs (2026-12-27)

The third review's findings: a flaky single-thread test, a path for every file on a part's first `git diff`, notes cut on a narrow panel, the search thread's wording, glob paths in a file's own diff, a part's budget spent on its biggest files first, memory counted as changed lines alone, and a queue a panic could stop.

| File | Change |
|---|---|
| `docs/next/website/src/content/docs/keyboard.mdx` | The panel's search: a big search runs on the one search thread; a part keeps at most 32 MB in memory, its diffs and their index together; after a cut, the files with the fewest changed lines are read first. |

## Quick switch in Windows Terminal (2026-12-28)

How to send quick switch from `ctrl+shift+a` in Windows Terminal.

| File | Change |
|---|---|
| `docs/next/website/src/content/docs/keyboard.mdx` | Windows Terminal under WSL does not pass `ctrl+shift+a` through as its own key; a `sendInput` action in its settings JSON sends `prefix+a` instead. |

## Tab move from the CLI (2026-12-28)

`hall tab move <tab_id> <index>`, a thin wrapper over the existing `tab.move`, so reeve can put a reeve's own tab first in its workspace. The API and its handler are unchanged.

| File | Change |
|---|---|
| `src/cli/tab.rs` | The `move` subcommand: its parse split out (`parse_tab_move_args`) and tested, its usage line and the index rule in `hall tab help`. |
| `src/cli/runtime.rs` | `tab_move` sends `tab.move` and prints the response. |
| `src/cli/spec.rs` | `tab move` in help and completions, the index rule in its long help; test. |
| `src/app/api/tabs.rs` | Tests of `tab.move`: to index 0, an unknown tab and an index past the end. |
| `docs/next/website/src/content/docs/cli-reference.mdx` | `tab move`, what its index counts, and its errors. |

## Changes panel reads on its own (2026-12-28)

The Changes panel reads git again on its own while it shows, says how old a read is once it is old, and follows the listing's note on every read (decision 79).

| File | Change |
|---|---|
| `src/client/mod.rs` | Each tick of the client loop gives the panel its turn to read on its own; a read of the listing sets its note again and marks a change of what it reads; a scan's result carries the git files it stamped, and a failed scan says so; the answer of a look at the git files, made off the UI thread, goes to the panel. |
| `src/client/events.rs` | `ChangesScanned` carries the git files a scan stamped; `ChangesScanFailed`; `ChangesLooked`, whether a look at the git files found one changed. |
| `src/client/shell/state.rs` | `changes_refresh`, from `[changes] refresh_interval_ms`; the `ChangesLook` shell action. |
| `src/client/shell_runtime.rs` | The `ChangesLook` shell action looks at the panel's git files on a thread of its own, so the UI thread never stats them. |
| `src/client/shell/config.rs` | Reads `[changes]` at start and on every reload. |
| `src/config/model.rs` | `[changes]` (`ChangesConfig`): `refresh_interval_ms`, default 10000. |
| `src/config/io.rs` | `changes` is a known section, read on a reload as the others are. |
| `src/config.rs` | Exports `ChangesConfig`. |
| `src/workspace.rs` | Exports `git_worktree_info` and `GitWorktreeInfo` to the crate, for the panel's watch of each repository's git files. |
| `src/workspace/git/mod.rs` | The same, from `discovery`. |
| `docs/next/website/src/data/config-reference.json` | `changes.refresh_interval_ms`. |
| `docs/next/website/src/content/docs/keyboard.mdx` | The panel reads on its own while it shows, keeps the selection, the preview's place and the search, says how old an old read is and dims it, and says when a read of its own failed; the listing's note follows every read of the listing. A repository git cannot read, its `.git` too, keeps its last good set, marked stale and dimmed, with the cause, or shows why, never no changes; one nested in a repository git can read shows beside it; a bare repository shows no set; the age keeps `r to refresh`; the note keeps a row of its own beside a stale word. |

## Changes panel focus mark (2026-12-28)

The Changes panel shows when it has the keys: its title a pill like the active tab, its left edge in the accent. Drawing only.

| File | Change |
|---|---|
| `src/client/shell/tests/popup_focus_projection.rs` | Tests that a pane patch beside an unfocused panel takes the fast path and leaves the panel's plain title and dim edge as composed. |
| `docs/next/website/src/content/docs/keyboard.mdx` | While the panel has the keys its title is a pill and its left edge the accent; without them, plain and dim. |

## Changes panel d and u (2026-12-28)

Plain `d` and `u` in the Changes panel scroll the preview half a page down and up, as `ctrl+d` and `ctrl+u` do, from the list and from the preview, filtered or not; in the query line they are typed.

| File | Change |
|---|---|
| `src/client/shell/changes.rs` | `d` and `u`, with ctrl or without, scroll the preview half a page. |
| `src/client/shell/changes_render.rs` | The list's footer names `d/u` where it named `^d/^u`. |
| `src/client/shell/tests/changes.rs` | Tests `d` and `u` from the list and the preview, filtered, typed into the query, and that `ctrl+d` and `ctrl+u` still scroll. |
| `docs/next/website/src/content/docs/keyboard.mdx` | `d`/`u` beside `ctrl+d`/`ctrl+u` in the list and the preview; the query line types them. |

## Next and previous tab across workspaces (2026-12-28)

`prefix+)` and `prefix+(` (tmux's next and previous session keys) step to the next and previous tab across workspaces in the sidebar's order (with the reeve tree, the order of its rows, then a reeve workspace's tabs with no row; without it, herdr's workspace list), round from the last tab to the first. Hall's own `src/client/shell/reeve_tree.rs` gives the order and `src/client/shell/tests/tab_across_workspaces.rs` tests it.

| File | Change |
|---|---|
| `src/config/model.rs` | `keys.next_tab_across_workspaces` (default `prefix+)`) and `keys.previous_tab_across_workspaces` (default `prefix+(`). |
| `src/config/keybinds.rs` | The two bindings; the registry holds `prefix+(` and an indexed `prefix+shift+9` (not a plain binding there, which never receives `(`) as one key, so a user's indexed `prefix+shift+1..9` keeps its 9 over the default walk, with a diagnostic; tests of their defaults, that the default keymap has no clash, that `(` and `)` after the prefix, legacy and kitty, reach them and not switch tab, that they have no direct key, of that clash both ways, and that a plain `prefix+shift+9` or `prefix+shift+0` binding leaves the walk alone. |
| `src/input/keybindings.rs` | `KeybindAction::NextTabAcrossWorkspaces` and `PreviousTabAcrossWorkspaces`. |
| `src/input/keybind_help.rs` | Their rows in the keybind help. |
| `src/client/shell/actions.rs` | The two actions focus the next or previous tab in the sidebar's order. |
| `src/client/shell/tests/mod.rs` | The `tab_across_workspaces` tests. |
| `src/main.rs` | The default config text lists the two keys. |
| `docs/next/website/src/data/config-reference.json` | The two keys. |
| `docs/next/website/src/content/docs/keyboard.mdx` | Their row in the tabs table, the order they walk, and that an indexed `prefix+shift+1..9` keeps its 9 over `prefix+(`. |

## Agents list follows the highlighted agent (2026-12-28)

The agents list scrolls the highlighted agent's row, name and subtitle, fully into view, by as little as it takes, whenever the highlight moves (any cause: a key, the quick switch, the reeve tree, the mouse), a row comes or goes, the list's height changes, or the highlighted row moves or changes height (a subtitle arrives on it or a row above it, a priority sort reorders it). A row already in view does not move, and a wheel or scrollbar scroll stays where it is put until one of those changes.

| File | Change |
|---|---|
| `src/client/shell/agent_sidebar.rs` | `AgentRevealAnchor`, what the list last scrolled to show (the highlighted pane and its index, the row count, the list's height, the highlighted row's start and height); `render_agent_list` scrolls the highlighted row into view with `list_scroll_start_to_reveal`, as the spaces section does, when the anchor changes. |
| `src/client/shell/endpoint_agents.rs` | The machines' agents list passes its anchor and highlighted row the same way. |
| `src/client/shell/state.rs` | `agent_reveal_anchor` on the shell, cleared with the agents scroll when the endpoint changes. |
| `src/client/shell/render.rs` | `ShellRenderState` carries the anchor. |
| `src/client/shell/composition.rs` | Passes the anchor to both sidebars. |
| `src/client/shell/sidebar.rs`, `src/client/shell/endpoint_sidebar.rs` | Pass the anchor to the agents list. |
| `src/client/shell/actions.rs` | Next and previous agent no longer scroll the list ahead of the focus change (the target to the top, and not at all while the reeve tree showed its pane); the list scrolls itself once the focus lands. |
| `src/client/shell/tests/agents_worktrees_notifications.rs` | Tests that a highlighted row below the fold comes into view at the list's bottom, one above it at the top, one in view does not move, with and without a row gap, in rows of one line and of two (a name over a subtitle, the whole row in view), over two workspaces; that a wheel scroll is kept over later frames until the highlight changes or an agent is added; that a shorter list keeps the highlighted row; that next agent leaves the scroll to the list; that a highlighted row at the list's bottom stays whole in view when it, or every row, gains a second line; that a priority sort moving the highlighted row below the fold brings it into view; that a wheel scroll is kept while rows below the highlighted one change status and height; that a reorder which moves the highlighted row to another index at the same line offset brings it into view. Herdr's stable-hits test expects its shorter list to show the highlighted row, and scrolls the wheel up from it. |

## j and k walk the reeve tree (2026-12-28)

In navigate mode (`prefix+w`), `j` and `k` walk the reeve tree beside `↓` and `↑`; focusing the pane below or above moves from `j`/`k` to `ctrl+j`/`ctrl+k`, since `shift+j`/`shift+k` already reach `swap_pane_down`/`up` there.

| File | Change |
|---|---|
| `src/config/model.rs` | Defaults: `navigate_workspace_up` `["up", "k"]`, `navigate_workspace_down` `["down", "j"]`, `navigate_pane_down` `ctrl+j`, `navigate_pane_up` `ctrl+k`; their doc comments. |
| `src/main.rs` | The default config text's navigate keys. |
| `src/config/keybinds.rs` | Tests of the new defaults, a user's `j`/`k` pane keys taking them from the walk without a diagnostic, and a user walk key leaving the other defaults alone. |
| `src/input/keybind_help.rs` | The navigation rows join one action's keys with commas (`up, k / down, j`); pane focus is two rows, `h / l / left / right` and `ctrl+j / ctrl+k`, to fit the key column. |
| `docs/next/website/src/data/config-reference.json` | The four navigate defaults. |
| `docs/next/website/src/content/docs/keyboard.mdx` | The navigate mode keys, after the workspaces table. |

## Changes panel scope (2026-12-28)

The Changes panel lists, by default, only the sets of what the focused pane works on (its errand, its reeve's errands, the errand whose copy it stands in, or its folder's repositories), live as the focus moves; `a` switches to every set and back, until the panel hides.

| File | Change |
|---|---|
| `src/config/model.rs` | `[changes] scope` (`ChangesScopeConfig`): `follow` or `all`, default `follow`. |
| `src/config.rs` | Exports `ChangesScopeConfig`. |
| `src/client/shell/state.rs` | `changes_scope`, from `[changes] scope`. |
| `src/client/shell/config.rs` | Reads `[changes] scope` at start and on every reload. |
| `src/client/shell/composition.rs` | Resolves the panel's view from the pane focused before it draws. |
| `docs/next/website/src/data/config-reference.json` | `changes.scope`, an enum of `follow` and `all`. |
| `docs/next/website/src/content/docs/keyboard.mdx` | The list follows the pane focused (a pane in an errand's copy shows that errand's set), says what it shows, and `a` shows every set until `a` again or the panel hides. |

## One reeve per workspace at pane move (2026-12-29)

`pane.move` refuses to bring a live reeve's pane into another existing workspace where another live reeve's pane sits, with `reeve_workspace_held`, reading reeve's listing at the move and failing open (decision 81). The check is in hall's own `src/app/reeve_move_guard.rs`.

| File | Change |
|---|---|
| `src/app/api/panes.rs` | `handle_pane_move` asks the guard, before anything moves, for a move into another existing workspace (an existing tab there or a new tab there), and refuses with `reeve_workspace_held` naming the reeve there. |
| `src/app/mod.rs` | The `reeve_move_guard` module; the app's `reeve_move_guard`, from `[reeve]` at start and on every reload. |
| `src/client/mod.rs` | `reeve_listing` is visible to the rest of the crate, for the server's read. |
| `src/config/model.rs` | `listing_command`'s doc comment: the server runs it at a pane move into another existing workspace too. `listing_timeout_ms`'s: a pane move into another existing workspace waits for the listing this long at most. |
| `docs/next/website/src/data/config-reference.json` | `reeve.listing_command` and `reeve.listing_timeout_ms`: the read at a pane move into another existing workspace, and how long it may wait. |
| `docs/next/website/src/content/docs/cli-reference.mdx` | `pane move`: the refusal, its code, when the listing is read, and that it fails open. |
| `docs/next/website/src/content/docs/socket-api.mdx` | `pane.move`'s `reeve_workspace_held` error. |

## Reload tests keep out of the home folder (2026-12-29)

| File | Change |
|---|---|
| `src/app/mod.rs` | The `reload_config_*` tests point `XDG_CONFIG_HOME` at their own temp folder (`ConfigHomeGuard`), so a reload's `clear_history` no longer deletes `session-history.json` in the home folder. |

## Tests share one env lock and keep shells out of the home folder (2026-12-29)

Every test that sets `HOME` or `XDG_CONFIG_HOME` takes the one `crate::config::test_config_env_lock()`, so no test can unset `XDG_CONFIG_HOME` while a reload test is clearing pane history; the lock now returns its guard and lets the next test in after one panics. Test pane shells no longer write the home folder's shell history.

| File | Change |
|---|---|
| `src/config.rs` | `test_config_env_lock()` returns the guard and recovers from a poisoned lock. |
| `src/session.rs`, `src/update.rs`, `src/server/autodetect.rs`, `src/api/server.rs` | Tests take `test_config_env_lock()` in place of each module's own `env_lock()`. |
| `src/integration/env.rs` | `integration_env_lock()` holds `test_config_env_lock()` in place of its own lock. |
| `src/app/mod.rs`, `src/app/api/plugins/mod.rs`, `src/config/io.rs`, `src/detect/manifest/tests.rs`, `src/detect/manifest_update.rs`, `src/client/tests/mod.rs`, `src/client/shell/tests/startup_overlays.rs` | Tests call `test_config_env_lock()` for its guard. |
| `src/pane.rs` | In tests only, pane shells get `HISTFILE=/dev/null` and `ZDOTDIR` set to an empty temp folder (`test_pane_zdotdir`). |
| `tests/api_ping.rs`, `tests/auto_detect.rs`, `tests/client_mode.rs`, `tests/cross_area.rs`, `tests/detach_reattach.rs`, `tests/multi_client.rs`, `tests/server_headless.rs`, `tests/cli/harness.rs` | The test server's panes get `HISTFILE=/dev/null`. |
| `tests/live_handoff.rs` | The test server's panes get `HISTFILE=/dev/null`; the pane's `python3` runs with `-B`, so it writes no bytecode cache under `~/Library/Caches`. |

## Test servers and unit tests keep out of the home folder (2026-12-29)

A test server's `HOME` is a folder of the test's own, and so is the `HOME` of every shell a unit test starts (pane shells, custom commands, tab bar status commands), so no login shell in a test sources the user's `~/.profile` or writes their `~/.bash_history`. A unit test with no `XDG_CONFIG_HOME` or `XDG_STATE_HOME` keeps hall's folders in a temp folder of its process, never under `~/.config/hall-dev` or `~/.local/state/hall-dev`.

| File | Change |
|---|---|
| `tests/support/mod.rs` | `test_home`, a `home` folder beside the test's `config_home`. |
| `tests/api_ping.rs`, `tests/auto_detect.rs`, `tests/client_mode.rs`, `tests/cross_area.rs`, `tests/detach_reattach.rs`, `tests/live_handoff.rs`, `tests/multi_client.rs`, `tests/server_headless.rs`, `tests/cli/harness.rs` | Each test server and client they start gets `HOME` set to `test_home`. |
| `src/config/io.rs` | In tests only, the unix `platform_config_dir` and `platform_state_dir` return folders under `test_fallback_home`, a temp folder of the test process. |
| `src/pane.rs` | In tests only, pane shells get `HOME` and `ZDOTDIR` set to one empty temp folder, `test_shell_home` (was `test_pane_zdotdir`, ZDOTDIR only). |
| `src/platform/mod.rs` | In tests only, `detached_custom_command_process` (a `/bin/sh -lc` on unix) gets `HOME` set to `test_shell_home`. |

## CLI tests read nothing of the home folder (2026-12-29)

The CLI commands some tests run without a server of their own get a `HOME`, `XDG_CONFIG_HOME` and (where they had none) `XDG_STATE_HOME` of the test's own, so they never read the user's `~/.config/hall-dev/config.toml` or anything else in the home folder.

| File | Change |
|---|---|
| `tests/machine_setup.rs` | `hall status client --json` runs with the setup's own `HOME`, `XDG_CONFIG_HOME` and `XDG_STATE_HOME`, as the `machine add` it feeds already did. |
| `tests/broken_pipe.rs` | Each CLI run gets `HOME` set to a temp folder of the test process, with `XDG_CONFIG_HOME` and `XDG_STATE_HOME` under it. |
| `tests/client_mode.rs` | `server_unreachable_shows_clear_error` runs `hall client` with `HOME` set to `test_home`. |

## Tests run git away from the home folder (2026-12-29)

Every git a test runs, its own or one hall spawns under test, reads no global or system git config and has a `HOME` and `XDG_CONFIG_HOME` of the test's own, so no `~/.gitconfig` (hooks, signing, includes) or `~/.config/git/ignore` of the user's takes part. Test commits take a fixed author and committer from the environment.

| File | Change |
|---|---|
| `src/noninteractive_process.rs` | `git_command`, a `git` subprocess passed through `test_git`, which in tests only sets `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`, `HOME` and `XDG_CONFIG_HOME` under `test_shell_home`, and a fixed `GIT_AUTHOR_*` and `GIT_COMMITTER_*`; outside tests it changes nothing. |
| `src/worktree.rs`, `src/workspace/git/discovery.rs`, `src/workspace/git/status.rs`, `src/cli/plugin.rs` | Hall's own git runs through `git_command` (`run_worktree_command` through `test_git`); the tests' git too. |
| `src/app/api.rs`, `src/app/api/worktrees.rs`, `src/app/git_refresh.rs`, `src/server/notifications.rs`, `src/workspace/git/test_support.rs` | Tests run git through `git_command`. |
| `src/pane.rs` | `test_shell_home`'s comment says a test's git uses it too. |
| `tests/cli/harness.rs` | `run_git` runs with `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`, and `HOME` and `XDG_CONFIG_HOME` in a temp folder. |

## Tests' git ignores the repository a git hook points at (2026-12-29)

Every git a test runs drops the variables that point git at another repository (`GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES`, `GIT_COMMON_DIR`, `GIT_NAMESPACE`) and the `-c` settings git passes on (`GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_COUNT`), so tests run from a git hook in another repository neither write into that repository nor take its settings. Hall's own git outside tests is unchanged.

| File | Change |
|---|---|
| `src/noninteractive_process.rs` | `GIT_REPOSITORY_ENV`, the repository-locating names hall's Changes view already dropped, now shared; in tests only, `test_git` drops them and `GIT_CONFIG_PARAMETERS` and `GIT_CONFIG_COUNT`. |
| `tests/cli/harness.rs` | `run_git` drops the same names. |

## CLI tests' hall ignores the repository a git hook points at (2026-12-29)

The hall the Linux-only CLI tests start is not a test build, so its own git (worktree commands, plugin install) passes its environment on. Each such hall now starts without the same nine names, so a CLI test run from a git hook makes hall write into no other repository. Hall itself is unchanged.

| File | Change |
|---|---|
| `tests/cli/harness.rs` | `HOOK_GIT_ENV`, the nine names, shared by `run_git` and the new `hall_command`, which starts the hall binary without them; `spawn_named_server`, `run_named_cli_with_env_and_socket_override`, `run_cli` and `run_cli_in_dir` use it, and `spawn_herdr_with_config` drops the names from its pty command. |
| `tests/cli/sessions.rs`, `tests/cli/surface.rs` | Their direct hall runs go through `hall_command`. |

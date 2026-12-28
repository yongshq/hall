use std::borrow::Cow;

use crossterm::event::{KeyCode, KeyModifiers};

use crate::{
    config::{ActionKeybinds, IndexedKeybind, Keybinds},
    input::TerminalKey,
};

pub(crate) type KeybindHelpEntry = (String, Cow<'static, str>);
pub(crate) type KeybindHelpGroup = (&'static str, Vec<KeybindHelpEntry>);

pub(crate) fn keybind_help_text_char(key: &TerminalKey) -> Option<char> {
    if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
        return None;
    }
    if let Some(character) = key.shifted_codepoint.and_then(char::from_u32) {
        return Some(character);
    }
    let KeyCode::Char(character) = key.code else {
        return None;
    };
    Some(character)
}

fn entry(key: impl Into<String>, label: &'static str) -> KeybindHelpEntry {
    (key.into(), Cow::Borrowed(label))
}

fn binding_label(bindings: &ActionKeybinds) -> String {
    bindings.label().unwrap_or_else(|| "unset".to_owned())
}

// hall: one navigate action's keys joined by commas, so `up, k / down, j` reads as two
// actions with two keys each, where the plain label would read as four.
fn navigate_label(bindings: &ActionKeybinds) -> String {
    let labels = bindings.labels();
    if labels.is_empty() {
        "unset".to_owned()
    } else {
        labels.join(", ")
    }
}

// hall: direct keys that differ only in their first modifier share one entry, so the
// default `cmd+shift+a` and `ctrl+shift+a` read `cmd|ctrl+shift+a` and the row stays short.
fn merged_modifier_label(bindings: &ActionKeybinds) -> String {
    let mut parts: Vec<String> = Vec::new();
    for label in bindings.labels() {
        let merged = label.split_once('+').is_some_and(|(head, rest)| {
            head != "prefix"
                && parts.iter_mut().any(|part| {
                    let Some((heads, part_rest)) = part.split_once('+') else {
                        return false;
                    };
                    if heads == "prefix" || part_rest != rest {
                        return false;
                    }
                    *part = format!("{heads}|{head}+{rest}");
                    true
                })
        });
        if !merged {
            parts.push(label);
        }
    }
    if parts.is_empty() {
        "unset".to_owned()
    } else {
        parts.join(" / ")
    }
}

// hall: the key text the help filter searches: the shown key plus each merged entry
// written out in full, so `cmd+shift+a` and `ctrl+shift+a` find `cmd|ctrl+shift+a`.
fn key_search_text(key: &str) -> String {
    let mut text = key.to_owned();
    for part in key.split(" / ") {
        let Some((heads, rest)) = part.split_once('+') else {
            continue;
        };
        if !heads.contains('|') {
            continue;
        }
        for head in heads.split('|') {
            text.push_str(" / ");
            text.push_str(head);
            text.push('+');
            text.push_str(rest);
        }
    }
    text
}

fn indexed_label(bindings: &[IndexedKeybind]) -> String {
    if bindings.is_empty() {
        return "unset".to_owned();
    }
    let mut parts = Vec::new();
    let mut index = 0;
    while index < bindings.len() {
        if let Some(prefix) = indexed_range_prefix(&bindings[index..]) {
            parts.push(format!("{prefix}1..9"));
            index += 9;
        } else {
            parts.push(bindings[index].label.clone());
            index += 1;
        }
    }
    parts.join(" / ")
}

fn indexed_range_prefix(bindings: &[IndexedKeybind]) -> Option<&str> {
    let run = bindings.get(..9)?;
    let prefix = run[0].label.strip_suffix('1')?;
    for (offset, binding) in run.iter().enumerate() {
        let digit = char::from(b'1' + offset as u8);
        if binding.label.strip_suffix(digit) != Some(prefix) {
            return None;
        }
    }
    Some(prefix)
}

pub(crate) fn keybind_help_groups(
    keybinds: &Keybinds,
    prefix: (crossterm::event::KeyCode, crossterm::event::KeyModifiers),
) -> Vec<KeybindHelpGroup> {
    let mut groups = vec![
        (
            "global",
            vec![
                entry(crate::config::format_key_combo(prefix), "prefix mode"),
                entry(binding_label(&keybinds.help), "keybinds"),
                entry(binding_label(&keybinds.settings), "settings"),
                entry(binding_label(&keybinds.detach), "detach"),
                entry(binding_label(&keybinds.reload_config), "reload config"),
                entry(
                    binding_label(&keybinds.open_notification_target),
                    "open notification target",
                ),
            ],
        ),
        (
            "navigation",
            vec![
                entry("esc", "back"),
                entry(
                    format!(
                        "{} / {}",
                        navigate_label(&keybinds.navigate.workspace_up),
                        navigate_label(&keybinds.navigate.workspace_down)
                    ),
                    "workspace list",
                ),
                entry(
                    format!(
                        "{} / {} / left / right",
                        navigate_label(&keybinds.navigate.pane_left),
                        navigate_label(&keybinds.navigate.pane_right)
                    ),
                    "move focus left / right",
                ),
                entry(
                    format!(
                        "{} / {}",
                        navigate_label(&keybinds.navigate.pane_down),
                        navigate_label(&keybinds.navigate.pane_up)
                    ),
                    "move focus below / above",
                ),
                entry("tab / shift+tab", "cycle pane"),
                entry("enter", "open workspace"),
                entry("1..9", "switch workspace"),
            ],
        ),
        (
            "workspaces / tabs",
            vec![
                entry(
                    binding_label(&keybinds.workspace_picker),
                    "workspace navigation",
                ),
                entry(binding_label(&keybinds.goto), "session navigator"),
                entry(
                    merged_modifier_label(&keybinds.quick_switch),
                    "quick switch",
                ),
                entry(
                    binding_label(&keybinds.changes),
                    "changes panel (git diffs)",
                ),
                // hall: the Changes panel's own keys for its search.
                entry("/ (changes panel)", "search paths and changed lines"),
                entry("n / N (changes preview)", "next / previous match"),
                entry(binding_label(&keybinds.new_workspace), "new workspace"),
                entry(binding_label(&keybinds.new_worktree), "new worktree"),
                entry(binding_label(&keybinds.open_worktree), "open worktree"),
                entry(
                    binding_label(&keybinds.remove_worktree),
                    "delete worktree checkout",
                ),
                entry(
                    binding_label(&keybinds.rename_workspace),
                    "rename workspace",
                ),
                entry(binding_label(&keybinds.close_workspace), "close workspace"),
                entry(
                    binding_label(&keybinds.previous_workspace),
                    "previous workspace",
                ),
                entry(binding_label(&keybinds.next_workspace), "next workspace"),
                entry(
                    indexed_label(&keybinds.switch_workspace),
                    "switch workspace 1-9",
                ),
                entry(binding_label(&keybinds.previous_agent), "previous agent"),
                entry(binding_label(&keybinds.next_agent), "next agent"),
                entry(indexed_label(&keybinds.focus_agent), "focus agent 1-9"),
                entry(binding_label(&keybinds.new_tab), "new tab"),
                entry(binding_label(&keybinds.rename_tab), "rename tab"),
                entry(binding_label(&keybinds.previous_tab), "previous tab"),
                entry(binding_label(&keybinds.next_tab), "next tab"),
                entry(
                    binding_label(&keybinds.previous_tab_across_workspaces),
                    "previous tab, any workspace",
                ),
                entry(
                    binding_label(&keybinds.next_tab_across_workspaces),
                    "next tab, any workspace",
                ),
                entry(binding_label(&keybinds.move_tab_previous), "move tab left"),
                entry(binding_label(&keybinds.move_tab_next), "move tab right"),
                entry(indexed_label(&keybinds.switch_tab), "switch tab 1-9"),
                entry(binding_label(&keybinds.close_tab), "close tab"),
            ],
        ),
        (
            "panes",
            vec![
                entry(binding_label(&keybinds.split_vertical), "split vertical"),
                entry(
                    binding_label(&keybinds.split_horizontal),
                    "split horizontal",
                ),
                entry(binding_label(&keybinds.close_pane), "close pane"),
                entry(binding_label(&keybinds.rename_pane), "rename pane"),
                entry(binding_label(&keybinds.edit_scrollback), "edit scrollback"),
                entry(binding_label(&keybinds.copy_mode), "copy mode"),
                entry(binding_label(&keybinds.zoom), "zoom pane"),
                entry(binding_label(&keybinds.resize_mode), "resize mode"),
                entry(
                    binding_label(&keybinds.resize_pane_left),
                    "resize pane left",
                ),
                entry(
                    binding_label(&keybinds.resize_pane_down),
                    "resize pane down",
                ),
                entry(binding_label(&keybinds.resize_pane_up), "resize pane up"),
                entry(
                    binding_label(&keybinds.resize_pane_right),
                    "resize pane right",
                ),
                entry(binding_label(&keybinds.toggle_sidebar), "toggle sidebar"),
                entry(binding_label(&keybinds.focus_pane_left), "focus pane left"),
                entry(binding_label(&keybinds.focus_pane_down), "focus pane down"),
                entry(binding_label(&keybinds.focus_pane_up), "focus pane up"),
                entry(
                    binding_label(&keybinds.focus_pane_right),
                    "focus pane right",
                ),
                entry(binding_label(&keybinds.cycle_pane_next), "cycle pane next"),
                entry(
                    binding_label(&keybinds.cycle_pane_previous),
                    "cycle pane previous",
                ),
                entry(binding_label(&keybinds.last_pane), "last pane"),
            ],
        ),
    ];

    if !keybinds.custom_commands.is_empty() {
        groups.push((
            "custom",
            keybinds
                .custom_commands
                .iter()
                .map(|binding| {
                    (
                        binding.label.clone(),
                        binding
                            .description
                            .clone()
                            .map(Cow::Owned)
                            .unwrap_or(Cow::Borrowed("custom command")),
                    )
                })
                .collect(),
        ));
    }
    groups
}

pub(crate) fn filter_keybind_help_groups(
    groups: Vec<KeybindHelpGroup>,
    query: &str,
) -> Vec<KeybindHelpGroup> {
    if query.is_empty() {
        return groups;
    }
    let query = query.to_lowercase();
    groups
        .into_iter()
        .filter_map(|(group, entries)| {
            let entries = entries
                .into_iter()
                .filter(|(key, label)| {
                    key_search_text(key).to_lowercase().contains(&query)
                        || label.to_lowercase().contains(&query)
                })
                .collect::<Vec<_>>();
            (!entries.is_empty()).then_some((group, entries))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups() -> Vec<KeybindHelpGroup> {
        vec![
            (
                "workspaces / tabs",
                vec![entry("w", "workspace navigation"), entry("c", "new tab")],
            ),
            (
                "panes",
                vec![entry("v", "split vertical"), entry("x", "close pane")],
            ),
        ]
    }

    #[test]
    fn filter_matches_labels_and_shortcuts_case_insensitively() {
        let filtered = filter_keybind_help_groups(groups(), "WoRk");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].1[0].1, "workspace navigation");

        let filtered = filter_keybind_help_groups(groups(), "x");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].1[0].1, "close pane");
        assert!(filter_keybind_help_groups(groups(), "panes").is_empty());
    }

    #[test]
    fn quick_switch_label_merges_its_direct_keys() {
        let cmd = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "super"
        };
        let keybinds = crate::config::Config::default().keybinds();
        assert_eq!(
            merged_modifier_label(&keybinds.quick_switch),
            format!("prefix+a / {cmd}|ctrl+shift+a")
        );
        let labels = ["prefix+a", "prefix+shift+a", "ctrl+shift+a", "alt+b"].map(String::from);
        assert_eq!(
            merged_modifier_label(&ActionKeybinds::from_labels(&labels).unwrap()),
            "prefix+a / prefix+shift+a / ctrl+shift+a / alt+b"
        );
        assert_eq!(
            merged_modifier_label(&ActionKeybinds::from_labels(&[]).unwrap()),
            "unset"
        );
    }

    #[test]
    fn filter_finds_quick_switch_by_each_full_key() {
        let cmd = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "super"
        };
        let keybinds = crate::config::Config::default().keybinds();
        let help = || keybind_help_groups(&keybinds, (KeyCode::Char('b'), KeyModifiers::CONTROL));
        for query in [
            format!("{cmd}+shift+a"),
            "CTRL+shift+a".to_owned(),
            "quick".to_owned(),
            format!("{cmd}|ctrl"),
        ] {
            let filtered = filter_keybind_help_groups(help(), &query);
            let rows: Vec<_> = filtered.iter().flat_map(|(_, entries)| entries).collect();
            assert!(
                rows.iter().any(|(key, label)| label == "quick switch"
                    && key == &format!("prefix+a / {cmd}|ctrl+shift+a")),
                "{query} found {rows:?}"
            );
        }
        assert_eq!(
            key_search_text("prefix+a / cmd|ctrl+shift+a"),
            "prefix+a / cmd|ctrl+shift+a / cmd+shift+a / ctrl+shift+a"
        );
        assert_eq!(key_search_text("h / j / left"), "h / j / left");
    }
}

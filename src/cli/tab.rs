use std::collections::HashMap;

use crate::api::schema::{TabCreateParams, TabListParams, TabMoveParams, TabRenameParams};

pub(super) fn run_tab_command(args: &[String]) -> std::io::Result<i32> {
    let Some(subcommand) = args.first().map(|arg| arg.as_str()) else {
        print_tab_help();
        return Ok(2);
    };

    match subcommand {
        "list" => tab_list(&args[1..]),
        "create" => tab_create(&args[1..]),
        "get" => tab_get(&args[1..]),
        "focus" => tab_focus(&args[1..]),
        "rename" => tab_rename(&args[1..]),
        "move" => tab_move(&args[1..]),
        "close" => tab_close(&args[1..]),
        "help" | "--help" | "-h" => {
            print_tab_help();
            Ok(0)
        }
        _ => {
            print_tab_help();
            Ok(2)
        }
    }
}

fn tab_list(args: &[String]) -> std::io::Result<i32> {
    let mut workspace_id = None;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--workspace" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("missing value for --workspace");
                    return Ok(2);
                };
                workspace_id = Some(super::normalize_workspace_id(value));
                index += 2;
            }
            other => {
                eprintln!("unknown option: {other}");
                return Ok(2);
            }
        }
    }

    super::runtime::tab_list(TabListParams { workspace_id })
}

fn tab_create(args: &[String]) -> std::io::Result<i32> {
    let params = match parse_tab_create_args(args) {
        Ok(params) => params,
        Err(message) => {
            eprintln!("{message}");
            return Ok(2);
        }
    };

    super::runtime::tab_create(params)
}

fn parse_tab_create_args(args: &[String]) -> Result<TabCreateParams, String> {
    let mut workspace_id = None;
    let mut cwd = None;
    let mut focus = false;
    let mut label = None;
    let mut env = HashMap::new();
    let mut no_agent_resume = false;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--workspace" => {
                let Some(value) = args.get(index + 1) else {
                    return Err("missing value for --workspace".into());
                };
                workspace_id = Some(super::normalize_workspace_id(value));
                index += 2;
            }
            "--cwd" => {
                let Some(value) = args.get(index + 1) else {
                    return Err("missing value for --cwd".into());
                };
                cwd = Some(value.clone());
                index += 2;
            }
            "--label" => {
                let Some(value) = args.get(index + 1) else {
                    return Err("missing value for --label".into());
                };
                label = Some(value.clone());
                index += 2;
            }
            "--focus" => {
                focus = true;
                index += 1;
            }
            "--no-focus" => {
                focus = false;
                index += 1;
            }
            "--no-agent-resume" => {
                no_agent_resume = true;
                index += 1;
            }
            "--env" => {
                let Some(value) = args.get(index + 1) else {
                    return Err("missing value for --env".into());
                };
                let (key, value) = super::parse_env_assignment(value)?;
                env.insert(key, value);
                index += 2;
            }
            other => return Err(format!("unknown option: {other}")),
        }
    }

    Ok(TabCreateParams {
        workspace_id,
        cwd,
        focus,
        label,
        env,
        no_agent_resume,
    })
}

fn tab_get(args: &[String]) -> std::io::Result<i32> {
    let Some(raw_tab_id) = args.first() else {
        eprintln!("usage: hall tab get <tab_id>");
        return Ok(2);
    };
    if args.len() != 1 {
        eprintln!("usage: hall tab get <tab_id>");
        return Ok(2);
    }

    super::runtime::tab_get(super::normalize_tab_id(raw_tab_id))
}

fn tab_focus(args: &[String]) -> std::io::Result<i32> {
    let Some(raw_tab_id) = args.first() else {
        eprintln!("usage: hall tab focus <tab_id>");
        return Ok(2);
    };
    if args.len() != 1 {
        eprintln!("usage: hall tab focus <tab_id>");
        return Ok(2);
    }

    super::runtime::tab_focus(super::normalize_tab_id(raw_tab_id))
}

fn tab_rename(args: &[String]) -> std::io::Result<i32> {
    if args.len() < 2 {
        eprintln!("usage: hall tab rename <tab_id> <label>");
        return Ok(2);
    }

    super::runtime::tab_rename(TabRenameParams {
        tab_id: super::normalize_tab_id(&args[0]),
        label: args[1..].join(" "),
    })
}

const TAB_MOVE_USAGE: &str = "usage: hall tab move <tab_id> <index>";

fn tab_move(args: &[String]) -> std::io::Result<i32> {
    let params = match parse_tab_move_args(args) {
        Ok(params) => params,
        Err(message) => {
            eprintln!("{message}");
            return Ok(2);
        }
    };

    super::runtime::tab_move(params)
}

/// Hall: `hall tab move <tab_id> <index>`, a thin wrapper over `tab.move`.
/// The index counts the workspace's tabs as they stand before the move:
/// the tab goes before the one now at `<index>`, and the tab count puts it
/// last. The server checks the bounds.
fn parse_tab_move_args(args: &[String]) -> Result<TabMoveParams, String> {
    let [raw_tab_id, raw_index] = args else {
        return Err(TAB_MOVE_USAGE.into());
    };
    // ASCII digits only: `usize::from_str` also takes a leading `+`. An index
    // too large for `usize` is a usage error too.
    let insert_index = Some(raw_index.as_str())
        .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|text| text.parse::<usize>().ok())
        .ok_or_else(|| format!("invalid index: {raw_index}\n{TAB_MOVE_USAGE}"))?;

    Ok(TabMoveParams {
        tab_id: super::normalize_tab_id(raw_tab_id),
        insert_index,
    })
}

fn tab_close(args: &[String]) -> std::io::Result<i32> {
    let Some(raw_tab_id) = args.first() else {
        eprintln!("usage: hall tab close <tab_id>");
        return Ok(2);
    };
    if args.len() != 1 {
        eprintln!("usage: hall tab close <tab_id>");
        return Ok(2);
    }

    super::runtime::tab_close(super::normalize_tab_id(raw_tab_id))
}

fn print_tab_help() {
    eprintln!("hall tab commands:");
    eprintln!("  hall tab list [--workspace <workspace_id>]");
    eprintln!(
        "  hall tab create [--workspace <workspace_id>] [--cwd PATH] [--label TEXT] [--env KEY=VALUE] [--focus] [--no-focus] [--no-agent-resume]"
    );
    eprintln!("  hall tab get <tab_id>");
    eprintln!("  hall tab focus <tab_id>");
    eprintln!("  hall tab rename <tab_id> <label>");
    eprintln!("  hall tab move <tab_id> <index>");
    eprintln!("    index counts the workspace's tabs before the move: 0 puts the tab first, the tab count puts it last");
    eprintln!("    an index that is not plain digits, or too large for a number, is a usage error (exit 2)");
    eprintln!("  hall tab close <tab_id>");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn tab_create_parses_no_agent_resume() {
        let marked =
            parse_tab_create_args(&args(&["--workspace", "w1", "--no-agent-resume"])).unwrap();
        assert!(marked.no_agent_resume);
        assert_eq!(
            serde_json::to_value(&marked).unwrap()["no_agent_resume"],
            serde_json::json!(true)
        );

        let unmarked = parse_tab_create_args(&args(&["--workspace", "w1"])).unwrap();
        assert!(!unmarked.no_agent_resume);
        assert!(serde_json::to_value(&unmarked)
            .unwrap()
            .get("no_agent_resume")
            .is_none());
    }

    #[test]
    fn tab_create_reports_usage_errors() {
        assert_eq!(
            parse_tab_create_args(&args(&["--no-agent-resume", "--bogus"])).unwrap_err(),
            "unknown option: --bogus"
        );
        assert_eq!(
            parse_tab_create_args(&args(&["--env", "KEY"])).unwrap_err(),
            "env must use KEY=VALUE"
        );
    }

    #[test]
    fn tab_move_parses_tab_and_index() {
        assert_eq!(
            parse_tab_move_args(&args(&["w1:t2", "0"])).unwrap(),
            TabMoveParams {
                tab_id: "w1:t2".into(),
                insert_index: 0,
            }
        );
        let to_end = parse_tab_move_args(&args(&["w1:t1", "3"])).unwrap();
        assert_eq!(to_end.insert_index, 3);
        assert_eq!(
            serde_json::to_value(&to_end).unwrap(),
            serde_json::json!({
                "tab_id": "w1:t1",
                "insert_index": 3,
            })
        );
    }

    #[test]
    fn tab_move_reports_usage_errors() {
        for wrong_count in [&[][..], &["w1:t1"][..], &["w1:t1", "0", "1"][..]] {
            assert_eq!(
                parse_tab_move_args(&args(wrong_count)).unwrap_err(),
                TAB_MOVE_USAGE
            );
        }
        for bad_index in ["-1", "+1", "first", "1.5", "", "99999999999999999999"] {
            assert_eq!(
                parse_tab_move_args(&args(&["w1:t1", bad_index])).unwrap_err(),
                format!("invalid index: {bad_index}\n{TAB_MOVE_USAGE}")
            );
        }
    }
}

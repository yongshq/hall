use std::{ffi::OsStr, process::Command};

/// Builds a subprocess whose stdio is controlled by the caller and which never opens a Windows console.
pub(crate) fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    crate::platform::configure_background_command(&mut command);
    command
}

pub(crate) fn curl_command() -> Command {
    command("curl")
}

/// The variables that point git at a repository, index or object store other
/// than the one its working directory or `-C` names. Git sets several of them
/// for its hooks, so a process started from a hook inherits them.
pub(crate) const GIT_REPOSITORY_ENV: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
];

/// Builds a `git` subprocess like [`command`], kept by [`test_git`] away
/// from the user's git config in a test.
pub(crate) fn git_command() -> Command {
    test_git(command("git"))
}

/// In a test, keeps a git subprocess out of the user's home folder: it reads
/// no global or system config (so no `core.hooksPath` hook, `commit.gpgsign`
/// or `include.path` of the user's) and no `~/.config/git/ignore` or
/// attributes, because its HOME and XDG_CONFIG_HOME are the test shells' own.
/// With no global config there is no `user.name` or `user.email`, so a test
/// commit takes a fixed identity from the environment. It also drops the
/// [`GIT_REPOSITORY_ENV`] variables and the `-c` settings git passes on in
/// `GIT_CONFIG_PARAMETERS` and `GIT_CONFIG_COUNT`, so tests run from a git
/// hook in another repository neither write into that repository nor take
/// its settings. Git reads `GIT_CONFIG_KEY_<n>` and `GIT_CONFIG_VALUE_<n>`
/// only when `GIT_CONFIG_COUNT` is set, so dropping the count drops them.
/// Outside a test it returns `command` as it is.
#[cfg_attr(not(test), allow(unused_mut))]
pub(crate) fn test_git(mut command: Command) -> Command {
    #[cfg(test)]
    {
        for name in GIT_REPOSITORY_ENV
            .into_iter()
            .chain(["GIT_CONFIG_PARAMETERS", "GIT_CONFIG_COUNT"])
        {
            command.env_remove(name);
        }
        let home = crate::pane::test_shell_home();
        command
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Hall Test")
            .env("GIT_AUTHOR_EMAIL", "hall@example.invalid")
            .env("GIT_COMMITTER_NAME", "Hall Test")
            .env("GIT_COMMITTER_EMAIL", "hall@example.invalid");
    }
    command
}

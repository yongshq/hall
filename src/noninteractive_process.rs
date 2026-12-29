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
/// commit takes a fixed identity from the environment. Outside a test it
/// returns `command` as it is.
#[cfg_attr(not(test), allow(unused_mut))]
pub(crate) fn test_git(mut command: Command) -> Command {
    #[cfg(test)]
    {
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

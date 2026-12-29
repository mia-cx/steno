use steno_text::{Error, Harness, Tools};

use crate::fake::{play, script};

/// Proves that a tool is found that only the owner's login shell knows about.
#[test]
fn the_path_comes_from_the_login_shell() {
    let folder = tempfile::tempdir().unwrap();
    script(folder.path(), "claude", "");
    // A shell that greets first, as many people's do.
    let shell = r#"[ "$1 $2 $3" = "-l -i -c" ] || exit 1; echo Welcome; export PATH="$PWD:$PATH"; eval "$4""#;
    script(folder.path(), "shell", shell);
    let status = play("tools::reads_the_path").env("SHELL", folder.path().join("shell")).status().unwrap();
    assert!(status.success());
}

#[tokio::test]
#[ignore = "a part in the test above"]
async fn reads_the_path() {
    let tools = Tools::read().await;
    assert!(Harness::claude(&tools).is_ok());
}

#[test]
fn a_missing_tool_is_reported() {
    let folder = tempfile::tempdir().unwrap();
    let tools = Tools::new(folder.path());
    assert!(matches!(Harness::codex(&tools), Err(Error::NotInstalled("Codex"))));
}

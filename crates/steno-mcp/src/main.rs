//! An agent starts this and speaks MCP with it. `steno-mcp <socket>` asks another Steno than the one of this owner.
use std::{env, io, path::PathBuf};
use steno_mcp::{KEY, OTHER_KEY, SOCKET, ask, serve};

fn main() -> io::Result<()> {
    let home = || env::home_dir().unwrap_or_default().join("Library/Application Support/Steno").join(SOCKET);
    let socket = env::args_os().nth(1).map_or_else(home, PathBuf::from);
    let key = env::var(KEY).ok();
    serve(io::stdin().lock(), io::stdout().lock(), |asked| match &key {
        Some(key) => ask(&socket, key, asked),
        None => Err(OTHER_KEY.into()),
    })
}

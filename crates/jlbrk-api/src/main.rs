//! `jlbrk-api`: HTTP + WebSocket server that runs the arena and serves the web app.
//! The server arrives in Phase 2; until then this binary only validates config.

use jlbrk_core::config::Config;
use std::process::ExitCode;

fn main() -> ExitCode {
    let root = match std::env::current_dir()
        .map_err(|e| e.to_string())
        .and_then(|d| Config::find_root(&d).map_err(|e| e.to_string()))
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    match Config::load_validated(&root) {
        Ok(cfg) => {
            eprintln!(
                "jlbrk-api: config valid for cluster {}; the server is not built yet (Phase 2)",
                cfg.cluster_name()
            );
            ExitCode::from(2)
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}

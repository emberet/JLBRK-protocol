//! Cluster isolation at the real boot path (spec §9.1, Phase 6): the
//! `jlbrk-api` binary refuses to run a devnet database as mainnet-beta, by
//! environment override or by copying the file into a mainnet data dir.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use jlbrk_store::{Store, StoreIdentity};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &to.join(e.file_name()));
        } else {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

/// A root with the shipped config and a devnet database in data/devnet.
fn fixture() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(t.path().join("config")).unwrap();
    for f in ["arena.toml", "budget.toml", "prices.toml"] {
        std::fs::copy(
            repo().join("config").join(f),
            t.path().join("config").join(f),
        )
        .unwrap();
    }
    // The shipped devnet file, even on the live machine after the flip.
    std::fs::copy(
        jlbrk_core::config::Config::shipped_cluster_path(&repo()),
        t.path().join("config/cluster.toml"),
    )
    .unwrap();
    copy_dir(&repo().join("benchmarks"), &t.path().join("benchmarks"));
    copy_dir(&repo().join("seeds"), &t.path().join("seeds"));
    let db = t.path().join("data/devnet/arena.sqlite");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let s = Store::open(
        &db,
        &StoreIdentity {
            cluster: "devnet".into(),
            mint: String::new(),
        },
    )
    .unwrap();
    s.kv_put("marker", "devnet save").unwrap();
    drop(s);
    t
}

fn api(root: &Path, cluster: Option<&str>) -> Command {
    api_with(root, cluster, &["--demo"])
}

/// The binary with `--no-arena --port 0` plus `flags`, in a clean environment.
fn api_with(root: &Path, cluster: Option<&str>, flags: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_jlbrk-api"));
    c.env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("RUST_LOG", "info")
        .args(["--root"])
        .arg(root)
        .args(flags)
        .args(["--no-arena", "--port", "0"])
        .stdin(Stdio::null());
    if let Some(name) = cluster {
        c.env("JLBRK_CLUSTER", name);
    }
    c
}

fn refused(mut c: Command) -> String {
    let out = c.output().unwrap();
    assert!(!out.status.success(), "boot must be refused");
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn the_devnet_fixture_boots_as_devnet() {
    let t = fixture();
    let mut child = api(t.path(), None)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let out = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if line.contains("serving http://") {
                let _ = tx.send(line);
                return;
            }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(60);
    let served = rx.recv_timeout(deadline - Instant::now());
    child.kill().ok();
    child.wait().ok();
    let line = served.expect("the control fixture boots");
    assert!(line.contains("cluster devnet"), "{line}");
}

#[test]
fn jlbrk_cluster_mainnet_does_not_open_a_devnet_save() {
    let t = fixture();
    let msg = refused(api(t.path(), Some("mainnet-beta")));
    assert!(msg.contains("cluster.paths.data_dir"), "{msg}");
    // Nothing was created for mainnet and the devnet save is intact.
    assert!(!t.path().join("data/mainnet").exists());
    let s = Store::open(
        &t.path().join("data/devnet/arena.sqlite"),
        &StoreIdentity {
            cluster: "devnet".into(),
            mint: String::new(),
        },
    )
    .unwrap();
    assert_eq!(s.kv_get("marker").unwrap().as_deref(), Some("devnet save"));
}

/// Rewrites the fixture's active cluster file as a mainnet-beta profile.
fn make_mainnet(t: &tempfile::TempDir) {
    let cluster = std::fs::read_to_string(t.path().join("config/cluster.toml"))
        .unwrap()
        .replace("name = \"devnet\"", "name = \"mainnet-beta\"")
        .replace("data_dir = \"data/devnet\"", "data_dir = \"data/mainnet\"")
        .replace(
            "https://api.devnet.solana.com",
            "https://api.mainnet-beta.solana.com",
        )
        .replace(
            "wss://api.devnet.solana.com",
            "wss://api.mainnet-beta.solana.com",
        );
    std::fs::write(t.path().join("config/cluster.toml"), cluster).unwrap();
}

#[test]
fn a_devnet_save_copied_into_data_mainnet_is_refused() {
    let t = fixture();
    make_mainnet(&t);
    std::fs::create_dir_all(t.path().join("data/mainnet")).unwrap();
    std::fs::copy(
        t.path().join("data/devnet/arena.sqlite"),
        t.path().join("data/mainnet/arena.sqlite"),
    )
    .unwrap();
    // --launch passes the flag guard, so the store header is what refuses it.
    let msg = refused(api_with(t.path(), None, &["--launch"]));
    assert!(
        msg.contains(r#"belongs to cluster "devnet", not "mainnet-beta""#),
        "the store header refuses it: {msg}"
    );
}

#[test]
fn mainnet_refuses_demo_fast_and_a_run_without_launch() {
    let t = fixture();
    make_mainnet(&t);
    for (flags, want) in [
        (&["--demo", "--launch"][..], "--demo"),
        (&["--launch", "--fast"][..], "--fast"),
        (&[][..], "--launch"),
    ] {
        let msg = refused(api_with(t.path(), None, flags));
        assert!(msg.contains(want), "{flags:?}: {msg}");
    }
    // Refused before the store opened: no mainnet database was created.
    assert!(!t.path().join("data/mainnet/arena.sqlite").exists());
}

#[cfg(unix)]
#[test]
fn sigterm_stops_the_server_cleanly() {
    let t = fixture();
    let mut child = api(t.path(), None)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let out = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if line.contains("serving http://") {
                let _ = tx.send(());
            }
        }
    });
    rx.recv_timeout(Duration::from_secs(60))
        .expect("the fixture boots");
    let sent = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "SIGTERM is a clean stop: {status}");
            break;
        }
        if Instant::now() > deadline {
            child.kill().ok();
            panic!("the server did not stop on SIGTERM");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

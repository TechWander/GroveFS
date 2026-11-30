//! Integration coverage for `grovefs mcp` on a **treedb** deployment
//! (`--meta-store treedb://host:port[,…]`). The MCP governance entrance used to
//! refuse this backend outright (`refuse_treedb_store`); it now folds the two
//! roles of a treedb run into one `ControlStore` — definitions, keys and audit
//! stay in the LOCAL SQLite under `--meta-dir`, while the view TREES resolve
//! from the engine — exactly mirroring what a `meta-server --meta-store
//! treedb://…` does (`rt.control` = a `FileControlStore::with_engine_trees`
//! for the def plane, the `physical_tree_*` free functions for the trees).
//!
//! Two layers:
//! - `store_routes_treedb_backend_split` needs NO engine: it proves the routing
//!   and the honest backend labels (control == "sqlite", trees == "treedb"), so
//!   the default host stays GREEN with the feature on and no cluster.
//! - `engine_tools_roundtrip_over_treedb` self-skips when no engine answers the
//!   store URI (the convention of `tests/import_treedb.rs`), and otherwise walks
//!   the real tool paths: `list_physical`/`has_physical` hit the engine,
//!   `open_ro_view` opens an engine tree read-only, and the `.layout` def plane
//!   round-trips locally.
//!
//! Override the endpoints with `TREEDB_TEST_URI`. Gated on `treedb` because
//! every engine path reaches `grovefs::treedb_store`, which the default profile
//! does not compile.

#![cfg(feature = "treedb")]

use grovefs::mcp::{control_store_for, control_store_for_mcp, list_views, view_tree, TreeTarget};
use grovefs::meta::ROOT_INO;
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

const DEFAULT_URI: &str = "treedb://127.0.0.1:7777,127.0.0.1:7778";

fn test_uri() -> String {
    std::env::var("TREEDB_TEST_URI").unwrap_or_else(|_| DEFAULT_URI.to_string())
}

/// A short, unique BASE view name (engine view names must stay compact).
fn fresh_view(tag: &str) -> String {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("{tag}{:x}{:x}", pid & 0xffff, nanos)
}

fn temp_base() -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!(
        "gfmcp-treedb-{:x}-{:x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// The control plane reports the local-file backend while naming the engine for
/// its trees — the split every `list_views` JSON line surfaces. No engine must
/// answer for this: `control_store_for` only parses the address set (no I/O).
#[test]
fn store_routes_treedb_backend_split() {
    let base = temp_base();
    let store = control_store_for(&base, Some(&test_uri()))
        .expect("a treedb build must accept a treedb:// --meta-store for mcp");
    assert_eq!(
        store.backend(),
        "sqlite",
        "the CONTROL plane of a treedb run is the local SQLite, matching the server"
    );
    assert_eq!(
        store.tree_backend(),
        "treedb",
        "the TREES live in the engine — that is the field a listing must show"
    );
    let d = store.describe();
    assert!(d.contains("treedb engine"), "describe names the engine: {d}");
    // `tree_home_rel` has no base-relative answer for an engine tree.
    assert_eq!(store.tree_home_rel("anything"), "");
    let _ = std::fs::remove_dir_all(&base);
}

/// Deployment shape 6 wiring: a `treedb://` store plus a `--control-plane
/// postgres://…` folds into ONE store whose DEF plane is PostgreSQL (so
/// `backend()` == "postgres", matching a meta-server running the same split)
/// while the TREE plane stays the engine (`tree_backend()` == "treedb"). Only
/// construction and the def plane are exercised — neither contacts the engine —
/// so this self-skips when no PostgreSQL answers (the `tests/pg_*.rs` probe).
#[test]
fn shape6_folds_pg_defplane_over_treedb_trees() {
    let Some(pg) = test_pg_uri() else {
        eprintln!("SKIP mcp_treedb/shape6: no PostgreSQL reachable");
        return;
    };
    let base = temp_base();
    let engine = "treedb://127.0.0.1:7777"; // never reached by construction/defs
    let store = control_store_for_mcp(&base, Some(engine), Some(&pg))
        .expect("a treedb store with a PG control plane must fold to the shape-6 store");
    assert_eq!(
        store.backend(),
        "postgres",
        "the def plane follows the shared control plane"
    );
    assert_eq!(store.tree_backend(), "treedb", "the tree plane stays the engine");
    let d = store.describe();
    assert!(d.contains("PostgreSQL control plane"), "{d}");
    assert!(d.contains("treedb engine"), "{d}");
    // The def plane is genuinely PG: a definition round-trips through the shared
    // schema without ever opening an engine tree.
    store.put_def("shape6_probe", "base anything\nonly /x\n").unwrap();
    assert_eq!(
        store.get_def_raw("shape6_probe").unwrap().as_deref(),
        Some("base anything\nonly /x\n")
    );
    assert!(store.remove_def("shape6_probe").unwrap());
    let _ = std::fs::remove_dir_all(&base);
}

/// A PostgreSQL this machine can reach, or `None` (→ self-skip), matching the
/// probe convention of the `tests/pg_*.rs` suites.
fn test_pg_uri() -> Option<String> {
    if let Ok(u) = std::env::var("GROVEFS_PG_TEST_URI") {
        if !u.trim().is_empty() {
            return Some(u);
        }
    }
    for port in [5432u16, 5433] {
        let addr = format!("127.0.0.1:{port}").parse().ok()?;
        if TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok() {
            return Some(format!("postgres://grove:grovepw@127.0.0.1:{port}/grovefs"));
        }
    }
    None
}

/// The real tool paths against a live engine, self-skipping without one.
#[test]
fn engine_tools_roundtrip_over_treedb() {
    let uri = test_uri();
    let addrs = match grovefs::treedb_store::parse_addrs(&uri) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("SKIP mcp_treedb: bad store uri: {e}");
            return;
        }
    };
    // Reachability: one engine-wide listing round-trip. A dev box without the
    // cluster skips rather than fails (mirrors `import_treedb`).
    if let Err(e) = grovefs::treedb_store::list_views_all(&addrs) {
        eprintln!("SKIP mcp_treedb: no reachable engine at {uri}: {e}");
        return;
    }

    let base = temp_base();
    let view = fresh_view("mv");
    let lens = format!("lens_{}", fresh_view("l"));
    // Seed a fresh EMPTY BASE view the way `view create` does, on the instance
    // the placement plan routes the name to.
    let addr = grovefs::treedb_store::plan_placement(&addrs, &view).addr;
    let seeded = match grovefs::treedb_store::TreedbStore::open(&addr, &view, false) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("SKIP mcp_treedb: cannot seed engine view: {e}");
            return;
        }
    };
    drop(seeded);

    let store = match control_store_for(&base, Some(&uri)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("FAIL mcp_treedb: control_store_for rejected the uri: {e}");
            let _ = grovefs::treedb_store::TreedbStore::drop_view(&addr, &view);
            panic!("control_store_for must accept a treedb uri on a reachable engine");
        }
    };

    // --- physical tree enumeration comes from the engine, not a local scan ---
    let phys = store.list_physical().expect("list_physical via engine");
    assert!(
        phys.contains(&view),
        "the seeded engine view must appear in list_physical; got {phys:?}"
    );
    assert!(store.has_physical(&view).unwrap(), "has_physical → engine");
    let ghost = fresh_view("gone");
    assert!(
        !store.has_physical(&ghost).unwrap(),
        "an absent name is not physical (no phantom minting)"
    );

    // --- open_ro_view reads the engine tree, never creates one ---
    let provider = store
        .open_ro_view(&view)
        .expect("open_ro_view must open the engine tree read-only");
    // A freshly created base has only the root → an empty top-level listing.
    assert!(
        provider.readdir(ROOT_INO).is_empty(),
        "a fresh base lists empty"
    );
    assert!(
        store.open_ro_view(&ghost).is_err(),
        "probing a missing name must error, not mint a phantom engine view"
    );
    // No local db file to miss → the pre-flight note stays silent (PG parity).
    assert!(store.base_tree_missing_note(&view).unwrap().is_none());

    // --- the list_view_tree tool path (physical render) ---
    let t = view_tree(&*store, TreeTarget::Existing(&view), None, 0, 0)
        .expect("view_tree over an engine physical view");
    assert_eq!(t.kind, "physical");
    assert_eq!(t.rendered_from, view);

    // --- the def plane is the LOCAL files: write a lens over the engine base ---
    store
        .put_def(&lens, &format!("base {view}\nhide /nothing\n"))
        .expect("a derived def lands as a local .layout slot");
    assert!(store.has_def(&lens).unwrap(), "the def is readable back locally");
    let sv = list_views(&*store).expect("list_views");
    assert!(sv.physical.contains(&view), "physical from the engine");
    assert!(
        sv.defined.iter().any(|e| e.name == lens),
        "defined from the local def plane"
    );
    // The derived tool path renders the engine base THROUGH the local lens.
    let d = view_tree(&*store, TreeTarget::Existing(&lens), None, 0, 0)
        .expect("view_tree over a derived lens of an engine base");
    assert_eq!(d.kind, "derived");
    assert_eq!(d.rendered_from, view);
    // An unpublished preview (simulate) also resolves its base from the engine.
    let sim = view_tree(
        &*store,
        TreeTarget::Simulate {
            base: &view,
            rules: "hide /nothing\n",
        },
        None,
        0,
        0,
    )
    .expect("preview_rules-style simulate over an engine base");
    assert_eq!(sim.kind, "simulated");

    // --- cleanup: local def first, then the engine tree ---
    assert!(store.remove_def(&lens).unwrap(), "the def slot is removed");
    if let Ok(Some(home)) = grovefs::treedb_store::find_tree_home(&addrs, &view) {
        let _ = grovefs::treedb_store::TreedbStore::drop_view(&home, &view);
    }
    let _ = std::fs::remove_dir_all(&base);
}

//! The PG metadata store's POSIX record locks must obey BYTE-RANGE semantics,
//! the same contract `tests/locks.rs` pins for the SQLite engine.
//!
//! Both stores previously answered `F_UNLCK` (and a same-owner conversion) with
//! `DELETE ... WHERE l_start<=e AND l_end>=s` — a predicate that matches on
//! *overlap*. Unlocking `[40, 59]` of a lock held over `[0, 99]` therefore
//! deleted the whole row, so the owner silently gave up exclusion on 80 bytes it
//! never unlocked. The fix re-materialises each flank (`[l_start, s-1]` and
//! `[e+1, l_end]`, same owner/type/pid/lease) before the delete; the flanks
//! cannot be caught by it, since a head ends below `s` and a tail starts above
//! `e`.
//!
//! Self-skips when no PG answers, matching `tests/pg_ssi.rs`. The URI defaults
//! to that file's `127.0.0.1:5432/grovefs` and may be overridden with
//! `GROVEFS_PG_URI` (the port matters here: the suite is only meaningful when it
//! actually runs).

use grovefs::meta::{LockType, ROOT_INO};
use grovefs::pg_store::PgEngine;
use std::net::TcpStream;
use std::time::Duration;

const DEFAULT_URI: &str = "postgres://grove:grovepw@127.0.0.1:5432/grovefs";
const WHOLE: u64 = u64::MAX;
const S: u64 = 1;

/// The URI to test against, and whether something answers its host:port.
fn pg() -> Option<String> {
    let uri = std::env::var("GROVEFS_PG_URI").unwrap_or_else(|_| DEFAULT_URI.to_string());
    let rest = uri.split("://").nth(1)?;
    let hostport = rest.rsplit('@').next()?;
    let hostport = hostport.split('/').next()?;
    let (host, port) = hostport.split_once(':').unwrap_or((hostport, "5432"));
    TcpStream::connect_timeout(
        &format!("{host}:{port}").parse().ok()?,
        Duration::from_millis(400),
    )
    .is_ok()
    .then_some(uri)
}

/// Unique schema name per run (`schema_for` rejects > 25 bytes).
fn fresh_view(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("{tag}{}{:06}", std::process::id() % 10000, nanos % 1000000)
}

fn open(uri: &str, tag: &str) -> PgEngine {
    PgEngine::open(uri, &fresh_view(tag), false).expect("open PG engine")
}

#[test]
fn pg_unlocking_a_middle_range_keeps_the_flanks_locked() {
    let Some(uri) = pg() else {
        eprintln!("SKIP pg_locks: no PostgreSQL answering {DEFAULT_URI} (set GROVEFS_PG_URI)");
        return;
    };
    let e = open(&uri, "lk1");
    e.lock_op(ROOT_INO, 1, 0, 99, LockType::Write, 51, S).unwrap();
    assert!(e
        .lock_op(ROOT_INO, 1, 40, 59, LockType::Unlock, 0, S)
        .unwrap()
        .is_none());

    // The cut happened: the middle is free for another owner.
    assert!(e
        .lock_op(ROOT_INO, 2, 40, 59, LockType::Write, 52, S)
        .unwrap()
        .is_none());
    // And the flanks survived it, still attributed to the original holder.
    let l = e
        .lock_op(ROOT_INO, 3, 0, 10, LockType::Read, 53, S)
        .unwrap()
        .expect("[0,39] must still be locked");
    assert_eq!(l.pid, 51);
    let r = e
        .lock_op(ROOT_INO, 3, 90, 120, LockType::Read, 53, S)
        .unwrap()
        .expect("[60,99] must still be locked");
    assert_eq!(r.pid, 51);
}

#[test]
fn pg_converting_a_middle_range_keeps_the_flanks() {
    let Some(uri) = pg() else {
        eprintln!("SKIP pg_locks: no PostgreSQL answering {DEFAULT_URI} (set GROVEFS_PG_URI)");
        return;
    };
    let e = open(&uri, "lk2");
    e.lock_op(ROOT_INO, 9, 0, 99, LockType::Read, 91, S).unwrap();
    assert!(e
        .lock_op(ROOT_INO, 9, 40, 59, LockType::Write, 91, S)
        .unwrap()
        .is_none());

    // Middle converted to WRITE: a reader is now blocked there.
    assert!(e
        .lock_op(ROOT_INO, 10, 45, 50, LockType::Read, 92, S)
        .unwrap()
        .is_some());
    // Flanks stayed READ: a writer is denied, a reader is not. That asymmetry
    // is what shows the remainder kept its TYPE rather than being rewritten as
    // whatever the converting call carried.
    assert!(e
        .lock_op(ROOT_INO, 10, 0, 20, LockType::Write, 92, S)
        .unwrap()
        .is_some());
    assert!(e
        .lock_op(ROOT_INO, 10, 0, 20, LockType::Read, 92, S)
        .unwrap()
        .is_none());
    assert!(e
        .lock_op(ROOT_INO, 10, 80, 99, LockType::Write, 92, S)
        .unwrap()
        .is_some());
}

#[test]
fn pg_whole_file_unlock_still_clears_everything() {
    // The degenerate `flock(2)` shape (`[0, u64::MAX)` clamped to i64::MAX) must
    // not leave phantom remainders behind: `s == 0` and `e == i64::MAX` bound
    // both cuts, so nothing is re-inserted.
    let Some(uri) = pg() else {
        eprintln!("SKIP pg_locks: no PostgreSQL answering {DEFAULT_URI} (set GROVEFS_PG_URI)");
        return;
    };
    let e = open(&uri, "lk3");
    e.lock_op(ROOT_INO, 4, 10, 90, LockType::Write, 61, S).unwrap();
    e.lock_op(ROOT_INO, 4, 0, WHOLE, LockType::Unlock, 0, S).unwrap();
    assert!(
        e.get_lock(ROOT_INO, 5, 10, 90, LockType::Read).is_none(),
        "a whole-file unlock must leave no row that still blocks [10,90]"
    );
}

/// `F_GETLK` on a PG-backed mount. The query bound its "do I want a write?" flag
/// as a `bool` against a parameter declared `$6::bigint`, so `to_sql` refused it
/// and EVERY call failed — with `.ok()` above it, a broken query looked exactly
/// like an empty lock table. `fcntl(F_GETLK)` therefore reported
/// `F_UNLCK` for a range another process demonstrably held.
#[test]
fn pg_get_lock_names_the_holder_instead_of_an_empty_range() {
    let Some(uri) = pg() else {
        eprintln!("SKIP pg_locks: no PostgreSQL answering {DEFAULT_URI} (set GROVEFS_PG_URI)");
        return;
    };
    let e = open(&uri, "lk4");
    e.lock_op(ROOT_INO, 1, 10, 20, LockType::Write, 71, S)
        .unwrap();

    // A writer asking over the held range is told who blocks it, and where.
    let c = e
        .get_lock(ROOT_INO, 2, 15, 25, LockType::Write)
        .expect("a write held over [10,20] must be reported to another writer");
    assert_eq!((c.start, c.end), (10, 20));
    assert_eq!((c.ty, c.pid), (LockType::Write, 71));

    // A reader is blocked by that write too, and sees the SAME holder.
    let c = e
        .get_lock(ROOT_INO, 3, 15, 25, LockType::Read)
        .expect("a write also blocks a reader's query");
    assert_eq!(c.pid, 71);

    // Control: nobody holds [100,110], so the honest answer stays "free" — this
    // is what makes the two expects above evidence rather than an always-RED.
    assert!(e.get_lock(ROOT_INO, 4, 100, 110, LockType::Read).is_none());
    // And a READ holder is invisible to a reader's query but visible to a writer's.
    e.lock_op(ROOT_INO, 5, 200, 210, LockType::Read, 75, S)
        .unwrap();
    assert!(e
        .get_lock(ROOT_INO, 6, 205, 206, LockType::Read)
        .is_none());
    assert!(e
        .get_lock(ROOT_INO, 6, 205, 206, LockType::Write)
        .is_some());
}

//! Local-disk implementation of [`StorageBackend`].
//!
//! Design notes for high efficiency:
//! - One object == one file under `<root>/blocks/<bucket>/<key>`. Objects fan
//!   out over a FIXED 256-bucket prefix table (FNV-1a of the key), so a single
//!   storage root scales to tens of millions of objects while every directory
//!   stays small: path resolution remains O(1) (two joins, no scanning) and no
//!   htree/B+tree directory ever degrades to backup-hostile entry counts.
//!   Buckets are precreated at startup, so the hot path pays no mkdir.
//! - We cache one open handle per key so repeated read/write on the same hot
//!   file never re-open. The cache is BOUNDED (see [`fd_limit_default`]): once
//!   it fills, the coldest entries are dropped in batches, so a long-running
//!   server never trips `EMFILE` no matter how many distinct objects it has
//!   touched. Handles are `Arc`-shared, so an entry evicted while an op is in
//!   flight keeps its fd open until that op finishes — dropping the raw fd out
//!   from under a `pread`/`pwrite` would let the number be reused by another
//!   object and silently corrupt it.
//! - Locks are striping-free here because fuser already parallelizes across
//!   objects; the RwLock only guards the map.
//! - IO uses `pread`/`pwrite` (positional, no `lseek`), so concurrent offsets
//!   on the same fd are safe and race-free.
//! - `fsync` uses `fdatasync` semantics via `fsync` on the fd.

use super::{FsStat, Imported, ObjectPage, ObjectRow, StorageBackend};
use crate::stats;
use libc::{fstat, fsync, ftruncate, pread, pwrite, statvfs};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// Bucket fan-out factor. Fixed forever: the value is baked into every
/// object's on-disk location, so changing it would orphan existing placements.
const BUCKETS: u64 = 256;

/// FNV-1a over the key bytes, reduced to a two-hex-digit bucket name.
/// Deterministic and process-independent, and it mixes ALL key bytes — keys
/// share long prefixes (`s2:16777216:<uuid>` for stripe layout, `<uuid>#<chunk>`
/// for chunk objects), so slicing the first two chars would correlate the
/// bucket choice with that shared prefix and put one object's chunks (or one
/// layout's objects) in the same bucket. Bucket names are two lowercase hex
/// digits, the same alphabet a uuid prefix uses.
fn bucket_hex(key: &str) -> [u8; 2] {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    let v = (h % BUCKETS) as u8;
    [hex_digit(v >> 4), hex_digit(v & 0x0f)]
}

fn hex_digit(n: u8) -> u8 {
    debug_assert!(n < 16);
    if n < 10 {
        b'0' + n
    } else {
        b'a' + (n - 10)
    }
}

/// Two-hex-digit bucket name for index `b` (0..BUCKETS), matching the
/// alphabet [`bucket_hex`] produces for keys that hash to `b`.
fn hex_pair(b: u64) -> [u8; 2] {
    let v = b as u8;
    [hex_digit(v >> 4), hex_digit(v & 0x0f)]
}

/// Smallest cache we will ever configure: below this every op re-opens and the
/// cache stops earning its keep.
const FD_LIMIT_MIN: usize = 64;

/// Cached entry count a single process may hold across ALL of its local roots.
///
/// Derived from the soft `RLIMIT_NOFILE` instead of a fixed number: the cap's
/// whole job is to stay comfortably below the limit that would make `open`
/// fail, and the deployment unit sets that limit (`LimitNOFILE=65536` ships
/// with the systemd examples). Three quarters of it, minus a reserve for the
/// listener sockets, logs and any transient opens, leaves a usable cache while
/// keeping a real margin.
pub(crate) fn fd_limit_default() -> usize {
    let mut rl: libc::rlimit = unsafe { std::mem::zeroed() };
    let soft = if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) } == 0 {
        rl.rlim_cur as usize
    } else {
        // No rlimit to read: assume the classic 1024 rather than caching
        // unbounded and dying at the first big directory walk.
        1024
    };
    (soft * 3 / 4).saturating_sub(256).max(FD_LIMIT_MIN)
}

/// One open object handle plus its recency stamp.
pub(crate) struct CachedFd {
    file: File,
    /// Monotonic access stamp from [`LocalBackend::tick`]; compared only with
    /// other stamps, never with wall time.
    last: AtomicU64,
}

pub struct LocalBackend {
    root: PathBuf,
    /// key -> open handle, bounded by `fd_limit` entries and trimmed coldest
    /// first when it overflows.
    fds: RwLock<HashMap<String, Arc<CachedFd>>>,
    /// Monotonic recency clock for the fd cache (one relaxed fetch_add per op).
    tick: AtomicU64,
    /// Upper bound on cached handles before a trim is triggered.
    fd_limit: usize,
    dirty_marker: AtomicBool,
}

impl LocalBackend {
    pub fn new(root: &Path) -> io::Result<Self> {
        Self::with_fd_limit(root, fd_limit_default())
    }

    /// Open `root` with an explicit fd-cache bound. The multi-root node uses
    /// this to split ONE process-wide budget across its disks, so `n` roots do
    /// not each assume they own `RLIMIT_NOFILE`.
    pub fn with_fd_limit(root: &Path, fd_limit: usize) -> io::Result<Self> {
        let blocks = root.join("blocks");
        fs::create_dir_all(&blocks)?;
        // Precreate the whole fixed bucket table so the hot path never mkdirs.
        // 256 mkdirs once at startup is milliseconds; failures (existing dirs)
        // are irrelevant.
        for b in 0..BUCKETS {
            let mut name = [0u8; 2];
            name.copy_from_slice(&hex_pair(b));
            let _ = fs::create_dir(blocks.join(std::str::from_utf8(&name).unwrap()));
        }
        Ok(Self {
            root: root.to_path_buf(),
            fds: RwLock::new(HashMap::new()),
            tick: AtomicU64::new(0),
            fd_limit: fd_limit.max(FD_LIMIT_MIN),
            dirty_marker: AtomicBool::new(false),
        })
    }

    /// Next recency stamp. Relaxed is enough: the stamps only order entries
    /// against each other, and a slightly stale ordering under a race just
    /// picks a marginally less cold victim.
    fn next_tick(&self) -> u64 {
        self.tick.fetch_add(1, Ordering::Relaxed)
    }

    /// Where a key is (or would be) stored under the fan-out layout.
    fn bucket_path(&self, key: &str) -> PathBuf {
        let hex = bucket_hex(key);
        let name = std::str::from_utf8(&hex).unwrap();
        self.root.join("blocks").join(name).join(key)
    }

    /// An object's on-disk location: its fan-out bucket. Public so tests and
    /// on-disk diagnostics resolve the same path the IO path uses.
    pub fn object_path(&self, key: &str) -> PathBuf {
        self.bucket_path(key)
    }

    /// [`Self::bucket_path`] behind the key contract: the joined path, or
    /// `EINVAL` for a key that is not a single bucket component.
    ///
    /// This is the only place the IO path turns a key into a path, so it is where
    /// the shape rule ([`super::is_object_key`]) has to bite: `join` honours an
    /// absolute operand by dropping the root and `..` by going up, so one such key
    /// read from `node.data_ref` or off the wire would name a file outside this
    /// storage root. Every method below reaches the disk through here.
    fn checked_path(&self, key: &str) -> io::Result<PathBuf> {
        if !super::is_object_key(key) {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        Ok(self.bucket_path(key))
    }

    /// Return the cached handle for `key`, opening the file if needed.
    ///
    /// The returned `Arc` pins the fd for the caller's whole operation; the
    /// entry may be evicted from the map meanwhile (that is the point of the
    /// bound), but the close only happens when the last clone drops.
    fn fd(&self, key: &str, create: bool) -> io::Result<Arc<CachedFd>> {
        // Fast path: read lock only.
        if let Some(entry) = self.fds.read().get(key) {
            entry.last.store(self.next_tick(), Ordering::Relaxed);
            return Ok(entry.clone());
        }
        // Miss: open without holding any of our own locks. Creation is a single
        // `O_CREAT` open rather than a probe-then-create pair, and it is NOT
        // serialized: two threads racing on the same brand-new key just get two
        // handles to one inode, and `or_insert` below keeps only the first while
        // the loser's handle closes as its `Arc` drops. Nothing in the write
        // path depends on a file position, so either handle is usable.
        let bucket = self.checked_path(key)?;
        let mut opts = OpenOptions::new();
        opts.read(true).write(true);
        // Never resolve through a symlink: an object is a regular file this
        // backend created, and a link planted in a bucket directory would
        // otherwise redirect every read and write (and the `O_CREAT` of a new one)
        // to whatever the storage process may open outside the root.
        opts.custom_flags(libc::O_NOFOLLOW);
        if create {
            opts.create(true);
        }
        let file = match opts.open(&bucket) {
            Ok(f) => f,
            // The bucket table is precreated at startup, so this is the
            // "someone pruned a bucket" case rather than the hot path.
            Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
                if let Some(d) = bucket.parent() {
                    fs::create_dir_all(d)?;
                }
                opts.open(&bucket)?
            }
            // Missing and not creating: return the real OS error, which carries
            // `raw_os_error() == ENOENT` (a synthesized NotFound would degrade to
            // EIO over the remote wire and break the striped size probe).
            Err(e) => return Err(e),
        };
        let fresh = Arc::new(CachedFd {
            file,
            last: AtomicU64::new(self.next_tick()),
        });
        let entry = {
            let mut map = self.fds.write();
            let entry = map.entry(key.to_string()).or_insert(fresh).clone();
            if map.len() > self.fd_limit {
                trim_coldest(&mut map, self.fd_limit);
            }
            entry
        };
        Ok(entry)
    }

    #[cfg(test)]
    fn cached_fds(&self) -> usize {
        self.fds.read().len()
    }

    fn stat_len(fd: i32) -> io::Result<u64> {
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        let rc = unsafe { fstat(fd, &mut st as *mut _ as *mut libc::stat) };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(st.st_size as u64)
    }
}

/// Drop the coldest entries until the cache is back under `limit`, trimming to
/// 7/8 of it so the O(n log n) scan is amortised over `limit/8` inserts instead
/// of running on every single one. Eviction only removes the map entry: any op
/// already holding the `Arc` keeps the fd usable until it finishes.
fn trim_coldest(map: &mut HashMap<String, Arc<CachedFd>>, limit: usize) {
    let target = limit - limit / 8;
    let excess = map.len().saturating_sub(target);
    if excess == 0 {
        return;
    }
    let mut stamps: Vec<(u64, String)> = map
        .iter()
        .map(|(k, e)| (e.last.load(Ordering::Relaxed), k.clone()))
        .collect();
    stamps.sort_unstable_by_key(|(stamp, _)| *stamp);
    for (_, key) in stamps.into_iter().take(excess) {
        map.remove(&key);
    }
}

impl StorageBackend for LocalBackend {
    fn create(&self, key: &str) -> io::Result<()> {
        self.fd(key, true)?;
        Ok(())
    }

    fn read(&self, key: &str, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        let _t = stats::start(stats::Stage::IoLocalRead);
        let entry = self.fd(key, false)?;
        let fd = entry.file.as_raw_fd();
        // pread naturally returns fewer bytes at EOF, so no fstat needed.
        let mut buf = vec![0u8; len];
        let n = unsafe {
            pread(
                fd,
                buf.as_mut_ptr() as *mut c_void,
                len,
                offset as libc::off_t,
            )
        };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        buf.truncate(n as usize);
        Ok(buf)
    }

    fn write(&self, key: &str, offset: u64, data: &[u8]) -> io::Result<usize> {
        let _t = stats::start(stats::Stage::IoLocalWrite);
        let entry = self.fd(key, true)?;
        let fd = entry.file.as_raw_fd();
        let mut done = 0usize;
        while done < data.len() {
            let n = unsafe {
                pwrite(
                    fd,
                    data[done..].as_ptr() as *const c_void,
                    data.len() - done,
                    (offset + done as u64) as libc::off_t,
                )
            };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e);
            }
            done += n as usize;
        }
        self.dirty_marker.store(true, Ordering::Relaxed);
        Ok(done)
    }

    fn len(&self, key: &str) -> io::Result<u64> {
        let _t = stats::start(stats::Stage::IoLocalLen);
        let entry = self.fd(key, false)?;
        Self::stat_len(entry.file.as_raw_fd())
    }

    fn fsync(&self, key: &str) -> io::Result<()> {
        let entry = self.fd(key, false)?;
        if unsafe { fsync(entry.file.as_raw_fd()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        self.dirty_marker.store(false, Ordering::Relaxed);
        Ok(())
    }

    fn truncate(&self, key: &str, new_len: u64) -> io::Result<()> {
        let entry = self.fd(key, true)?;
        if unsafe { ftruncate(entry.file.as_raw_fd(), new_len as libc::off_t) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        // Drop the cached handle first, then unlink the bucket file. The close
        // itself is deferred to whichever op last held the Arc: closing the fd
        // underneath a live pread/pwrite would let the number be recycled by an
        // unrelated object.
        let _ = self.fds.write().remove(key);
        let path = self.checked_path(key)?;
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    fn import_at(&self, key: &str, src: &Path) -> io::Result<Imported> {
        let dst = self.checked_path(key)?;
        if let Some(d) = dst.parent() {
            fs::create_dir_all(d)?;
        }
        // Zero-copy fast path: a hard link shares the source's inode, so the
        // object costs no extra bytes and reads/writes through EITHER path see
        // the same live data. `remove()` (GC) then only unlinks the blocks/
        // path — the source path survives until its own last link goes, which
        // is exactly the "importing must not destroy the dataset" guarantee.
        if fs::hard_link(src, &dst).is_ok() {
            return Ok(Imported::Hardlinked);
        }
        // Cross-device, filesystems forbidding links, or source already being
        // a link we may not duplicate: fall back to streaming a copy.
        let mut file = fs::File::open(src)?;
        let mut out = fs::File::create(&dst)?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = std::io::Read::read(&mut file, &mut buf)?;
            if n == 0 {
                break;
            }
            std::io::Write::write_all(&mut out, &buf[..n])?;
        }
        // Durably land the bytes before the object is registered as imported:
        // an interrupted copy otherwise leaves a short object that the metadata
        // side would still point `data_ref` at (the hard-link path shares the
        // source inode and needs no flush).
        out.sync_all()?;
        Ok(Imported::Copied)
    }

    fn list_objects(&self, cursor: Option<&str>, limit: usize) -> io::Result<ObjectPage> {
        let limit = limit.clamp(1, super::LIST_LIMIT_MAX);
        // Cursor = "<bucket hex>\t<last key>". The bucket is the OUTER loop on
        // purpose: a key's bucket is a HASH of the key, not an ordering, so
        // walking bucket indices 0..256 is the only order in which every object
        // can be visited exactly once without holding a directory listing across
        // pages. Within one bucket the names do have a total order, and the
        // cursor names the last row already returned, so a delete cannot make a
        // key come back twice and a create cannot make the walk skip one.
        let (mut bucket, mut after) = match cursor {
            None => (0u64, String::new()),
            Some(c) => {
                let bad = || {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "list_objects: malformed cursor",
                    )
                };
                let (b, k) = c.split_once('\t').ok_or_else(bad)?;
                let b = u64::from_str_radix(b, 16).map_err(|_| bad())?;
                if b >= BUCKETS {
                    return Err(bad());
                }
                (b, k.to_string())
            }
        };
        let blocks = self.root.join("blocks");
        let mut rows = Vec::with_capacity(limit.min(1024));
        let mut next = None;
        'buckets: while bucket < BUCKETS {
            let dir = blocks.join(std::str::from_utf8(&hex_pair(bucket)).expect("ASCII buckets"));
            let mut names: Vec<String> = match fs::read_dir(&dir) {
                Ok(rd) => rd
                    .flatten()
                    .filter_map(|e| e.file_name().to_str().map(str::to_string))
                    .filter(|n| n.as_str() > after.as_str())
                    .collect(),
                // A bucket directory that is already gone holds no objects; the
                // walk continues rather than failing an audit over one missing
                // directory.
                Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
                Err(e) => return Err(e),
            };
            names.sort();
            for name in names {
                let path = dir.join(&name);
                let md = match fs::symlink_metadata(&path) {
                    Ok(m) => m,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                };
                // Only a regular file is an object: the local `gc` scanner skips
                // a symlink or a stray directory for the same reason — a key it
                // cannot own bytes under is never reported as reclaimable.
                if !md.is_file() {
                    continue;
                }
                rows.push(ObjectRow {
                    key: name.clone(),
                    size: md.len(),
                    mtime_secs: md
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0),
                });
                if rows.len() == limit {
                    next = Some(format!("{bucket:02x}\t{name}"));
                    break 'buckets;
                }
            }
            bucket += 1;
            after.clear();
        }
        Ok(ObjectPage { rows, next })
    }

    // `FsStat` stores everything as u64, but `struct statvfs` declares these members
    // as `c_ulong` / `fs*cnt_t`, which are 32 bit on armv7 and 64 bit on x86_64. The
    // casts below are therefore no-ops on a 64-bit host and load-bearing on a 32-bit
    // one, so `clippy::unnecessary_cast` is silenced for this function only (it would
    // fire on every field there, and dropping the casts breaks the 32-bit build).
    #[allow(clippy::unnecessary_cast)]
    fn statvfs(&self) -> io::Result<FsStat> {
        let croot = std::ffi::CString::new(self.root.as_os_str().as_encoded_bytes())
            .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
        let mut sv: statvfs = unsafe { std::mem::zeroed() };
        if unsafe { statvfs(croot.as_ptr(), &mut sv as *mut _) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(FsStat {
            tblocks: sv.f_blocks as u64,
            bfree: sv.f_bfree as u64,
            bavail: sv.f_bavail as u64,
            files: sv.f_files as u64,
            ffree: sv.f_ffree as u64,
            bsize: sv.f_bsize as u64,
            namemax: sv.f_namemax as u32,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("grovefs_local_{}_{}", std::process::id(), tag));
        let _ = fs::remove_dir_all(&p);
        p
    }

    /// The FUSE layer defers object materialization to the first write
    /// (`create`/`mknod` only reserve a key), so this is the backend contract it
    /// stands on: a key nobody wrote is ABSENT — not a zero-length file — and the
    /// first write or truncate MATERIALIZES it. `remove` must survive the other
    /// order (a name that is dropped before its bytes ever existed).
    #[test]
    fn absent_object_materializes_on_first_write_or_truncate() {
        let root = tmp_root("deferred");
        let be = LocalBackend::new(&root).unwrap();
        let blocks = root.join("blocks");
        let files = || {
            fs::read_dir(&blocks)
                .unwrap()
                .filter_map(|d| fs::read_dir(d.ok()?.path()).ok())
                .flatten()
                .count()
        };

        let k = be.new_key("d3f7a2c0-0000-4000-8000-00000000d0d0");
        assert_eq!(be.len(&k).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(
            be.read(&k, 0, 16).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(be.fsync(&k).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(files(), 0, "a reserved key must leave no file behind");

        be.write(&k, 0, b"abc").unwrap();
        assert_eq!(be.len(&k).unwrap(), 3);
        assert_eq!(be.read(&k, 0, 16).unwrap(), b"abc");
        assert_eq!(files(), 1, "the first write materializes exactly one file");

        // Truncate is the other materializer: extending a never-written key must
        // produce real zero bytes, not silently stay absent.
        let k2 = be.new_key("d3f7a2c0-0000-4000-8000-00000000d0d1");
        be.truncate(&k2, 4096).unwrap();
        assert_eq!(be.len(&k2).unwrap(), 4096);
        assert!(be.read(&k2, 0, 8).unwrap().iter().all(|b| *b == 0));

        // Unlink of a name whose bytes never existed is a successful no-op.
        let k3 = be.new_key("d3f7a2c0-0000-4000-8000-00000000d0d2");
        be.remove(&k3).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    /// Two threads racing to create the SAME brand-new object must both get a
    /// usable handle and leave ONE cached entry: `fd()` opens with `O_CREAT` and
    /// keeps whichever handle reached the map first, so the loser's duplicate
    /// close never leaks. Guards the lock-free creation path.
    #[test]
    fn concurrent_first_writes_share_one_cached_handle() {
        let root = tmp_root("race");
        let be = std::sync::Arc::new(LocalBackend::new(&root).unwrap());
        let k = be.new_key("d3f7a2c0-0000-4000-8000-00000000beef");
        let mut hs = Vec::new();
        for i in 0..8u64 {
            let be = be.clone();
            let k = k.clone();
            hs.push(std::thread::spawn(move || {
                be.write(&k, i * 4, b"word").unwrap();
            }));
        }
        for h in hs {
            h.join().unwrap();
        }
        assert_eq!(be.len(&k).unwrap(), 32, "every racing write must land");
        assert_eq!(be.cached_fds(), 1, "one object, one cached handle");
        let _ = fs::remove_dir_all(&root);
    }

    /// The bucket table is precreated at startup with exactly the names
    /// `bucket_hex` produces — a key's hash and its on-disk dir can never
    /// disagree.
    #[test]
    fn buckets_precreated_and_consistent_with_key_hash() {
        let root = tmp_root("buckets");
        // The binding itself is the point: startup precreates the table.
        let _be = LocalBackend::new(&root).unwrap();
        for b in 0..BUCKETS {
            let name = String::from_utf8_lossy(&hex_pair(b)).to_string();
            assert!(
                root.join("blocks").join(&name).is_dir(),
                "missing bucket {name}"
            );
        }
        // bucket_hex lands inside the precreated set for arbitrary keys.
        for key in [
            "3f2a1b4c-0000-4000-8000-000000000001",
            "3f2a1b4c-0000-4000-8000-000000000001#7",
            "s2:16777216:3f2a1b4c-0000-4000-8000-000000000001",
            "k1",
        ] {
            let hex = bucket_hex(key);
            let name = std::str::from_utf8(&hex).unwrap();
            assert!(
                root.join("blocks").join(name).is_dir(),
                "key {key} hashes to bucket {name} which is not precreated"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// New objects land in their bucket, and the placement distributes:
    /// both bare uuids and `<uuid>#<chunk>` families (which share a long
    /// prefix) fan across the table instead of stacking in one dir.
    #[test]
    fn objects_fan_out_and_spread_evenly() {
        let root = tmp_root("fanout");
        let be = LocalBackend::new(&root).unwrap();
        let mut buckets = std::collections::HashSet::new();
        for i in 0..4096u32 {
            let key = format!("{i:08x}-{:04x}-4000-8000-000000000000", i * 7);
            be.write(&key, 0, b"x").unwrap();
            let p = be.object_path(&key);
            assert_eq!(
                p.parent().unwrap().file_name().unwrap(),
                String::from_utf8_lossy(&bucket_hex(&key)).as_ref()
            );
            assert!(
                !root.join("blocks").join(&key).exists(),
                "new object landed at the flat root"
            );
            buckets.insert(p.parent().unwrap().file_name().unwrap().to_owned());
        }
        // Uniform mod-256 hashing of 4096 distinct keys keeps every bucket at
        // ~16 entries; a prefix-correlated scheme would collapse to a handful.
        assert!(
            buckets.len() >= 200,
            "only {} distinct buckets used",
            buckets.len()
        );
        // One object's own chunk family must not stack either.
        let mut chunk_buckets = std::collections::HashSet::new();
        for i in 0..1000u32 {
            chunk_buckets.insert(
                be.bucket_path(&format!("cc0ffee0-dead-4000-8000-000000000000#{i}"))
                    .parent()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_owned(),
            );
        }
        assert!(
            chunk_buckets.len() >= 50,
            "chunk family stacked in {} buckets",
            chunk_buckets.len()
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// H7: a key is a FILENAME, not a path. Before the gate, `bucket_path` handed
    /// `join` whatever arrived — and `join` replaces the whole root for an
    /// absolute operand and climbs a level for `..`. So a key read out of
    /// `node.data_ref`, or one sent by a client to a data-server, addressed a file
    /// OUTSIDE the storage root: read it, overwrite it, unlink it.
    #[test]
    fn a_key_that_is_not_a_single_component_never_reaches_the_disk() {
        let root = tmp_root("keyshape");
        let be = LocalBackend::new(&root).unwrap();
        let victim = format!("grovefs_h7_victim_{}.bin", std::process::id());
        let target = std::env::temp_dir().join(&victim);
        let _ = fs::remove_file(&target);

        for key in [
            String::new(),
            ".".into(),
            "..".into(),
            "../escape".into(),
            "blocks/aa".into(),
            target.to_str().unwrap().to_string(),
            "k\0live".into(),
            "x".repeat(129),
        ] {
            for (what, r) in [
                ("create", be.create(&key).map(|_| ())),
                ("write", be.write(&key, 0, b"x").map(|_| ())),
                ("read", be.read(&key, 0, 1).map(|_| ())),
                ("len", be.len(&key).map(|_| ())),
                ("truncate", be.truncate(&key, 0).map(|_| ())),
                ("remove", be.remove(&key)),
            ] {
                let e = r.expect_err(&format!("{what} accepted the key {key:?}"));
                assert_eq!(
                    e.raw_os_error(),
                    Some(libc::EINVAL),
                    "{what} {key:?} must report EINVAL, got {e}"
                );
            }
        }
        // Not merely "the call failed": the escaped-to file was never created.
        assert!(
            !target.exists(),
            "an absolute key still reached the filesystem at {}",
            target.display()
        );

        // The shapes the mount and the striping layer really use must all work.
        for key in [
            "3f2a1b4c-0000-4000-8000-000000000000",
            "3f2a1b4c-0000-4000-8000-000000000000#12",
            "s2:1024:692558b056101a44:3f2a1b4c-0000-4000-8000-000000000000",
        ] {
            be.create(key).unwrap();
            be.write(key, 0, b"hello").unwrap();
            assert_eq!(be.len(key).unwrap(), 5, "usable key {key:?} was blocked");
            assert_eq!(be.read(key, 0, 5).unwrap(), b"hello");
            be.remove(key).unwrap();
        }
        let _ = fs::remove_file(&target);
        let _ = fs::remove_dir_all(&root);
    }

    /// The other half of the same defense: a link that got INTO a bucket by other
    /// means (a restore, a shared disk, a hand-planted file) must not be resolved
    /// through. The key gate stops `..` from leaving the root; `O_NOFOLLOW` stops
    /// an object name that points somewhere else from moving bytes out of the
    /// storage root.
    #[test]
    fn an_object_never_resolves_through_a_symlink() {
        let root = tmp_root("nofollow");
        let be = LocalBackend::new(&root).unwrap();
        let victim = std::env::temp_dir().join(format!(
            "grovefs_h7b_victim_{}.bin",
            std::process::id()
        ));
        fs::write(&victim, b"precious").unwrap();
        let key = "link-key";
        std::os::unix::fs::symlink(&victim, be.object_path(key)).unwrap();

        // The key itself is well-formed, so this reaches the open and the open
        // is what refuses.
        let e = be.read(key, 0, 4).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::ELOOP), "read followed a link");
        let e = be.create(key).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::ELOOP), "create went through a link");
        assert_eq!(
            fs::read(&victim).unwrap(),
            b"precious",
            "the link target must not be touched"
        );

        let _ = fs::remove_file(be.object_path(key));
        let _ = fs::remove_file(&victim);
        let _ = fs::remove_dir_all(&root);
    }

    /// Zero-copy import must keep its promise under the fan-out: the object
    /// path is a second link on the source's inode.
    #[test]
    fn import_hardlink_lands_in_bucket_sharing_inode() {
        use std::os::unix::fs::MetadataExt;
        let root = tmp_root("import");
        fs::create_dir_all(&root).unwrap();
        let src = root.join("src.bin");
        fs::write(&src, b"legacy").unwrap();
        let ino = fs::metadata(&src).unwrap().ino();
        let be = LocalBackend::new(&root).unwrap();
        let got = be.import_at("imp-key", &src).unwrap();
        assert_eq!(got, Imported::Hardlinked);
        let obj = fs::metadata(be.object_path("imp-key")).unwrap();
        assert_eq!(obj.ino(), ino, "imported object shares the source inode");
        assert_eq!(obj.nlink(), 2);
        be.remove("imp-key").unwrap();
        assert_eq!(
            fs::read_to_string(&src).unwrap(),
            "legacy",
            "GC never hurts the source"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A missing object must fail with a REAL errno (ENOENT), never a
    /// synthesized `Error::new(NotFound, ..)` that carries no raw code. The
    /// remote data-server maps an error over the wire with
    /// `raw_os_error().unwrap_or(EIO)`, and the striped `len()` needs a genuine
    /// NotFound to tell "chunk definitively absent" (stop the size scan) apart
    /// from "transient EIO" (retry, then fail honestly). A code-less NotFound
    /// degraded to EIO, so a striped file truncated below its high-water mark
    /// reported size 0 — the regression this guards.
    #[test]
    fn missing_object_reports_real_enoent() {
        let root = tmp_root("enoent");
        let be = LocalBackend::new(&root).unwrap();
        let e = be.len("no-such-key").unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::ENOENT), "len: {e:?}");
        let e = be.read("no-such-key", 0, 8).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::ENOENT), "read: {e:?}");
        let _ = fs::remove_dir_all(&root);
    }

    /// The cache is BOUNDED: touching far more objects than the limit keeps the
    /// entry count at/below it, actually releases the fds it drops, and every
    /// byte still reads back from the right object (an eviction must never
    /// misplace data).
    #[test]
    fn fd_cache_is_bounded_and_data_stays_intact() {
        let root = tmp_root("fdcap");
        let be = LocalBackend::with_fd_limit(&root, 64).unwrap();
        let mut keys = Vec::new();
        for i in 0..1000u32 {
            let key = format!("cap-{i:06}");
            be.write(&key, 0, &vec![i as u8; 4096]).unwrap();
            keys.push(key);
        }
        assert!(
            be.cached_fds() <= 64,
            "cache grew past its bound: {} entries",
            be.cached_fds()
        );
        for (i, key) in keys.iter().enumerate() {
            let got = be.read(key, 0, 4096).unwrap();
            assert_eq!(got.len(), 4096, "short read for {key}");
            assert!(got.iter().all(|b| *b == i as u8), "wrong payload for {key}");
        }
        // Evicted entries must really close: count the fds this test's root
        // still holds open. Counting by path keeps the check honest while
        // cargo test runs other filesystem tests in this same process.
        #[cfg(target_os = "linux")]
        {
            let canon = fs::canonicalize(&root).unwrap();
            let live = fs::read_dir("/proc/self/fd")
                .unwrap()
                .filter_map(|e| fs::read_link(e.ok()?.path()).ok())
                .filter(|target| target.starts_with(&canon))
                .count();
            assert!(
                live <= 64,
                "{live} fds still open under the test root after touching 1000 objects (bound is 64)"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// An evicted entry must stay usable for an op that already holds it — the
    /// whole reason entries are `Arc`-shared. Closing the raw fd under a live
    /// `pread`/`pwrite` would let the number be recycled by another object, so
    /// the holder would silently read or write the WRONG file.
    #[test]
    fn eviction_never_closes_an_in_flight_fd() {
        let root = tmp_root("fdinflight");
        let be = LocalBackend::with_fd_limit(&root, 64).unwrap();
        be.write("held", 0, b"payload").unwrap();
        let held = be.fd("held", false).unwrap();
        // Push the held entry out of the cache several times over.
        for i in 0..500u32 {
            be.write(&format!("filler-{i:04}"), 0, b"x").unwrap();
        }
        assert!(
            !be.fds.read().contains_key("held"),
            "the held entry was never evicted, so this test proves nothing"
        );
        let mut buf = [0u8; 7];
        let n = unsafe { pread(held.file.as_raw_fd(), buf.as_mut_ptr() as *mut c_void, 7, 0) };
        assert_eq!(
            n,
            7,
            "pread through the held handle failed: {}",
            io::Error::last_os_error()
        );
        assert_eq!(&buf, b"payload");
        let _ = fs::remove_dir_all(&root);
    }

    /// A paged walk visits every object EXACTLY once, whatever the page size:
    /// the bucket cursor is the only thing standing between "gc saw all the
    /// bytes" and "gc deleted a live object's page because it never saw the
    /// reference". Sizes and mtimes travel with the rows.
    #[test]
    fn list_objects_pages_every_object_exactly_once() {
        let root = tmp_root("list");
        let be = LocalBackend::new(&root).unwrap();
        let mut want = std::collections::BTreeMap::new();
        for i in 0..300u32 {
            let key = format!("{i:08x}-0000-4000-8000-000000000000");
            let body = vec![b'x'; (i as usize % 17) + 1];
            be.write(&key, 0, &body).unwrap();
            want.insert(key, body.len() as u64);
        }
        for page_size in [1usize, 7, 64, 299, 300, 301, 4096] {
            let mut seen = std::collections::BTreeMap::new();
            let mut cursor: Option<String> = None;
            let mut pages = 0;
            loop {
                let page = be.list_objects(cursor.as_deref(), page_size).unwrap();
                pages += 1;
                assert!(pages < 10_000, "walk did not terminate");
                assert!(
                    page.rows.len() <= page_size.clamp(1, super::super::LIST_LIMIT_MAX),
                    "page exceeded the requested {page_size}"
                );
                for r in page.rows {
                    assert!(
                        seen.insert(r.key.clone(), r.size).is_none(),
                        "key {} appeared twice in one walk (page size {page_size})",
                        r.key
                    );
                    assert!(r.mtime_secs > 0, "mtime was not reported for {}", r.key);
                }
                match page.next {
                    Some(n) => cursor = Some(n),
                    None => break,
                }
            }
            assert_eq!(seen, want, "page size {page_size} did not cover the store");
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// A cursor that did not come from this backend is refused rather than
    /// silently restarted: "start over" in an auditor is a rewrite of the
    /// traversal, and a rewrite is how a page gets visited twice or skipped.
    #[test]
    fn list_objects_refuses_a_foreign_cursor() {
        let root = tmp_root("listcursor");
        let be = LocalBackend::new(&root).unwrap();
        be.write("k", 0, b"x").unwrap();
        for bad in ["nonsense", "zz\tk", "100\tk", "00"] {
            assert!(
                be.list_objects(Some(bad), 8).is_err(),
                "cursor {bad:?} was accepted"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }
}

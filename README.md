# GroveFS v2.0.1 - prebuilt Linux binaries

This is an **orphan branch**: it carries only the v2.0.1 release artifacts and their
build record, and it is not connected to `master`'s history. That keeps a plain
`git clone` free of megabytes of binaries while the artifacts stay retrievable
through git, from both remotes, without any object storage in between.

Coordinates, toolchain, measured ELF facts, compatibility floor and the
reproduction recipe are in [BUILDINFO.txt](BUILDINFO.txt). Checksums for every
file here are in [SHA256SUMS.txt](SHA256SUMS.txt).

## Targets

| Artifact | Target | Linkage |
|---|---|---|
| `grovefs-v2.0.1-linux-x86_64-gnu.tar.gz` | `x86_64-unknown-linux-gnu` | glibc >= 2.30 |
| `grovefs-v2.0.1-linux-x86_64-musl.tar.gz` | `x86_64-unknown-linux-musl` | static, no libc requirement |
| `grovefs-v2.0.1-linux-aarch64-gnu.tar.gz` | `aarch64-unknown-linux-gnu` | glibc >= 2.30 |
| `grovefs-v2.0.1-linux-armv7-gnueabihf.tar.gz` | `armv7-unknown-linux-gnueabihf` | glibc >= 2.30, hard float |

`aarch64-unknown-linux-musl` is not published for v2.0.1; BUILDINFO.txt states why.

## Grab one binary

From GitHub (`TechWander/GroveFS`) or Gitee (`techwanderer/grovefs`) - both remotes
carry this branch:

```bash
git fetch origin refs/heads/dist/v2.0.1:refs/remotes/origin/dist/v2.0.1
git show origin/dist/v2.0.1:dist/grovefs-v2.0.1-linux-aarch64-gnu.tar.gz > g.tar.gz
sha256sum g.tar.gz            # must match the line in dist/v2.0.1:SHA256SUMS.txt
tar xzf g.tar.gz
./grovefs-v2.0.1-linux-aarch64-gnu/grovefs --version
# grovefs 2.0.1
```

Or check the whole branch out somewhere else without touching your worktree:

```bash
git worktree add --detach ../grovefs-v2.0.1-dist origin/dist/v2.0.1
```

Or take the tarballs off the GitHub Release page, where the same files are attached
alongside `SHA256SUMS.txt` and `BUILDINFO.txt`.

Before running anything, verify it:

```bash
git show origin/dist/v2.0.1:SHA256SUMS.txt > SHA256SUMS.txt
sha256sum --check --ignore-missing SHA256SUMS.txt
```

## Running it

GroveFS serves each view through two processes - `meta-server` for the tree,
`data-server` for the bytes - and a mount resolves both from one signed roster
published by `manager`. `grovefs --help` groups the commands by task; the walk-through
is in the repository's `USAGE.md` and `docs/`, and the release notes are the
`[2.0.1]` section of `CHANGELOG.md`.

Mounting a view also needs the distribution's setuid helper `fusermount(3)`
(package `fuse3`) unless the process has `CAP_SYS_ADMIN`. No libfuse shared
library is linked by any of these binaries.

## Relation to the tag

- `refs/tags/v2.0.1` - annotated tag on the source commit these binaries were
  built from. It is the authoritative reference for the release and must never
  move.
- `refs/heads/dist/v2.0.1` - this branch, the artifacts.
- `refs/heads/master` - development; the next release is cut from here.

## Regenerating

```bash
git checkout 'v2.0.1^{commit}'
cargo build --release --locked --bin grovefs --target <triple>   # + cross env, see BUILDINFO.txt
<target->strip -o dist/grovefs-v2.0.1-linux-<arch> target/<name>/<triple>/release/grovefs
```

Byte-identical output needs the toolchain versions recorded in BUILDINFO.txt;
anything close enough reproduces the behaviour, not the bytes.

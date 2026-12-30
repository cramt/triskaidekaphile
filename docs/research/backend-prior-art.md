# Prior art for a Nix backend in Rust

Research, 2026-12-31. Nothing here is built or timed. Every repository was
read at the commit named in its section, and repository metadata (last
commit, releases, licence) was checked on 2026-12-31. Where a fact could
not be confirmed it says "not verified".

## The question

triskaidekaphile is meant to replace Nix's backend in layers, the way iets
replaces its evaluator:

1. **Builder.** tri runs builds in its own sandbox (namespaces, build users
   or a user namespace, its own cgroup, the build environment, reference
   scanning, canonicalisation, output checks). It imports outputs into the
   existing store through the daemon (`AddToStoreNar`), and may import an
   output while the build is still running.
2. **Substitution.** tri fetches from caches itself. It already prefetches
   NARs.
3. **Store.** The SQLite DB, GC, roots and optimise. Later.
4. **Worker-protocol server.** Stock `nix` clients talk to tri.

For each layer: what exists to depend on, what to read for design, and
what to avoid. tri's licence is not chosen yet. iets is
LGPL-2.1-or-later, and tri stays a subprocess of iets, so the licence
question is about what tri itself copies or links.

## Summary

| Project | Layers | Language | Licence (from the repo) | Status, 2026-12-31 | Verdict for tri |
|---|---|---|---|---|---|
| [harmonia](https://github.com/nix-community/harmonia) | 1 (ref scan, NAR), 2 (narinfo, signatures), 3 (DB, GC), 4 (protocol server) | Rust | MIT; some files `EUPL-1.2 OR MIT` | active, last commit 2026-12-27, release harmonia-v3.3.0 2026-09-18 | **Depend on it.** Permissive and covers every layer (ekabuild, found in the second pass, does too). Pin as a git dependency |
| Nix ([NixOS/nix](https://github.com/NixOS/nix)) | all (the spec) | C++ | LGPL-2.1 (`COPYING`) | active, last commit 2026-12-29, latest tag 2.36.1 | **Read as the spec.** Write tri's code from it, don't copy it |
| [snix](https://git.snix.dev/snix/snix) | 1 (bwrap and OCI builders), 2, 4 (partial daemon) | Rust | GPL-3.0; `.proto` files MIT | active, last commit 2026-12-29, no releases | **Read only**, unless tri goes GPL-3.0. Best second implementation of the build env |
| [tvix](https://github.com/tvlfyi/tvix) | eval only now | Rust | GPL-3.0 | eval active (2026-12-25); build/castore/store deleted 2025-05-30 | Nothing for the backend |
| [Lix](https://git.lix.systems/lix-project/lix) | 1, 3, 4 | C++ with some Rust | LGPL-2.1 (`COPYING`) | active, last commit 2026-12-30, tag 2.96.0 | **Read** its split-out `launch-builder` helper. Its Rust does no build work |
| Hydra Rust queue-runner ([NixOS/hydra](https://github.com/NixOS/hydra) `subprojects/`) | scheduler, remote builders over gRPC | Rust | GPL-3.0; two crates LGPL-2.1-only | active, merged into Hydra 2026-03-17, builder last touched 2026-12-23 | **Read** its gRPC builder protocol. It builds through the daemon, not its own sandbox |
| [helsinki-systems/hydra-queue-runner](https://github.com/helsinki-systems/hydra-queue-runner) | as above | Rust | GPL-3.0 | archived, last commit 2026-03-24 | Superseded by the Hydra copy |
| `nix-daemon` crate ([gorgon](https://codeberg.org/gorgon/gorgon)) | 4 (client and server) | Rust | EUPL-1.2 | crate 0.1.1, 2024-07-16; repo last commit 2026-05-20 | Superseded by harmonia-protocol |
| [Nix.rs](https://github.com/griff/Nix.rs) (griff) | 4 | Rust | not verified (GitHub reports none; repo has a `LICENSES/` dir) | last commit 2026-11-30 | Upstream of harmonia-protocol. Use harmonia's copy |
| `nix-remote` ([tweag/nix-remote-rust](https://github.com/tweag/nix-remote-rust)) | 4 (proxy) | Rust | MIT | crate 0.1.1, 2024-04-26; last commit 2025-07-21 | Small, readable protocol notes. Not maintained enough to depend on |
| [nix-ninja](https://github.com/pdtpartners/nix-ninja) | builder-rpc client | Rust | MIT | last commit 2026-07-23 | **Read** `nix-builder-rpc-client`, the in-sandbox side of `SubmitOutput` |
| [attic](https://github.com/zhaofengli/attic) | 2 (cache server/client) | Rust | Apache-2.0 | last commit 2026-07-06 | Cache side only. Crates are `publish = false` |
| [cachix](https://github.com/cachix/cachix) | 2 (client) | Haskell | not verified (GitHub reports none) | last commit 2026-12-29 | Nothing to reuse in Rust |
| nixbuild.net | remote builds as a service | not public | proprietary | service | Public docs only. Nothing to copy |
| Ekala / Eos | scheduler (planned) | Rust (eka) | eka GPL-3.0, archived; eka-ci AGPL-3.0 | Eos is "our most theoretical component" | Nothing to reuse yet |
| Guix daemon (C++) and the Guile rewrite | 1, 3, 4 | C++, Guile | Guix GPL-3.0-or-later; its `nix/` dir LGPL-2.1 (not verified per file) | Guile daemon is an NLnet project, 2023-06 to 2026-10; groundwork PRs open | Design reading on a single-process daemon. No code to reuse |
| [bubblewrap](https://github.com/containers/bubblewrap) | 1 | C | LGPL-2.1 | active, v0.13.1 2026-10-14 | **Run as a subprocess** for a first sandbox, if wanted. No licence cost that way |
| [Buildbarn bb-remote-execution](https://github.com/buildbarn/bb-remote-execution) | 1 (runner), lazy inputs | Go | Apache-2.0 | active, last commit 2026-12-30 | Read for runner/worker split and FUSE/NFS input trees |
| [NativeLink](https://github.com/TraceMachina/nativelink) | 1 (Rust namespace sandbox) | Rust | FSL-1.1-Apache-2.0 | active, v1.10.3 2026-12-18 | **Don't copy.** Not open source until each release turns Apache-2.0 |
| youki `libcontainer` | 1 | Rust | Apache-2.0 | crate 0.9.0, 2026-12-22 | Reference for mount-namespace setup in Rust |
| `hakoniwa` | 1 | Rust | LGPL-3.0-only WITH LGPL-3.0-linking-exception | crate 1.8.1, 2026-11-08 | Usable, but tri needs Nix-specific setup it doesn't model |
| `birdcage` | 1 | Rust | GPL-3.0-or-later | crate 0.8.1, 2024-04-19 | Avoid: GPL and stale |
| `nix`, `rustix`, `libseccomp`, `landlock`, `cgroups-rs` | 1 (syscalls) | Rust | MIT; Apache-2.0/MIT variants | all updated in 2025-2026 | **Depend on** for the mechanics |
| [ekabuild](https://github.com/ekala-project/ekabuild) (second pass) | 1, 2, 3, 4, scheduler | Rust | MIT OR Apache-2.0 | created 2026-12-29, last commit 2026-12-30; beta, VMs only | **Read first, copy freely.** The closest project to tri's whole plan |
| [tribuchet](https://github.com/Mic92/tribuchet) (second pass) | 1 via `external-builders`, remote workers | Rust | MIT | last push 2026-12-27; experimental | **Copy.** Step 0 already built: own sandbox behind a stock daemon |
| [jdix](https://github.com/jdx/jdix) (second pass) | eval, 1, 2, 3 (rootless, no daemon) | Rust | MIT | last push 2026-12-30, v1.11.0 2026-12-29 | **Read** its bwrap builder and differential tests |
| harmonia [PR #849](https://github.com/nix-community/harmonia/pull/849) (second pass) | 1 inside harmonia-daemon | Rust | MIT | open since 2026-08 | **Watch.** Would make harmonia a building daemon |
| [rio-build](https://github.com/Mic92/rio-build) (second pass) | 4, scheduler, chunked CAS | Rust | BSD-3-Clause | last push 2026-06-25 | **Read** for scheduling across Kubernetes builder pods |
| [sui](https://github.com/pleme-io/sui) (second pass) | eval, 1, 2 | Rust | MIT | last push 2026-12-29; remote builds not implemented | Low priority |
| iets `connect+` backend ([8384c3f](https://github.com/numtide/iets/commit/8384c3fa449a66c10994fd436bc44fe8f2d497bf), second pass) | eval-to-backend protocol | Rust | LGPL-2.1 | 2026-12-30, 2 commits ahead of `main`, not merged | **Track.** A typed StoreService/BuildService a tri backend could serve |

## What the licences mean for tri

tri's README says the rule already: code copied from iets keeps its
header and makes the crate LGPL-2.1-or-later. The same reasoning applies
here.

- **MIT, Apache-2.0, BSD** (harmonia, attic, nix-ninja, nix-remote,
  Buildbarn, libcontainer, `nix`, `rustix`, `landlock`, `cgroups-rs`,
  `libseccomp`): depend on them or copy code with the notice kept. This
  leaves every licence option open for tri. Apache-2.0 is incompatible
  with GPL-2.0-only, which matters only if tri picks GPL-2.0-only.
- **`EUPL-1.2 OR MIT`** (about 20 files in harmonia, derived from
  Nix.rs): take them under MIT.
- **MPL-2.0** (snix's `contrib/refscan`): file-level copyleft. Usable from
  any licence if the files stay separate and their changes stay public.
- **EUPL-1.2** (gorgon's `nix-daemon` crate): weak copyleft. Copied files
  stay EUPL. Not needed: harmonia covers the same ground.
- **LGPL-2.1** (Nix, Lix, bubblewrap, iets, Hydra's `store-transfer` and
  `binary-cache` crates): reading the code to write your own is fine.
  Copying code into tri makes those files LGPL-2.1 and in practice the
  crate LGPL. Running `bwrap` as a separate program has no licence effect
  on tri. Hydra's two crates are LGPL-2.1-**only**, which can't be
  combined with a GPL-3.0 tri.
- **LGPL-3.0 with a linking exception** (`hakoniwa`): linking, static
  included, is allowed by the exception. Changes to hakoniwa itself stay
  LGPL-3.0.
- **GPL-3.0** (snix, tvix, most of Hydra's Rust, eka, Guix, the Guile
  daemon): depending on or copying any of it makes tri GPL-3.0 when
  distributed. That is compatible with iets as a subprocess (no linking),
  and with iets' LGPL-2.1-or-later even if linked. It closes the
  MIT/Apache and LGPL options for tri. Until tri decides, read these and
  don't copy. snix's `.proto` files are MIT, so implementing a snix-
  compatible service is fine
  ([README "License structure"](https://git.snix.dev/snix/snix/src/commit/60f952bc58599a286e27907f7607cc28d77bab01/README.md)).
- **AGPL-3.0** (eka-ci; the crates.io `attic` 0.0.1 placeholder from
  2021 declares AGPL-3.0-or-later even though the attic repo's `LICENSE`
  is Apache-2.0): avoid.
- **FSL-1.1-Apache-2.0** (NativeLink,
  [LICENSE](https://github.com/TraceMachina/nativelink/blob/acb971f574ca80c7265a9ec85b762081c4e9d65e/LICENSE)):
  source-available. Use is limited to non-competing purposes until each
  version becomes Apache-2.0 two years after release. A build scheduler
  with remote execution is close enough to "competing" that tri should
  not copy from it. Read for ideas only.

If tri wants to keep every option open, the safe set is MIT/Apache
dependencies (harmonia and the syscall crates) plus code written from
the Nix source as a spec.

## Layer 1: the sandboxed builder

### The spec: Nix's own builder

Read at NixOS/nix
[`a8821cc7`](https://github.com/NixOS/nix/tree/a8821cc7346955970803086a9345e8d8bae0b0b2).
The builder was split into per-platform units on 2026-05-22
([`4341ecf8`](https://github.com/NixOS/nix/commit/4341ecf84c01)). The
files that define what a build is:

- [`src/libstore/linux/build/linux-derivation-builder.cc`](https://github.com/NixOS/nix/blob/a8821cc7346955970803086a9345e8d8bae0b0b2/src/libstore/linux/build/linux-derivation-builder.cc)
  (1,074 lines): `setupSeccomp` (line 108; no setuid/setgid bits,
  xattrs return `ENOTSUP`, no-new-privileges), `setupLandlock` (230),
  `doBind` (275), `ChrootLinuxDerivationBuilder::prepareUser` (514;
  creates the per-build cgroup `nix-build@<hash>-<owner>` at line 532),
  `startChild` (572; clone with the namespaces), `enterChroot` (750;
  mounts, `pivot_root`), `setUser` (999), `killSandbox` (1020; reads the
  cgroup stats).
- [`src/libstore/unix/build/unix-derivation-builder.cc`](https://github.com/NixOS/nix/blob/a8821cc7346955970803086a9345e8d8bae0b0b2/src/libstore/unix/build/unix-derivation-builder.cc)
  (1,141 lines): `startBuild` (242), `getPathsInSandbox` (399),
  `initEnv` (577; the fixed variables `NIX_BUILD_TOP`, `TMPDIR`,
  `HOME=/homeless-shelter` and so on), `startDaemon` / `submitOutput`
  (671, 790; the builder-rpc socket), `runChild` (840).
- [`src/libstore/build/derivation-env-desugar.cc`](https://github.com/NixOS/nix/blob/a8821cc7346955970803086a9345e8d8bae0b0b2/src/libstore/build/derivation-env-desugar.cc):
  `passAsFile` and `__structuredAttrs` into env vars and files.
- [`src/libstore/build/derivation-builder-impl.cc`](https://github.com/NixOS/nix/blob/a8821cc7346955970803086a9345e8d8bae0b0b2/src/libstore/build/derivation-builder-impl.cc):
  `registerOutputs` (108) is the output pipeline: canonicalise metadata
  (lines 204, 344, 520), `scanForReferences` (226), hash rewriting for
  content-addressed outputs (`RewritingSink`, 327), `optimisePath` (640).
  `checkSubmittedOutputs` (717) is the builder-rpc counterpart.
- [`src/libstore/build/derivation-check.cc`](https://github.com/NixOS/nix/blob/a8821cc7346955970803086a9345e8d8bae0b0b2/src/libstore/build/derivation-check.cc):
  `checkOutputs` (82), the `outputChecks` / `allowedReferences` /
  `disallowedRequisites` rules.

Two upstream facts change what tri's daemon patches are for:

- **builder-rpc-v0 is upstream.** It landed on 2026-07-21
  ([`55eea455`](https://github.com/NixOS/nix/commit/55eea4554203)) and is in
  2.36.0 (the GitHub compare API reports 2.36.0 "ahead" of that commit,
  2.35.0 "diverged"). The daemon only accepts `SubmitOutput` and
  `AddToStoreScanning` inside a `builder-rpc-v0` build
  ([`daemon.cc` lines 349, 1092, 1116](https://github.com/NixOS/nix/blob/a8821cc7346955970803086a9345e8d8bae0b0b2/src/libstore/daemon.cc#L1116)).
  tri's own builder doesn't need this: it owns the sandbox and calls
  `AddToStoreNar` whenever it likes. It matters for which daemons tri can
  fall back to.
- **cgroup stats are only half upstream.** `nix-daemon` now enables
  `cpu memory io pids` in `cgroup.subtree_control` "so they get
  memory/io stats"
  ([`src/nix/unix/daemon.cc` 310-320](https://github.com/NixOS/nix/blob/a8821cc7346955970803086a9345e8d8bae0b0b2/src/nix/unix/daemon.cc#L310)),
  but `BuildResult` still carries only `cpuUser, cpuSystem`
  ([`build-result.hh:150`](https://github.com/NixOS/nix/blob/a8821cc7346955970803086a9345e8d8bae0b0b2/src/libstore/include/nix/store/build-result.hh#L150)).
  No `memory.peak` or `io.stat` field exists on master. tri's own cgroup
  removes the need for the patch.

**External builders (`external-builders`, experimental).** Added
2025-10-03 ([`584ef0ff`](https://github.com/NixOS/nix/commit/584ef0ffd30c);
first released in Nix 2.32, [#14145](https://github.com/NixOS/nix/pull/14145),
per `doc/manual/source/release-notes/rl-2.32.md`; so Determinate 3.24.5,
on Nix 2.35, should have it).
[`external-derivation-builder.cc`](https://github.com/NixOS/nix/blob/a8821cc7346955970803086a9345e8d8bae0b0b2/src/libstore/unix/build/external-derivation-builder.cc)
writes a `build.json` (builder, args, env after rewriting, `tmpDir`,
`storeDir`, `inputPaths`, `outputs`) and runs a configured program
instead of the sandbox. Nix still registers the outputs at the end. For
tri this is a possible step 0: tri would own the sandbox and the cgroup
under a stock daemon, with Nix doing references and registration.
Outputs can't be published early through this route.

### Second implementation: snix's builders

Read at snix
[`60f952bc`](https://git.snix.dev/snix/snix/src/commit/60f952bc58599a286e27907f7607cc28d77bab01).
GPL-3.0. Read, don't copy.

- [`snix/build-glue/src/builder/attrs.rs`](https://git.snix.dev/snix/snix/src/commit/60f952bc58599a286e27907f7607cc28d77bab01/snix/build-glue/src/builder/attrs.rs):
  the derivation-to-environment step in about 400 lines. Structured
  attrs (`__json` into `/build/.attrs.json` and `.attrs.sh`, line 55-60),
  `passAsFile` (349-400), `exportReferencesGraph` (213-340, added
  2026-12-04), output placeholder replacement. Its tests in
  [`builder/mod.rs`](https://git.snix.dev/snix/snix/src/commit/60f952bc58599a286e27907f7607cc28d77bab01/snix/build-glue/src/builder/mod.rs)
  (from line 154) pair real ATerm with the expected env, which makes a
  good conformance list for tri's own tests (rewrite the cases, don't
  copy them).
- [`snix/build/src/bwrap/mod.rs`](https://git.snix.dev/snix/snix/src/commit/60f952bc58599a286e27907f7607cc28d77bab01/snix/build/src/bwrap/mod.rs):
  a Nix-like sandbox made of bwrap flags. Notable choices: uid 1000 /
  gid 100 inside a user namespace, `--clearenv`, a tmpfs root, and fixed
  `/etc/passwd`, `/etc/group`, `/etc/hosts`, `/etc/nsswitch.conf`.
- [`snix/build/src/oci/`](https://git.snix.dev/snix/snix/src/commit/60f952bc58599a286e27907f7607cc28d77bab01/snix/build/src/oci):
  an OCI runtime spec (runc) with inputs mounted from castore over FUSE
  ([`buildservice/oci.rs`](https://git.snix.dev/snix/snix/src/commit/60f952bc58599a286e27907f7607cc28d77bab01/snix/build/src/buildservice/oci.rs)).
- [`snix/build/protos/build.proto`](https://git.snix.dev/snix/snix/src/commit/60f952bc58599a286e27907f7607cc28d77bab01/snix/build/protos/build.proto)
  (MIT): a Nix-unaware build request. Each output carries
  `refscan_needles`, and the response reports which needles were found.
  Separating "run this" from "this is a Nix derivation" is the useful
  idea.
- [`snix/castore/src/refscan.rs`](https://git.snix.dev/snix/snix/src/commit/60f952bc58599a286e27907f7607cc28d77bab01/snix/castore/src/refscan.rs):
  streaming scanner using Wu-Manber. Its own comment says it doesn't
  handle overlapping patterns like C++ Nix ("FUTUREWORK"), so it is not
  a drop-in spec.

What snix lacks for tri: no cgroups, no build users, no seccomp, no
landlock, no output checks found, and everything lands in castore, not
`/nix/store`.

### Lix: the builder as a separate executable

Lix moved child setup into `libexec` on 2026-02-03
([`ac64c727`](https://github.com/lix-project/lix/commit/ac64c727b540)). The
daemon sends a Cap'n Proto `Request`
([`lix/libstore/build/request.capnp`](https://git.lix.systems/lix-project/lix/src/commit/20911158bcabed3ed545cd8953e822b6de607ddd/lix/libstore/build/request.capnp))
with credentials (uid, gid, uid count, supplementary groups) and a Linux
sandbox description (bound paths, private network, chroot dir, KVM, uid
range), and a small helper
([`lix/libexec/launch-builder-linux.cc`](https://git.lix.systems/lix-project/lix/src/commit/20911158bcabed3ed545cd8953e822b6de607ddd/lix/libexec/launch-builder-linux.cc),
451 lines) sets up the namespaces and execs the builder. That is the
shape tri wants: an unprivileged scheduler and a small privileged
helper that takes a typed request. Lix's Rust (`lix/lix-rs`: base32,
sqlite, users, url, toml, fetchers) is a static library behind C++ and
does no build work.

### Mechanics in Rust

- `rustix` (MIT/Apache) or `nix` 0.32 (MIT) for `clone3`/`unshare`,
  mounts, `pivot_root`, uid/gid maps.
- `libseccomp` 0.4.0 (MIT OR Apache-2.0) to port `setupSeccomp`.
- `landlock` 0.4.8 (MIT OR Apache-2.0) to port `setupLandlock`.
- `cgroups-rs` 0.5.1 (MIT OR Apache-2.0), or keep tri's own
  `src/worker/cgroup.rs`, which already reads cpu, `memory.peak` and
  `io.stat`.
- youki's `libcontainer` 0.9.0 (Apache-2.0): reference for rootfs and
  mount propagation in Rust. Too OCI-shaped to depend on.
- NativeLink's
  [`nativelink-worker/src/namespace_utils.rs`](https://github.com/TraceMachina/nativelink/blob/acb971f574ca80c7265a9ec85b762081c4e9d65e/nativelink-worker/src/namespace_utils.rs)
  does PID/user/IPC/UTS/mount namespaces in Rust with a fallback when
  mount namespaces are refused. FSL: read the approach, don't copy.

### Reference scanning and NAR

- harmonia
  [`harmonia-store-ref-scan`](https://github.com/nix-community/harmonia/blob/e39f0d0fb469abbf3f45ff867e62dd283d1ba8aa/harmonia-store-ref-scan/src/lib.rs)
  (MIT): a push-based `RefScanSink` that you feed NAR chunks. It uses the
  same window scan as Nix's `references.cc`, plus a bloom filter. It is
  built to run while the NAR is being hashed, so one pass over the output
  does packing, `narHash` and references: exactly what tri needs before
  `AddToStoreNar`.
- harmonia
  [`harmonia-file-nar`](https://github.com/nix-community/harmonia/tree/e39f0d0fb469abbf3f45ff867e62dd283d1ba8aa/harmonia-file-nar/src)
  (MIT): NAR pack and unpack.
- `nix-nar` 0.6.0 (Apache-2.0 OR LGPL-2.1-or-later), an alternative.

### Recommendation for layer 1

Depend on harmonia for ref scanning and NAR, on `rustix`/`nix`,
`libseccomp` and `landlock` for the mechanics, and write the sandbox
from Nix's `linux-derivation-builder.cc` as the spec. Use snix's
`attrs.rs` as a readable cross-check for the environment, and Lix's
helper split for the process structure. Avoid NativeLink code, and avoid
snix code unless tri picks GPL-3.0.

## Layer 2: substitution

tri already prefetches NARs. What it would add is the narinfo logic and
signature checks.

- harmonia
  [`harmonia-store-nar-info`](https://github.com/nix-community/harmonia/tree/e39f0d0fb469abbf3f45ff867e62dd283d1ba8aa/harmonia-store-nar-info)
  (narinfo and `nix-cache-info` types) and
  [`harmonia-utils-signature`](https://github.com/nix-community/harmonia/tree/e39f0d0fb469abbf3f45ff867e62dd283d1ba8aa/harmonia-utils-signature)
  (Ed25519 fingerprints): MIT, depend on them.
- snix `nix-compat/src/narinfo/` (fingerprint, signing and verifying
  keys) is the GPL alternative.
- Hydra's
  [`subprojects/crates/binary-cache`](https://github.com/NixOS/hydra/tree/cbe8d62e55e0075b50e710b504bab70e9ebc825a/subprojects/crates/binary-cache)
  is a Rust S3 binary-cache writer. LGPL-2.1-only. Read for upload
  (multipart, presigned URLs), which tri doesn't need yet.
- attic is a server with chunked, deduplicated storage. Its client side
  (`attic/src/nix_store`) talks to the local store through C++ bindings
  (not verified in detail). Not useful as a fetcher.

## Layer 3: store DB, GC, roots, optimise

harmonia is the only Rust project that does this against a real
`/nix/store`.

- [`harmonia-store-db/src/write.rs`](https://github.com/nix-community/harmonia/blob/e39f0d0fb469abbf3f45ff867e62dd283d1ba8aa/harmonia-store-db/src/write.rs):
  `register_valid_path`, `add_reference`, `register_derivation_output`,
  `invalidate_path`, `register_realisation` on Nix's SQLite schema.
- [`harmonia-store-gc`](https://github.com/nix-community/harmonia/blob/e39f0d0fb469abbf3f45ff867e62dd283d1ba8aa/harmonia-store-gc/src/lib.rs):
  "A faster drop-in replacement for `nix-collect-garbage`". It takes the
  same `gc.lock`, honours temp-root files, serves the gc socket, and
  says it is safe to run next to a busy nix-daemon. Started 2026-08-19,
  last change 2026-12-23. It hasn't been tested here.
- Guix's Guile daemon plan: single process with fibers instead of
  Nix's fork-per-connection, the same DB schema so the C++ and Guile
  daemons are interchangeable, and no big GC lock
  ([guix-artwork draft, 2023-10-30](https://lists.libreplanet.org/archive/html/guix-commits/2023-10/msg02262.html)).
  That is the design tri would need for layer 3 alongside a running
  nix-daemon. NLnet lists the project as 2023-06 to 2026-10
  ([nlnet.nl](https://nlnet.nl/project/GuixDaemon-Guile/)). The
  groundwork was still an open PR in 2026
  ([guix#5293](https://codeberg.org/guix/guix/pulls/5293)). A separate
  Guile daemon,
  [cons-town/guile-build-daemon](https://codeberg.org/cons-town/guile-build-daemon)
  (GPL-3.0, commits through 2026-11-02 per its file listing), is also
  NLnet-funded. Codeberg's API refused automated requests, so these
  dates come from the pages and are not verified further.

Recommendation: when tri gets here, depend on `harmonia-store-db` and
`harmonia-store-gc`, and keep Nix's schema so the stock daemon can still
run on the same store.

## Layer 4: worker-protocol server

- harmonia
  [`harmonia-protocol`](https://github.com/nix-community/harmonia/tree/e39f0d0fb469abbf3f45ff867e62dd283d1ba8aa/harmonia-protocol/src)
  plus
  [`harmonia-daemon/src/server/mod.rs`](https://github.com/nix-community/harmonia/blob/e39f0d0fb469abbf3f45ff867e62dd283d1ba8aa/harmonia-daemon/src/server/mod.rs)
  (MIT, derived from Nix.rs at `f5d129b7`): a `DaemonStore` trait with
  every operation, including `submit_output` and `add_to_store_scanning`
  ([`version.rs` 31-64](https://github.com/nix-community/harmonia/blob/e39f0d0fb469abbf3f45ff867e62dd283d1ba8aa/harmonia-protocol/src/version.rs#L31)),
  and a server loop that dispatches them. Needs Nix 2.24+ (protocol
  1.37). The shipped `harmonia-daemon`
  ([`handler.rs`](https://github.com/nix-community/harmonia/blob/e39f0d0fb469abbf3f45ff867e62dd283d1ba8aa/harmonia-daemon/src/handler.rs))
  implements only read queries (`is_valid_path`, `query_path_info`,
  `query_path_from_hash_part`, `query_realisation`,
  `query_valid_paths`). So the framework is complete and the store
  behind it is the part tri would write. That is master. A build
  pipeline (executor, sandbox, DAG scheduler, NAR import) is in open
  [PR #849](https://github.com/nix-community/harmonia/pull/849), for
  example [`33227ca`](https://github.com/nix-community/harmonia/commit/33227ca04c3a6ac5ae68ae9b6780141c85765352).
- `harmonia-store-remote` is the matching client, with a connection
  pool. Hydra's builder and nix-ninja both use it.
- snix
  [`nix-compat/src/nix_daemon/handler.rs`](https://git.snix.dev/snix/snix/src/commit/60f952bc58599a286e27907f7607cc28d77bab01/snix/nix-compat/src/nix_daemon/handler.rs)
  is a server too (GPL). snix's daemon
  ([`snix/nix-daemon/src/lib.rs`](https://git.snix.dev/snix/snix/src/commit/60f952bc58599a286e27907f7607cc28d77bab01/snix/nix-daemon/src/lib.rs))
  answers queries, `AddToStoreNar` and `NarFromPath`, but returns "not
  implemented" for `BuildPathsWithResults`, `BuildDerivation` and
  `QueryMissing`. Its builds happen inside evaluation (build-glue), not
  over the protocol.
- tweag `nix-remote`
  ([`worker_op.rs`](https://github.com/tweag/nix-remote-rust/blob/f0ed2b13dcf807af3a6a1779ef6b4dbd96e8c1a1/nix-remote/src/worker_op.rs),
  [`notes.md`](https://github.com/tweag/nix-remote-rust/blob/f0ed2b13dcf807af3a6a1779ef6b4dbd96e8c1a1/notes.md)):
  a declarative op list and a logging proxy. Useful for debugging what a
  client sends.

Recommendation: build layer 4 on `harmonia-protocol`. tri's own
`src/worker/` client works and can stay. Moving it onto
`harmonia-store-remote` is optional and only worth it once tri also
serves the protocol, so both sides share one set of wire types.

## Scheduler and remote-builder prior art

Not a layer, but the closest neighbours to what tri already does.

- **Hydra's Rust queue-runner** (merged into Hydra 2026-03-17,
  [NixOS/hydra#1579](https://github.com/NixOS/hydra/pull/1579)). Builders
  join the runner over a bidirectional gRPC stream and send heartbeats
  with load, pressure and memory
  ([`proto/v1/streaming.proto`](https://github.com/NixOS/hydra/blob/cbe8d62e55e0075b50e710b504bab70e9ebc825a/subprojects/proto/v1/streaming.proto),
  `PingMessage` with `PressureState` at line 88-94). The builder fetches
  requisites, builds through the local daemon's `BuildDerivation` using
  harmonia (`request_build` in
  [`hydra-builder/src/state.rs`](https://github.com/NixOS/hydra/blob/cbe8d62e55e0075b50e710b504bab70e9ebc825a/subprojects/hydra-builder/src/state.rs)
  around line 393-430), then streams outputs back. Builders don't need a
  public IP. GPL-3.0: read only. The pressure-based admission is worth
  comparing with tri's resource vectors.
- **nixbuild.net** is a closed service. Its docs describe it as an
  ssh remote builder that does its own scheduling across clients, so
  `maxJobs` can be "anything really"
  ([docs](https://docs.nixbuild.net/getting-started/)). How it sandboxes
  is not public (not verified).
- **Ekala Eos** is a plan, not code: "Eos remains our most theoretical
  component" ([nrd.sh, 2024-12-04](https://nrd.sh/blog/nix-to-eos.html)).
  `eka` is archived (GitHub, 2026-02-25).
- **Buildbarn** splits a worker (fetches inputs, manages the build
  directory) from a runner (runs the command), and can present the input
  tree through FUSE or NFSv4 so a command starts before every input is
  local
  ([`pkg/filesystem/virtual`](https://github.com/buildbarn/bb-remote-execution/tree/349ad1373da42775c61577871b7d4bd299e07a1a/pkg/filesystem/virtual),
  [`pkg/runner`](https://github.com/buildbarn/bb-remote-execution/tree/349ad1373da42775c61577871b7d4bd299e07a1a/pkg/runner)).
  snix's OCI builder does the same with castore over FUSE. Lazy inputs are
  the input-side twin of tri's early output publishing. Apache-2.0.

## Per-project details

### harmonia

- Repo: [nix-community/harmonia](https://github.com/nix-community/harmonia),
  read at
  [`e39f0d0f`](https://github.com/nix-community/harmonia/tree/e39f0d0fb469abbf3f45ff867e62dd283d1ba8aa)
  (2026-12-27). Latest release harmonia-v3.3.0, 2026-09-18.
- Licence: `LICENSE` is MIT (Copyright 2022 Helsinki Systems GmbH),
  workspace `license = "MIT"`. 33 `.rs` files say `MIT`, 20 say
  `EUPL-1.2 OR MIT`. GitHub reports `NOASSERTION` because of the mix.
- Crates: about 25, layered after hnix-store
  ([`docs/architecture/harmonia-store-structure.md`](https://github.com/nix-community/harmonia/blob/e39f0d0fb469abbf3f45ff867e62dd283d1ba8aa/docs/architecture/harmonia-store-structure.md)).
  Pure: `store-path`, `store-content-address`, `store-derivation`,
  `store-aterm`, `store-path-info`, `store-nar-info`, `store-build-result`,
  `store-ref-scan`. File: `file-core`, `file-nar`. Effects: `store-db`,
  `store-gc`, `store-fs`, `protocol`, `daemon`, `store-remote`, `cache`.
- As a library: yes in structure, but almost nothing is on crates.io.
  Only `harmonia-store-core` and `harmonia-utils-hash` exist there, as
  `0.0.0-alpha.0` from 2026-01-23. Hydra pins it as a git dependency
  ([`Cargo.toml` line 60-62](https://github.com/NixOS/hydra/blob/cbe8d62e55e0075b50e710b504bab70e9ebc825a/Cargo.toml#L60)).
  tri would do the same, pinned to a commit.
- Activity per crate (GitHub, last 100 commits): `harmonia-protocol`
  last 2026-11-25, `harmonia-store-db` 2026-12-23, `harmonia-store-gc`
  2026-12-23, `harmonia-file-nar` 2026-12-09, `harmonia-store-ref-scan`
  2026-11-25, `harmonia-daemon` 2026-08-27.
- Used by Hydra's builder and nix-ninja, so the protocol crates see real
  traffic.

### snix

- Repo: [git.snix.dev/snix/snix](https://git.snix.dev/snix/snix), read
  at `60f952bc` (2026-12-29). No releases or tags.
- Licence: `snix/LICENSE` is GPL-3.0. The crates have no `license` key.
  crates.io has 2025-03-16 placeholders (`nix-compat`, `snix-castore`,
  `0.0.0-pre`) declaring `GPL-3.0-only`. `.proto` files are MIT
  (`snix/build/protos/LICENSE`). `contrib/refscan` is MPL-2.0.
- Covers: `nix-compat` (ATerm, derivation, derived paths, NAR, narinfo,
  nixbase32, nixhash, store paths, wire framing, daemon protocol,
  structured attrs), `castore` (content-addressed trees and blobs, FUSE),
  `store`, `build` (bwrap and OCI builders over a gRPC build protocol),
  `build-glue` (derivation to build request, scheduler), `nix-daemon`.
- Recent: `build` concurrency configurable 2026-11-28; `build-glue`
  concurrent builds 2026-11-27 and `exportReferencesGraph` 2026-12-04;
  `nix-compat` 2026-12-22.
- As a library: only from git, and only if tri is GPL-3.0.

### tvix

- Mirror: [tvlfyi/tvix](https://github.com/tvlfyi/tvix), read at
  `cdabba28` (2026-12-25). GPL-3.0.
- Its `build`, `castore` and `store` were deleted on 2025-05-30 (commits
  `05e54458`, `dfaecb02`, `01298255`, "delete project"). What remains is
  eval, glue, `nix-compat` and a `simstore`. The README still lists
  `//tvix/build` and `//tvix/castore`, which is stale. The backend work
  continues in snix.

### NixOS/nix

- [NixOS/nix](https://github.com/NixOS/nix), read at `a8821cc7`
  (2026-12-29). `COPYING` is LGPL-2.1. Latest tag 2.36.1 (commit date
  2026-12-13). No GitHub releases.
- See layer 1 for files. Also `src/nix/store-submit-output.cc` (the
  `nix store submit-output` command) and the `external-builders` setting
  ([`local-settings.hh:663`](https://github.com/NixOS/nix/blob/a8821cc7346955970803086a9345e8d8bae0b0b2/src/libstore/include/nix/store/local-settings.hh#L663)).

### Lix

- [git.lix.systems/lix-project/lix](https://git.lix.systems/lix-project/lix),
  read at `20911158` (2026-12-30), GitHub mirror lix-project/lix.
  `COPYING` is LGPL-2.1. Latest tag 2.96.0 (2026-10-13); `version.json`
  says 2.97.0-dev.
- Build code: `lix/libstore/build/local-derivation-goal.cc` (2,386
  lines), `lix/libstore/platform/linux.cc` (1,688), and the
  `lix/libexec/launch-builder*.cc` helper. `launch-builder-linux.cc`
  last changed 2026-12-06.
- Rust: `lix/lix-rs` (a `staticlib`) and `lix-doc`. Not usable from tri.

### Hydra queue-runner (Rust)

- In [NixOS/hydra](https://github.com/NixOS/hydra) `subprojects/`, read
  at `cbe8d62e` (2026-12-30). `COPYING` is GPL-3.0. Crate licences:
  GPL-3.0 for most, `LGPL-2.1-only` for `crates/binary-cache` and
  `crates/store-transfer`.
- `hydra-builder` last changed 2026-12-23, `hydra-queue-runner`
  2026-12-17. No releases.
- The old repo
  [helsinki-systems/hydra-queue-runner](https://github.com/helsinki-systems/hydra-queue-runner)
  is archived (last commit 2026-03-24) and points to the merge.

### Daemon-protocol crates on crates.io

- `nix-daemon` 0.1.1 (2024-07-16), EUPL-1.2, from gorgon
  ([`nix-daemon/README.md`](https://codeberg.org/gorgon/gorgon/src/commit/f2eb7f6f7fba9541119e767ca2da41a43872a4c9/nix-daemon/README.md)):
  client and a `DaemonProtocolAdapter` for servers.
- `gorgon` 0.0.0 (2021-10-17): a name placeholder, MIT OR Apache-2.0.
- `nix-remote` 0.1.1 (2024-04-26), MIT, tweag.
- `nix-nar` 0.6.0 (2026-10-13), Apache-2.0 OR LGPL-2.1-or-later.
- Searching crates.io for "nix daemon" and "nix store" on 2026-12-31
  turned up many small 2026 crates (for example `nix-rs-store`,
  `sui-store`, `noxi-store`). None was checked further; none is an
  established backend.

### nix-ninja

- [pdtpartners/nix-ninja](https://github.com/pdtpartners/nix-ninja),
  read at `9a07e673` (2026-07-23). MIT. The README says it "depends on
  experimental features from an unreleased version of Nix".
- [`crates/nix-builder-rpc-client`](https://github.com/pdtpartners/nix-ninja/blob/9a07e673db62566766f6cab1d846530048946a70/crates/nix-builder-rpc-client/src/lib.rs):
  a sync client over `harmonia-store-remote` for use inside a
  `builder-rpc-v0` sandbox, where the daemon allows only
  `Add{ToStore,ToStoreNar,TextToStore}` and `SubmitOutput`. This is the
  builder side of tri's pipelined derivations under a stock daemon.

### bubblewrap

- [containers/bubblewrap](https://github.com/containers/bubblewrap), read
  at `10041dc3` (2026-11-25), v0.13.1 (2026-10-14). `LICENSE` and
  `COPYING` are LGPL-2.1.
- Run as a program, it gives tri a working sandbox fast (snix's flag list
  shows how far it goes). What it doesn't give: Nix's seccomp rules
  (bwrap accepts a filter fd via `--seccomp`, so tri would still build
  the filter), build-user uid ranges, the cgroup (tri does that itself),
  and a typed interface. Fine for a prototype. The longer-term plan is
  tri's own helper.

### Others

- **attic** ([zhaofengli/attic](https://github.com/zhaofengli/attic),
  `7a19204d`, 2026-07-06): Apache-2.0 `LICENSE`; every crate is
  `publish = false`.
- **cachix** ([cachix/cachix](https://github.com/cachix/cachix)): Haskell,
  last commit 2026-12-29, licence not verified.
- **iets** ([numtide/iets](https://github.com/numtide/iets),
  `67fb8b23`, v0.5.1 2026-12-26): LGPL-2.1. Its `crates/store` has `drv`,
  `nar`, `path`, `hash`, `resolve`, and no sandbox code. tri already
  writes its own equivalents.

## Second pass: projects the first pass missed

Found on 2026-12-31 from searches for "Rust nix-daemon" and from
announcements. All of them except iets are MIT, Apache-2.0 or BSD, so
tri can copy them whatever licence it picks.

- **ekabuild** ([repo](https://github.com/ekala-project/ekabuild),
  `Cargo.toml`: `license = "MIT OR Apache-2.0"`). A Rust replacement for
  `nix-daemon`, Linux first. It has an unprivileged daemon, a
  per-build-subuid namespace sandbox (`ekabuild-sandbox`: seccomp,
  Landlock, `pasta` for fixed-output builds), substitution, GC, the
  worker, common and serve protocols, and one daemon-wide scheduler with
  placement and hedging over ssh, ssh-ng and iroh peers
  (`ekabuild-sched`, `ekabuild-peer`). It also has a BLAKE3/FastCDC
  CAS beside `/nix/store`. Its
  [status](https://github.com/ekala-project/ekabuild/blob/master/docs/status.md)
  (2026-12-27) reports 222 pass / 26 skip / 5 xfail on upstream Nix's
  functional suite against the C++ daemon's 227 / 26 / 0. It also
  reports differential builds identical to the C++ daemon's except for
  upstream non-determinism, and a 7-day VM soak ending about
  2027-01-03. It has not run outside VMs. It is the same plan as tri's,
  further along on correctness and not on scheduling data. Read its
  `docs/` and `research/` decision log before designing anything.
  `ekabuild-difftest` and `ekabuild-conformance` are the fidelity
  harness tri's step 1 needs.
- **tribuchet** ([repo](https://github.com/Mic92/tribuchet),
  [DESIGN.md](https://github.com/Mic92/tribuchet/blob/main/DESIGN.md),
  MIT). Remote builds driven by `external-builders`. Nix runs a shim
  that sends `build.json` to a hub, the hub schedules it onto a
  worker, and the worker runs the builder in its own Linux namespace
  sandbox, with a per-build cgroup when the cgroup is delegated and
  `pasta` networking for fixed-output builds. Outputs return as chunked
  NARs to the scratch paths, and Nix registers them. Its key point is
  that scratch paths are the same on both sides, so nothing is
  rewritten. That is tri's step 0, already built, with workers over
  gRPC and mTLS. Its README says it needs "a small patch for uid-range
  builds".
- **jdix** ([repo](https://github.com/jdx/jdix), MIT). An evaluator,
  store and builder with no daemon and no `/nix`.
  `crates/jdix-nix-build` builds under bubblewrap (Seatbelt on macOS)
  with the inputs mounted at their real store paths, multiple outputs
  and `__structuredAttrs`. It has differential tests against Nix in
  `crates/jdix-nix-runtime/tests/differential`. It is rootless and
  relocating, so its store side doesn't fit tri. Its builder and its
  tests do.
- **harmonia PR #849**: see the harmonia section. If it merges,
  harmonia becomes a building daemon under MIT.
- **rio-build** ([repo](https://github.com/Mic92/rio-build),
  BSD-3-Clause). A worker-protocol (`ssh-ng://`) build backend on
  Kubernetes with critical-path priority, locality placement weighted
  by transfer cost, size-class routing and a FastCDC/BLAKE3 CAS. Last
  push 2026-06-25. Read it for the scheduling, which overlaps
  `place.rs`.
- **sui** ([repo](https://github.com/pleme-io/sui), MIT). A Rust `nix`
  with a sandboxed local builder and reference scanning. Remote builds
  are `NotImplemented` per its
  [BUILDER-PLATFORM.md](https://docs.rs/crate/pleme-io-sui/latest/source/docs/BUILDER-PLATFORM.md).
  Low priority.
- **iets `connect+` backend**
  ([8384c3f](https://github.com/numtide/iets/commit/8384c3fa449a66c10994fd436bc44fe8f2d497bf),
  2026-12-30, not on `main` yet). It splits iets' builder backend into
  typed `nix.store.v1.StoreService` and `nix.build.v1.BuildService`
  protobuf services over ConnectRPC, with build graphs streamed in
  batches and no NAR or ATerm on the wire. If it lands, tri could serve
  it as iets' backend instead of reading a feed file. Only the
  `.proto` contract would need implementing, not iets code.
- Also seen, not studied: [numtide/nix-wire](https://github.com/numtide/nix-wire)
  (MIT, wire-protocol tools), [RNIX](https://github.com/hatake716/RNIX)
  (GPL-3.0, built on snix), [Quenix](https://github.com/ep0ll/Quenix)
  (GPL-3.0, created 2026-12-24),
  [sirius](https://github.com/NickCao/sirius) (MIT, dead since 2022),
  and a scheduler PR on nix-grpc-store
  ([#560](https://github.com/Mic92/nix-grpc-store/pull/560)), which tri's
  grpc executor talks to.

## What to copy first for step 1 (the sandboxed builder)

Ranked by value per day of work, keeping tri's licence open. The second
pass changes the order: ekabuild and tribuchet already have
permissively licensed sandboxes that work, so items 0a and 0b come
before writing one from Nix's source.

0a. **tribuchet's worker sandbox and its `external-builders` shim**
   (MIT). A stock daemon, tri owning the sandbox and cgroup: this is
   step 0.
0b. **ekabuild's `ekabuild-sandbox`, `ekabuild-build` and
   `ekabuild-difftest`** (MIT OR Apache-2.0). They are a more complete
   sandbox than tribuchet's (subuids, seccomp, Landlock) plus the
   differential harness.

1. **Nix's `registerOutputs` and `checkOutputs` as the spec**
   ([`derivation-builder-impl.cc`](https://github.com/NixOS/nix/blob/a8821cc7346955970803086a9345e8d8bae0b0b2/src/libstore/build/derivation-builder-impl.cc),
   [`derivation-check.cc`](https://github.com/NixOS/nix/blob/a8821cc7346955970803086a9345e8d8bae0b0b2/src/libstore/build/derivation-check.cc)).
   Canonicalisation, reference scanning and output checks decide whether
   tri's outputs match Nix's byte for byte. Write from the spec. Don't
   copy (LGPL).
2. **`harmonia-store-ref-scan` and `harmonia-file-nar` as git
   dependencies** (MIT). One pass over an output does NAR, `narHash` and
   references, which is what `AddToStoreNar` needs. This is also the
   piece that makes early import cheap: scan and hash the moment an
   output is final.
3. **The build environment from Nix's `initEnv` and
   `derivation-env-desugar.cc`, checked against snix's `attrs.rs`.**
   Structured attrs, `passAsFile`, `exportReferencesGraph`, and
   placeholders. Turn snix's test cases into tri tests by rewriting them
   from the same derivations.
4. **Nix's `linux-derivation-builder.cc` for the sandbox itself**, using
   `rustix`/`nix`, `libseccomp` and `landlock`. Start with user
   namespace, mount namespace, `pivot_root`, `/build`, fixed `/etc`,
   private network, then seccomp, then landlock. Put each build in its
   own cgroup, reusing tri's `cgroup.rs`, to replace the memory/io patch.
5. **Lix's `launch-builder` split** as the process shape: tri's
   scheduler sends a typed request to a small helper that does the
   privileged setup and execs the builder. It keeps the privileged part
   small and testable.
6. **`harmonia-store-remote` for `AddToStoreNar`**, only if tri's own
   client lacks the op. tri's `worker/` already speaks
   `AddMultipleToStore`.
7. **bubblewrap as a subprocess**, if a working sandbox is wanted before
   items 4 and 5 are done. No licence cost. Use snix's flag list as the
   reference.
8. **Later: lazy inputs** (Buildbarn's virtual filesystem, snix's FUSE
   castore) as the input-side counterpart of publishing outputs early.

Avoid for now: copying from snix, tvix or Hydra (GPL-3.0), anything from
NativeLink (FSL), and Hydra's LGPL-2.1-only crates.

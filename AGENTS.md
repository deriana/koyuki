# Repository Rules (`koyuki`)

## Mandatory Git Commit Rule
- **Every change made in this repository MUST be committed to Git immediately** with a clear Conventional Commit message (`feat:`, `fix:`, `docs:`, `chore:`, `refactor:`, `assets:`, `test:`) so all progress and modifications are cleanly tracked in git history.
- Keep commits atomic (one logical change per commit). Never leave uncommitted modifications at the end of a task.

## Architecture Boundaries
- `koyuki` is the **pure P2P networking, device identity/pairing, and channel-multiplexing core** of the Koyuki Ecosystem.
- **Non-VPN Hard Constraint:** Never introduce virtual network interfaces (`tun`/`wg`), routing table edits, DNS overrides, or Android `VpnService` — `koyuki` must coexist cleanly alongside **NetBird** on the work laptop and any active VPN on Android.
- Keep domain features (file manager UI, photo gallery, clipboard sync, remote app control, SRS/media sync) out of this repository; they belong in separate consumer repos that connect through `koyukid`'s Local IPC or `koyuki-ffi`.

## Walkthrough Maintenance Rule (`docs/WALKTHROUGH.md`)
- **Update `docs/WALKTHROUGH.md` only when architecture or user-facing surface changes:** e.g. adding/removing/splitting a crate or large module, adding a CLI command, changing IPC/FFI endpoints, or altering how devices/apps connect.
- **Skip updating `docs/WALKTHROUGH.md`** for pure bug fixes, internal refactors that preserve behavior, dependency bumps, or test-only changes.
- Keep explanations in `docs/WALKTHROUGH.md` short and in plain, non-technical language so the codebase stays easy to understand at a glance.

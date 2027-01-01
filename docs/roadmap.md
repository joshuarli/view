# Roadmap

This is the single plan for this repository: all current and future work, and the handoff for resuming it. Campaigns are sections below, and their items interleave in **Sequence**. "Resume the roadmap" means continue from **Status**.

## Status

External file changes refresh the current view without navigation: a single FSEvents stream over all tab roots (file-level events, `IgnoreSelf`, 0.2 s latency) classifies each batch by tab root and event flag. Content-only modifications refresh the stale entry's version, evict its thumbnails, and repaint; structural changes (add/remove/rename, root change, dropped events) reload only the affected tabs, preserving selection by path. Batches arriving during a trim operation defer and replay as a full rescan on finish. Verified by `cargo test --lib` (new `watch_relevance`/`version_is_stale` tests) and `external_changes_refresh_without_navigation` in `tests/app_regression.rs` (`--watcher-test`).

Native inline video trimming is complete and verified on macOS (2026-11-25). `T` or Trim Video… enters Apple's native trim UI for one ready local `.mp4`, `.m4v`, or `.mov` in the carousel. Trim offers a separately named copy or an explicit replace; cancel, a full-range selection, unsupported media, and any failure leave the original untouched. Passthrough export is validated before publication.

Verified: core, binary, app-interaction, UI-parity, and full `dist` suites; a native player regression covering `T`, cancel, native handle drag, Trim, replace confirmation, export, and player reload; `make lint`; `dist` build and packaging. A 1–4 second export of the checked-in H.264 fixture took 25 ms, produced 12,788 bytes, and reported exactly 1800/600 seconds at 640×360 with one video track.

Remaining verified limitations: boundaries can snap to encoded keyframes and edit lists; passthrough export cost scales with media size and storage; replacement is not undoable and refuses hard-linked sources; no browsing-performance measurements accompany this campaign. See [performance](performance.md#trimming-measurements).

Trim publication and browsing previews (2026-12-14): trimming no longer fails on filesystems that reject `renamex_np` flags with `ENOTSUP` (HFS+ rejects `RENAME_SWAP`), which fixes "operation not supported os error 45" when replacing the original. Publication now falls back to a hard-link backup plus rename, or an exclusive copy when hard links are unavailable, and keeps the untrimmed original for recovery if publication fails. Carousel folder previews report the accumulated subtree size instead of zero for folders that contain only folders, and every mutation drops cached thumbnails for changed paths before rebuilding catalogs.

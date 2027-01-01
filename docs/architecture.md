# Architecture

One AppKit window hosts multiple tabs. Each `Tab` owns a root directory, browser mode, catalog, selection, navigation history, preview session, and availability state. `AppState` owns the tabs, the active index, one session-wide move history, and the set of in-flight trash operations. A shared grid and carousel render the active tab.

## Catalog and navigation

`list_browser` and `scan_recursive` in `src/lib.rs` discover media. Browser listings put directories first by natural name, followed by files in descending size order. Recursive traversal visits child directories through a stack and returns the discovered media sorted by natural relative-path order. `directory_summary` counts a directory's direct visible entries and sums every regular file in its subtree; the carousel directory preview runs it while painting so a folder of folders reports its accumulated size instead of zero.

Navigation synchronously replaces a tab's catalog through `load_listing` and `show_listing` in `src/bin/app.rs`. `load_listing` carries a path-aware `ListingError` from `src/lib.rs` on failure and applies the tab's media filter — images, videos, or both — which folders always bypass. A failed listing keeps the previous catalog and marks the tab unavailable; the grid shows the error instead of a listing. There are no incremental scan batches, scan generations, or background directory workers. `after_navigation` updates the title, layout, Quick Look, scroll position, and tab bar.

After a trash or drag-move mutation rebuilds a tab's catalog, the selection advances to the item that followed the removed focus, clamped to the surviving listing; the grid document view shrinks to the new content size and the scroll origin is clamped into it.

`Catalog` stores selection membership, anchor, and focus by path. `PreviewSession` supplies Quick Look's URL list and selected index. Panel navigation updates catalog focus. Selection membership is sparse after insertion and across trash/undo cycles. Highlighting, dragging, rename reconciliation, and trash targets use membership; anchor and focus remain only for range gestures and restoration ordering.

There is no persistent catalog or filesystem watcher. Navigation rereads a directory; merely activating a tab keeps its existing catalog. `NSUserDefaults` stores the chosen view mode, the media filter, and `NSWindow` uses a frame autosave name.

## Images and video

The application owns `ThumbStore` in `src/bin/app.rs`, with FIFO eviction against `THUMBNAIL_CACHE_LIMIT` (96 MiB of estimated image data). Image and movie thumbnail keys include path, requested pixel size, file size, and modification time. Movie request bookkeeping and completion paths carry the same version; completions reject results for files whose version changed in flight and evict superseded versions of the same path.

Still images use ImageIO thumbnails with orientation transforms. `draw_rect` gathers visible cache misses; `decode_cg_thumbnails` joins concurrent decodes before drawing continues. A single preview miss decodes synchronously. This work therefore blocks the main event loop until it finishes.

Movies use asynchronous `QLThumbnailGenerator` requests, deduplicated by path, pixel size, and file version. Requests have no app-managed concurrency limit or navigation cancellation. Completions consult the file's current version before caching and refresh the current carousel selection.

`src/bin/app/player.rs` owns one reusable `AVPlayer`, its view, the selected item, and KVO observation. Loading a different movie removes the old item's status observer and replaces the player item. The `AVPlayerView` stays visible whenever a video is selected, including while it loads; the shared thumbnail image view stays hidden for videos and is used only for still images and folders. Space toggles playback or pending autoplay; after the item ends it seeks to the start before replaying. Loading a different movie pauses first, so a pending replay cannot start the newly selected item. A failed item can fall back to Quick Look. Grid mode and non-video selections release the item. Quick Look remains available through E for videos.

`src/bin/app/trim.rs` owns inline trimming. One main-thread operation records the source path and file identity, retained player item, trimming phase, playback position, export session, temporary directory, and save target. The player view accepts first responder only while trimming so AVKit's native trim controls receive keyboard input; browser navigation and file mutations refuse to run while the operation exists. Cancel and full-duration selections reset the item's playback end times without touching the file. Confirmed ranges are validated as rational times and exported asynchronously with `AVAssetExportPresetPassthrough` into a uniquely created temporary directory on the destination filesystem. Validation reloads source and output, compares duration within one second, track media types, dimensions, and format-description counts, and rechecks the source identity. Copies publish with `RENAME_EXCL`; replacement copies metadata, rechecks identity, uses `RENAME_SWAP`, then removes the original bytes now occupying the temporary path. Filesystems that reject those flags with `ENOTSUP` — HFS+ rejects `RENAME_SWAP`, for example — publish with a hard-link backup and an ordinary rename instead, which keeps the exclusive and never-lose-the-source guarantees; where hard links are also unavailable, the fallback temporarily renames the source aside and preserves it for recovery if publication fails. Replacement therefore never deletes the source before a validated output exists, but the identity check plus publication is not a compare-and-swap against arbitrary external writers. Hard-linked sources are rejected. After commit the normal mutation reconciliation rebuilds affected catalogs, drops cached thumbnails for changed paths, and same-path replacement forces the player to reload because ordinary loading intentionally ignores an unchanged path.

The exported `Scheduler`, `ThumbnailCache`, `TrashService`, and PNG decoder helpers in `src/lib.rs` have separate core tests. The application does not use them for thumbnail scheduling, cache ownership, or trash execution. Its still-image path does not call `decode_png` or `decode_png_native`.

## File operations and lifecycle

`trash_selected` calls `NSWorkspace.recycleURLs` with the selected items and receives original-to-Trash mappings asynchronously. Each operation carries its captured inputs; completion applies every returned mapping — successful moves included with a non-null error — removes only the moved files from affected tabs, records one window-wide transaction, shows the error, and keeps failed files in place. Navigation stays available during the move; undo and redo refuse to race a pending move of the same paths. After every trash, undo, and redo, each affected tab's listing is rebuilt from disk; a tab whose root cannot be listed shows an unavailable message instead of a stale or empty listing. The ownership design is in [the ownership design](rfc/VIEW-3-trash-operation-ownership.md).

Rename, drag moves, undo, and redo call `renamex_np` with `RENAME_EXCL`. Existing destinations are preserved, and cross-volume moves fail. Failed undo/redo entries stay on their original history stack for retry. Dropping a selection from the grid onto a directory cell moves the dragged folders and media into that directory. The drop is rejected when the target is not a directory, is one of the dragged items or its descendant, already contains an item with the same name, or overlaps a pending trash operation. Internal drags advertise Move inside the application and Copy outside it; the tab bar accepts only external navigation drops. A successful drag move records one window-wide transaction, so Undo and Redo restore or reapply it. Rename and directory moves reload all tabs, relocate roots and navigation paths, preserve sparse selections by relocating each selected path, update original and destination paths in move history, and mark a tab unavailable when its reload fails.

AppKit state belongs to the main thread. Quick Look thumbnail callbacks marshal successful results to the main queue. ImageIO workers own their `CGImage` until joined. The app has no termination coordinator that drains pending trash or thumbnail work. A trim export defers termination: window close, SIGINT, and SIGTERM wait for the export and validation to finish and for the temporary directory to be removed, with a bounded watchdog that cancels and cleans up instead of hanging. Closing the window quits the app (`applicationShouldTerminateAfterLastWindowClosed:`). When launched from a terminal (any of stdin/stdout/stderr is a tty and no internal test or benchmark flag is given), the process detaches with `posix_spawn` before touching AppKit: the parent exits 0 and a fresh child starts in its own session with the standard streams redirected to `/dev/null`, so the terminal returns immediately. Forking the current process instead left AVFoundation's decoders unusable in the child, so inline video never became ready for display after a terminal launch.

Every listed directory is reachable with both modes. The toolbar's Images / Videos / Both segmented control filters the listing and the choice persists in `NSUserDefaults`. After deletions, Quick Look edits, or a filter change rebuild the catalog, the listing is filtered the same way everywhere through `load_listing`.

The Quick Look panel advertises editing for images through private `QLPreviewPanelDelegate` SPI (`previewPanel:canEditItem:`, `previewPanel:saveModeForItem:`, `previewPanel:initialEditModeForItem:` and the didUpdate/didSave callbacks). macOS has no public editing API for the panel; Finder implements the same SPI. Save mode 1 (UpdateContents) overwrites the file in place, and edits refresh the tab so the catalog and thumbnails pick up the new file version. Video trimming no longer depends on this private Quick Look editing path.

AppKit provides native window, menu, focus, drag, Quick Look, and playback controls. Replacing it would require rebuilding those behaviors as well as the custom grid.

## Build and package

Build with the nightly pinned in `rust-toolchain.toml`. The `app` feature selects the native host. The `dist` profile enables fat LTO and retains debug information.

```sh
cargo build --profile dist --bin app --features app --locked
./target/dist/app ~/Pictures
cargo run --profile dist --bin app --features app -- --recursive ~/Pictures
sh scripts/package-app.sh
make install
```

Packaging creates `View.app`, copies `Info.plist` and the executable, and applies an ad-hoc signature. `make install` copies that bundle to `/Applications`; override the destination with `INSTALL_DIR=...`. Launch the installed executable as `/Applications/View.app/Contents/MacOS/view [directory]`. Launched from a terminal, View detaches before the prompt returns; closing the window quits the app. The manually dispatched release workflow publishes `View.app.tar.xz` (the bundle as a single tar.xz root) and `SHA256SUMS`; `usr` installs that archive directly.

## Testing

The commands are in [AGENTS.md](../AGENTS.md). Native dependencies and framework linkage require macOS; this repository does not currently provide a Linux test configuration.

`tests/integration.rs` exercises discovery and core catalog, scheduling, and trash helpers. `tests/ui_parity.rs` checks shortcuts, restore conflicts, native drag-item construction, and Quick Look movie thumbnails. Those helper tests do not exercise the application's asynchronous trash callback.

The `app` feature enables `tests/app_regression.rs`. It launches the real AppKit process for navigation, selection, Quick Look, layout, drag/drop, internal folder moves and their undo/redo, rename, mixed-result trash completion, sparse selection across trash/undo/rename, active-tab file drops, same-path movie replacement, inline playback, media filtering, delete selection advance, Quick Look editing support, and termination during an export through both window close and SIGTERM. File restoration uses an isolated simulated Trash. `--player-test` checks initial playback, pause, item changes, replay after EOF, navigation during the replay transition, release on grid mode, and that E pauses inline playback and opens Quick Look. Test fixtures live beneath `.work/tmp` and child processes are reaped by the test harness.

Internal test and benchmark launches use a fixed view mode and media filter, ignore stored preference values, and never persist changes, so an aborted run cannot leave state that breaks a later one. Cargo runs the non-AppKit test binaries in parallel; the two AppKit tests in `tests/app_regression.rs` serialize because they share window focus and the system Quick Look panel.

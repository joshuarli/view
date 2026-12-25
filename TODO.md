Prefix: VIEW
Next: 14
### VIEW-13 · P3 · No version output to name the installed build

- **Area:** Owned-tool CLI
- **Where:** `src/bin/app.rs`; `tests/app_regression.rs`; https://github.com/joshuarli/usr/blob/728d4a2b/dotfiles/base/.agents/standards/design-cli.md#owned-tools
- **Problem:** `view` has no `--version`, so nothing on the command line says which build is installed. Read in source; it runs only on macOS.
- **Recommendation:** Print the name, the version and the source revision embedded at build time for `--version`, and end it with the maintainer footer once when stdout is a terminal. Keep the redirected output one plain line. Test both on a PTY and redirected.
- **Acceptance:** A PTY test and a redirected test cover the version output, and the next release prints it.
- **Fix with:** none
- **Effort:** S


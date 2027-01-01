##! Verify the downloaded View.app.tar.xz artifact and write SHA256SUMS beside it.
cli main() {
  let root = p"."
  let dist = root / "dist"
  let archive = dist / "View.app.tar.xz"
  if archive.kind()? != "file" { fail "dist/View.app.tar.xz is missing" }
  let entries = run.text find dist -maxdepth 1 -type f
  if entries.lines() != ["dist/View.app.tar.xz"] { fail f"dist holds unexpected files: {entries}" }
  let members = run.text tar -tJf dist/View.app.tar.xz
  let stray = [line for line in members.lines() if !line.starts_with("View.app/")]
  if stray.len() > 0 or members.lines().is_empty() { fail f"archive does not hold exactly View.app: {members}" }
  let sum = run.text sha256sum dist/View.app.tar.xz
  let digest = sum.split(" ")[0]
  (dist / "SHA256SUMS").write(f"{digest}  View.app.tar.xz\n")?
  run sh -c "cd dist && sha256sum -c SHA256SUMS"
  print "verified View.app.tar.xz"
}

##! Package the built View.app as View.app.tar.xz and verify the release artifact.
cli main() {
  let root = p"."
  let app = root / "View.app"
  let out = root / "out"
  out.mkdir(parents: true)?
  run sh scripts/package-app.sh
  let executable = app / "Contents" / "MacOS" / "view"
  if executable.kind()? != "file" { fail "View.app/Contents/MacOS/view was not built" }
  let listed = run.text find View.app -type f
  let files = listed.lines()
  if "View.app/Contents/Info.plist" not in files or "View.app/Contents/MacOS/view" not in files or [f for f in files if f not in ["View.app/Contents/_CodeSignature/CodeResources", "View.app/Contents/Info.plist", "View.app/Contents/MacOS/view"]].len() > 0 { fail f"unexpected View.app contents: {listed}" }
  run env COPYFILE_DISABLE=1 tar -cJf out/View.app.tar.xz -C . View.app
  let members = run.text tar -tJf out/View.app.tar.xz
  let stray = [line for line in members.lines() if !line.starts_with("View.app/")]
  if stray.len() > 0 or members.lines().is_empty() { fail f"archive does not hold exactly View.app: {members}" }
  print "packaged out/View.app.tar.xz"
}

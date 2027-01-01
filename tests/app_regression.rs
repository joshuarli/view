#![cfg(target_os = "macos")]

mod support;

static GUI_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct TestProcess(std::process::Child);

impl Drop for TestProcess {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[test]
fn help_shows_maintainer_link_without_opening_app() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_app")).arg("--help").output().unwrap();
    assert!(output.status.success(), "help exited unsuccessfully: {}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("Maintained by Joshua Li: https://github.com/joshuarli/view"), "help omitted maintainer link: {stdout}");
}

#[test]
fn app_interactions() {
    let _gui = GUI_TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = support::TestDirectory::new("app-regression");
    let folder = root.join("folder");
    std::fs::create_dir_all(&folder).unwrap();
    let png = include_bytes!("fixtures/orientation.png");
    for name in ["a.png", "b.png", "c.png", "d.png", "e.png", "f.png", "g.png", "h.png"] { std::fs::write(folder.join(name), png).unwrap(); }
    std::fs::write(folder.join("weird % café.png"), png).unwrap();
    std::fs::write(root.join(".video.mp4"), include_bytes!("fixtures/trim-source.mp4")).unwrap();
    let stderr_path = root.join(".stderr");
    let stderr = std::fs::File::create(&stderr_path).unwrap();
    let mut child = TestProcess(std::process::Command::new(env!("CARGO_BIN_EXE_app"))
        .arg("--regression-test").arg(&*root)
        .stdout(std::process::Stdio::null()).stderr(stderr).spawn().unwrap());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let status = loop {
        if let Some(status) = child.0.try_wait().unwrap() { break status; }
        assert!(std::time::Instant::now() < deadline, "app regression timed out");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let stderr = std::fs::read_to_string(stderr_path).unwrap();
    assert!(status.success(), "app failed: {stderr}");
}

#[test]
fn external_changes_refresh_without_navigation() {
    let _gui = GUI_TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = support::TestDirectory::new("watcher");
    let png = include_bytes!("fixtures/orientation.png");
    std::fs::write(root.join("a.png"), png).unwrap();
    std::fs::write(root.join("b.png"), png).unwrap();
    let stderr_path = root.join(".stderr");
    let stderr = std::fs::File::create(&stderr_path).unwrap();
    let mut child = TestProcess(std::process::Command::new(env!("CARGO_BIN_EXE_app"))
        .arg("--watcher-test").arg(&*root)
        .stdout(std::process::Stdio::null()).stderr(stderr).spawn().unwrap());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);
    let status = loop {
        if let Some(status) = child.0.try_wait().unwrap() { break status; }
        assert!(std::time::Instant::now() < deadline, "watcher test timed out");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let stderr = std::fs::read_to_string(stderr_path).unwrap();
    assert!(status.success(), "watcher test failed: {stderr}");
}

#[test]
#[ignore = "hosted macOS runners lack the IOService-backed video acceleration this player scenario needs; re-enable when CI has a video-capable host"]
fn inline_video_playback() {
    let _gui = GUI_TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = support::TestDirectory::new("player");
    std::fs::write(root.join("clip.mp4"), include_bytes!("fixtures/trim-source.mp4")).unwrap();
    std::fs::write(root.join("next.mp4"), include_bytes!("fixtures/trim-source.mp4")).unwrap();
    let stderr_path = root.join(".stderr");
    let stderr = std::fs::File::create(&stderr_path).unwrap();
    let mut child = TestProcess(std::process::Command::new(env!("CARGO_BIN_EXE_app"))
        .arg("--player-test").arg(&*root)
        .stdout(std::process::Stdio::null()).stderr(stderr).spawn().unwrap());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let status = loop {
        if let Some(status) = child.0.try_wait().unwrap() { break status; }
        assert!(std::time::Instant::now() < deadline, "player test timed out");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let stderr = std::fs::read_to_string(stderr_path).unwrap();
    assert!(status.success(), "player test failed: {stderr}");
}

fn run_termination_scenario(flag: &str, tag: &str) {
    let _gui = GUI_TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = support::TestDirectory::new(tag);
    let original = include_bytes!("fixtures/trim-source.mp4");
    let clip = root.join("clip.mp4");
    std::fs::write(&clip, original).unwrap();
    let stderr_path = root.join(".stderr");
    let stderr = std::fs::File::create(&stderr_path).unwrap();
    let mut child = TestProcess(std::process::Command::new(env!("CARGO_BIN_EXE_app"))
        .arg(flag).arg(&*root)
        .stdout(std::process::Stdio::null()).stderr(stderr).spawn().unwrap());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);
    let status = loop {
        if let Some(status) = child.0.try_wait().unwrap() { break status; }
        assert!(std::time::Instant::now() < deadline, "termination test timed out");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let stderr = std::fs::read_to_string(stderr_path).unwrap();
    assert!(status.success(), "app failed: {stderr}");
    let leftovers: Vec<String> = std::fs::read_dir(&*root).unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".view-trim-"))
        .collect();
    assert!(leftovers.is_empty(), "termination left temporary export directories: {leftovers:?}");
    let size = std::fs::metadata(&clip).unwrap().len();
    assert!(size < original.len() as u64, "termination waited for the export to finish");
}

#[test]
#[ignore = "hosted macOS runners lack the IOService-backed video acceleration this trim scenario needs; re-enable when CI has a video-capable host"]
fn termination_waits_for_trim_export() {
    run_termination_scenario("--termination-test", "termination");
}

#[test]
#[ignore = "hosted macOS runners lack the IOService-backed video acceleration this trim scenario needs; re-enable when CI has a video-capable host"]
fn sigterm_waits_for_trim_export() {
    run_termination_scenario("--termination-signal-test", "sigterm-termination");
}

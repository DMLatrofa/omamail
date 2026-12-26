use super::*;
use std::{fs, os::unix::fs::PermissionsExt};

const URL: &str = "https://example.org/confirmed";

fn script(name: &str, body: &str) {
    fs::write(name, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
    fs::set_permissions(name, fs::Permissions::from_mode(0o700)).unwrap();
}

// Give each scenario its own compositor, desktop entries and process state.
// Do not change PATH for other tests or talk to the developer's desktop.
fn isolated(test: fn()) {
    if std::env::var_os("OMAMAIL_WORKSPACE_TEST").is_none() {
        let dir = std::env::temp_dir().join(browser_title().unwrap());
        fs::create_dir(&dir).unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .current_dir(&dir)
            .env_clear()
            .env("OMAMAIL_WORKSPACE_TEST", "1")
            .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
            .env("HOME", &dir)
            .env("XDG_DATA_HOME", &dir)
            .env("XDG_DATA_DIRS", dir.join("system"))
            .output()
            .unwrap();
        let ran = dir.join("done").exists();
        fs::remove_dir_all(dir).unwrap();
        assert!(
            ran && result.status.success(),
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    fs::create_dir("applications").unwrap();
    fs::write("pid", std::process::id().to_string()).unwrap();
    script("xdg-settings", "exit 1");
    script("omarchy-cmd-default-browser", "echo firefox.desktop");
    script(
        "hyprctl",
        r#"
case "$1 $2" in
  "-j clients")
    [ ! -f wrong-browser ] || exit 1
    [ ! -f offline ] || exit 1
    printf '[{"pid":%s,"address":"0x1","initialTitle":"Omamail","workspace":{"name":"special:omamail-inbox"}}' "$(cat pid)"
    for window in bootstrap link; do
      if [ -f "$window" ]; then
        printf ',{"pid":4242,"address":"0x%s","title":"%s","workspace":{"name":"special:omamail-inbox"}}' "$(cat "$window.id")" "$(cat "$window")"
      fi
    done
    echo ']'
    # Chromium maps the link just after the first release snapshot.
    if [ -f moving ] && [ -f late ]; then mv late link; fi ;;
  "-j monitors")
    name=special:omamail-inbox
    if [ -f hidden ]; then name=""; fi
    printf '[{"focused":true,"activeWorkspace":{"id":1},"specialWorkspace":{"name":"%s"}}]\n' "$name" ;;
  eval*toggle_special*) touch hidden; echo ok ;;
  eval*window.move*address:0x1*) touch moving; echo ok ;;
  eval*window.move*address:0x3*) touch returned; echo ok ;;
  eval*) echo ok ;;
  *) exit 1 ;;
esac"#,
    );
    test();
    fs::write("done", "").unwrap();
}

#[test]
fn window_mode_recovers_a_browser_after_losing_contact_with_hyprland() {
    isolated(|| {
        script("omarchy-cmd-default-browser", "echo chromium.desktop");
        fs::write("applications/chromium.desktop", "[Desktop Entry]\nExec=chromium %U\n[Desktop Action private]\nExec=chromium --incognito\n").unwrap();
        fs::write("bootstrap.id", "2").unwrap();
        fs::write("link.id", "3").unwrap();
        script(
            "chromium",
            r#"echo "$1" | sed -E 's/.*Omamail%20([0-9a-f]{24}).*/Omamail \1/' > bootstrap"#,
        );
        let (sender, mut browser) = UnixStream::pair().unwrap();
        let listener = std::thread::spawn(move || {
            let mut request = String::new();
            browser.read_to_string(&mut request).unwrap();
            assert!(request.ends_with(URL));
            let title = request
                .split('\0')
                .find_map(|s| s.strip_prefix("--window-name="))
                .unwrap();
            fs::write("late", title).unwrap();
            fs::write("offline", "").unwrap();
            browser.write_all(b"ACK").unwrap();
        });
        let result = open_link_with(URL, |pid| {
            assert_eq!(pid, 4242);
            Ok(sender)
        });
        listener.join().unwrap();
        assert_eq!(result, Err("workspace_placement_failed"));
        fs::remove_file("offline").unwrap();
        assert_eq!(present(false), Ok("window"));
        assert!(
            Path::new("returned").exists(),
            "the delivered link was stranded in the hidden workspace"
        );
    });
}

#[test]
fn external_reopen_accepts_new_links_and_keeps_old_ones_canceled() {
    isolated(|| {
        assert_eq!(open_link(URL), Ok(false));
        assert_eq!(hide(), Ok(true));
        assert!(open_link(URL).is_err());
        fs::remove_file("hidden").unwrap();
        assert_eq!(open_link(URL), Ok(false));
        assert!(link_visibility(0).is_err());
    });
}

#[test]
fn failed_discovery_delegates_only_while_visible() {
    isolated(|| {
        script("omarchy-cmd-default-browser", "exit 1");
        assert_eq!(open_link(URL), Ok(false));
        fs::write("hidden", "").unwrap();
        assert!(open_link(URL).is_err());
    });
}

#[test]
fn a_profile_override_never_launches_the_stock_browser() {
    isolated(|| {
        script("omarchy-cmd-default-browser", "echo chromium.desktop");
        script("chromium", "touch wrong-browser");
        fs::create_dir_all("system/applications").unwrap();
        fs::write(
            "system/applications/chromium.desktop",
            "[Desktop Entry]\nExec=chromium %U\n",
        )
        .unwrap();
        for command in [
            "/opt/work/launch %U",
            "chromium --profile-directory=Work %u",
        ] {
            fs::write(
                "applications/chromium.desktop",
                format!("[Desktop Entry]\nExec={command}\n"),
            )
            .unwrap();
            let result = open_link(URL);
            assert!(!Path::new("wrong-browser").exists());
            assert_eq!(result, Ok(false));
        }
    });
}

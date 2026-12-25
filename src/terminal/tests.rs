use super::pty::TerminalState;
use super::shell::prompt_number;
use super::*;
#[test]
fn selection_preserves_multiline_quotes_and_continuation() {
    let command = "printf '%s\\n' 'hello' \\\r\n 'world'\r\nprintf '%s' \"中文\"";
    let payload = selected_payload(command).unwrap();
    let text = String::from_utf8(payload).unwrap();
    assert!(text.starts_with("eval -- $'"));
    assert!(text.contains("\\\\\\n"));
    assert!(text.contains("中文"));
    assert!(text.ends_with("'\r"));
    assert!(!text[..text.len() - 1].contains(['\r', '\n']));
    assert!(selected_payload("bad\u{1b}").is_err());
}
#[test]
fn prompt_marker_and_terminal_output() {
    let mut s = TerminalState::new(PtySize {
        rows: 4,
        cols: 40,
        pixel_width: 0,
        pixel_height: 0,
    });
    s.process(b"first\r\nsecond\r\nthird\r\nfourth\r\nfifth\r\nsixth\r\nseventh\r\neighth\r\nninth\r\ntenth\r\n");
    s.process(b"\x1b[31m[bash:2:0] ~ $ \x1b[0m");
    assert_eq!(s.prompt, 2);
    let output = s.output();
    assert!(output.contains("first") && output.contains("fifth") && output.contains("tenth"));
    assert!(!output.contains('\u{1b}'));
    assert_eq!(prompt_number("[bash:xyz:0] $"), None);
}
fn check_interrupt(panel: &mut TerminalPanel, bash: &str, ctx: &Context) {
    let prompt = panel.prompt();
    panel.input = "sleep 30".into();
    panel.submit_manual(bash, ctx);
    let wait = Instant::now() + Duration::from_secs(2);
    while Instant::now() < wait {
        panel.tick(ctx);
        if panel.output.contains("sleep 30") {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    thread::sleep(Duration::from_millis(150));
    assert_eq!(
        panel.prompt(),
        prompt,
        "sleep must be running before interrupt"
    );
    panel.interrupt();
    let end = Instant::now() + Duration::from_secs(8);
    while Instant::now() < end {
        panel.tick(ctx);
        if panel.ready() && panel.prompt() > prompt {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        panel.ready() && panel.prompt() > prompt,
        "Ctrl+C did not interrupt foreground command: {}",
        panel.output
    );
}
fn check_update_stop(panel: &mut TerminalPanel, bash: &str, ctx: &Context) {
    let prompt = panel.prompt();
    panel.input = "sleep 30".into();
    panel.submit_manual(bash, ctx);
    thread::sleep(Duration::from_millis(150));
    panel.tick(ctx);
    assert_eq!(panel.prompt(), prompt, "command must still be running");
    let now = Instant::now();
    panel.stop_for_update();
    assert!(
        now.elapsed() < Duration::from_secs(2),
        "update must not wait for command completion"
    );
    assert!(!panel.is_connected());
    assert!(panel.notice.contains("升级"));
}
#[cfg(windows)]
#[test]
fn windows_conpty_git_bash_smoke() {
    let Some(bash) = detect_bash() else {
        assert!(
            std::env::var_os("GITHUB_ACTIONS").is_none(),
            "Git Bash should be installed on Windows CI"
        );
        return;
    };
    let ctx = Context::default();
    let mut panel = TerminalPanel::default();
    panel.execute("cd /\nprintf '%s\\n' 'RUSTTODO_PTY_OK'\npwd", &bash, &ctx);
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        panel.tick(&ctx);
        if panel.ready() && panel.sent_prompt > 0 && panel.output.contains("RUSTTODO_PTY_OK") {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    assert!(
        panel.ready() && panel.sent_prompt > 0,
        "{}\n{}",
        panel.notice,
        panel.output
    );
    assert!(
        panel
            .output
            .lines()
            .any(|line| line.trim() == "RUSTTODO_PTY_OK"),
        "{}",
        panel.output
    );
    let before = panel.prompt();
    panel.input = "pwd".into();
    panel.submit_manual(&bash, &ctx);
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end && panel.prompt() <= before {
        panel.tick(&ctx);
        thread::sleep(Duration::from_millis(20));
    }
    panel.tick(&ctx);
    assert!(panel.prompt() > before, "{}", panel.output);
    assert!(
        panel
            .output
            .lines()
            .filter(|line| line.trim() == "/")
            .count()
            >= 2,
        "{}",
        panel.output
    );
    check_interrupt(&mut panel, &bash, &ctx);
    check_update_stop(&mut panel, &bash, &ctx);
    assert!(!panel.is_connected());
}

#[cfg(unix)]
#[test]
fn real_bash_pty_executes_note_and_preserves_working_directory() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = Context::default();
    let mut panel = TerminalPanel::default();
    let cmd = format!(
        "cd '{}'\nprintf '%s\\n' '中文 test'\npwd",
        dir.path().display()
    );
    panel.execute(&cmd, "/bin/bash", &ctx);
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        panel.tick(&ctx);
        if panel.ready() && panel.sent_prompt > 0 && panel.output.contains("中文 test") {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    assert!(panel.ready() && panel.sent_prompt > 0, "{}", panel.output);
    assert!(panel.output.contains("中文 test"));
    assert!(panel.output.contains(&dir.path().display().to_string()));
    let before = panel.prompt();
    panel.input = "pwd".into();
    panel.submit_manual("/bin/bash", &ctx);
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until && panel.prompt() <= before {
        panel.tick(&ctx);
        thread::sleep(Duration::from_millis(20));
    }
    assert!(panel.prompt() > before);
    panel.tick(&ctx);
    // The directory appears in actual pwd output twice (in addition to the command echo).
    assert!(
        panel
            .output
            .matches(&dir.path().display().to_string())
            .count()
            >= 2
    );
    check_interrupt(&mut panel, "/bin/bash", &ctx);
    check_update_stop(&mut panel, "/bin/bash", &ctx);
    assert!(!panel.is_connected());
}

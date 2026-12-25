use super::release::{
    file_sha256, parse_version, select_release, verify_file, INSTALLER, MAX_FILE, REPO,
};
use super::*;
use sha2::{Digest, Sha256};
fn metadata(tag: &str, url: &str, hash: &str, size: u64, pre: bool) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({"tag_name":tag,"draft":false,"prerelease":pre,
        "assets":[{"name":INSTALLER,"browser_download_url":url,"digest":format!("sha256:{hash}"),"size":size,"state":"uploaded"}]})).unwrap()
}
#[test]
fn versions_and_strict_release_metadata() {
    let hash = "a".repeat(64);
    let tag = "v1.0.10";
    let url = format!("https://github.com/{REPO}/releases/download/{tag}/{INSTALLER}");
    let good = metadata(tag, &url, &hash, 1000, false);
    let selected = select_release(&good, "1.0.9").unwrap().unwrap();
    assert_eq!(selected.version, "1.0.10");
    assert_eq!(selected.url, url);
    assert_eq!(selected.size, 1000);
    assert_eq!(selected.sha256, hash);
    assert!(select_release(&good, "1.0.10").unwrap().is_none());
    assert!(select_release(&good, "1.1.0").unwrap().is_none());
    assert!(select_release(
        &metadata(tag, "https://evil.invalid/x.exe", &hash, 1000, false),
        "1.0.9"
    )
    .is_err());
    assert!(select_release(&metadata(tag, &url, "not-a-hash", 1000, false), "1.0.9").is_err());
    assert!(select_release(&metadata(tag, &url, &hash, MAX_FILE + 1, false), "1.0.9").is_err());
    assert!(
        select_release(&metadata(tag, &url, &hash, 1000, true), "1.0.9")
            .unwrap()
            .is_none()
    );
    assert!(parse_version("1.0.1-beta").is_none());
    assert!(parse_version("01.0.0").is_none());
}
#[test]
fn checksum_and_pe_mismatch_are_rejected() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("file.exe");
    let bytes = b"MZfixture";
    fs::write(&p, bytes).unwrap();
    let hash = format!("{:x}", Sha256::digest(bytes));
    assert!(verify_file(&p, bytes.len() as u64, &hash).is_ok());
    assert!(verify_file(&p, bytes.len() as u64 + 1, &hash).is_err());
    fs::write(&p, b"MZchanged").unwrap();
    assert!(verify_file(&p, bytes.len() as u64, &hash).is_err());
    fs::write(&p, b"not an exe").unwrap();
    let digest = file_sha256(&p).unwrap();
    assert!(verify_file(&p, 10, &digest).is_err());
}
#[test]
fn pending_update_only_blocks_on_persistence_error() {
    let dir = tempfile::tempdir().unwrap();
    let installer = dir.path().join(INSTALLER);
    fs::write(&installer, b"MZfixture").unwrap();
    let mut ui = UpdateUi::default();
    ui.pending = Some(Ready {
        version: "99.0.0".into(),
        path: installer.clone(),
        size: 9,
        sha256: "a".repeat(64),
    });
    let ctx = eframe::egui::Context::default();
    ui.receive(&ctx);
    assert!(ui.has_pending());
    assert!(!ui.install_pending(&ctx, Err("草稿保存失败".into())));
    assert!(ui.error && ui.can_check() && !ui.installing);
    assert!(ui.status.contains("草稿保存失败"));
}
#[test]
fn verified_download_restarts_immediately_after_persistence() {
    let dir = tempfile::tempdir().unwrap();
    let installer = dir.path().join(INSTALLER);
    let mut ui = UpdateUi::default();
    let ctx = eframe::egui::Context::default();
    let (tx, rx) = mpsc::channel();
    ui.receiver = Some(rx);
    ui.busy = true;
    tx.send(Event::Ready(Ready {
        version: "99.0.0".into(),
        path: installer,
        size: 9,
        sha256: "a".repeat(64),
    }))
    .unwrap();
    let mut launched = false;
    let out = ctx.run(eframe::egui::RawInput::default(), |ctx| {
        ui.receive(ctx);
        assert!(ui.has_pending());
        assert!(ui.install_pending_with(ctx, Ok(()), |asset| {
            assert_eq!(asset.version, "99.0.0");
            launched = true;
            Ok(())
        }));
    });
    assert!(launched && ui.installing && !ui.has_pending());
    assert!(out
        .viewport_output
        .get(&eframe::egui::ViewportId::ROOT)
        .unwrap()
        .commands
        .iter()
        .any(|c| matches!(c, eframe::egui::ViewportCommand::Close)));
}
#[test]
fn manual_restart_button_works_during_update_check_and_closes_once() {
    use eframe::egui::{self, Event, PointerButton, Pos2, RawInput, ViewportCommand, ViewportId};
    let ctx = egui::Context::default();
    let mut updates = UpdateUi {
        busy: true,
        ..Default::default()
    };
    let mut center = Pos2::ZERO;
    let mut frame = |events| {
        ctx.run(
            RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    center = updates.restart_button(ui).rect.center();
                });
            },
        )
    };
    let _ = frame(vec![]);
    let _ = frame(vec![]);
    // The first two frames establish widget layout before applying input.
    drop(frame);
    let pointer = center;
    let event = |pressed| Event::PointerButton {
        pos: pointer,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [
        vec![Event::PointerMoved(pointer), event(true)],
        vec![event(false)],
    ] {
        let _ = ctx.run(
            RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let _ = updates.restart_button(ui);
                });
            },
        );
    }
    assert!(updates.take_restart_request());
    assert!(!updates.take_restart_request());
    let mut launched = 0;
    let output = ctx.run(RawInput::default(), |ctx| {
        assert!(updates.restart_now_with(ctx, Ok(()), || {
            launched += 1;
            Ok(())
        }));
        assert!(updates.restart_now_with(ctx, Ok(()), || panic!("already restarting")));
    });
    assert_eq!(launched, 1);
    assert!(updates.installing);
    assert!(output.viewport_output[&ViewportId::ROOT]
        .commands
        .iter()
        .any(|c| matches!(c, ViewportCommand::Close)));
}
#[test]
fn manual_restart_keeps_app_open_if_persist_or_launch_fails() {
    let ctx = eframe::egui::Context::default();
    let mut updates = UpdateUi::default();
    let output = ctx.run(eframe::egui::RawInput::default(), |ctx| {
        assert!(
            !updates.restart_now_with(ctx, Err("草稿保存失败".into()), || {
                panic!("must not launch while data is unsaved")
            })
        );
        assert!(!updates.installing);
        assert_eq!(updates.restart_error.as_deref(), Some("草稿保存失败"));
        assert!(!updates.restart_now_with(ctx, Ok(()), || { Err("启动失败".into()) }));
        assert_eq!(updates.restart_error.as_deref(), Some("启动失败"));
    });
    assert!(!output.viewport_output[&eframe::egui::ViewportId::ROOT]
        .commands
        .iter()
        .any(|c| matches!(c, eframe::egui::ViewportCommand::Close)));
}
#[cfg(windows)]
#[test]
fn live_public_release_download() {
    if std::env::var("TODO_TEST_LIVE_RELEASE").as_deref() != Ok("1") {
        return;
    }
    let (tx, _rx) = mpsc::channel();
    let ctx = eframe::egui::Context::default();
    // No installer is executed; validate an actual public older release end-to-end.
    let ready = download_latest("1.0.0", &tx, &ctx)
        .expect("public HTTPS download")
        .expect("published release");
    verify_file(&ready.path, ready.size, &ready.sha256).unwrap();
    fs::remove_dir_all(ready.path.parent().unwrap()).unwrap();
}

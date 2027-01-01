//! System Tray icon for `koyukid` (Windows Win32 tray + Linux StatusNotifierItem D-Bus)
//! showing live peer status, a one-click "Prune Revoked Peers" action, and clean Quit.

#![cfg(any(windows, target_os = "linux"))]

use koyuki_core::KoyukiNode;
use koyuki_proto::PeerStatus;
use tokio::sync::oneshot;

const ICON_SIZE: usize = 32;

fn snapshot_counts(node: &KoyukiNode) -> (usize, usize, usize) {
    let all = node.peers().list();
    let mut trusted = 0usize;
    let mut revoked = 0usize;
    let mut online = 0usize;
    for rec in all {
        match rec.status {
            PeerStatus::Trusted => {
                trusted += 1;
                if node.peer_presence(&rec.node_id).state == "online" {
                    online += 1;
                }
            }
            PeerStatus::Revoked => revoked += 1,
        }
    }
    (online, trusted, revoked)
}

fn format_status(name: &str, online: usize, trusted: usize, revoked: usize) -> String {
    if revoked > 0 {
        format!("Koyuki ({name}) — {online}/{trusted} online · {revoked} revoked")
    } else {
        format!("Koyuki ({name}) — {online}/{trusted} online")
    }
}

fn format_prune_label(revoked: usize) -> String {
    if revoked > 0 {
        format!("Prune Revoked Peers ({revoked})")
    } else {
        "Prune Revoked Peers (0)".into()
    }
}

/// Generate a crisp 32x32 RGBA Koyuki brand badge (`#b3bee2` / `#ffffff` / `#22303f`) with live status dot.
fn build_koyuki_rgba(has_online_peer: bool) -> Vec<u8> {
    let mut rgba = vec![0u8; ICON_SIZE * ICON_SIZE * 4];
    let bg = [0xb3u8, 0xbe, 0xe2, 0xff];
    let white = [0xffu8, 0xff, 0xff, 0xff];
    let navy = [0x22u8, 0x30, 0x3f, 0xff];
    let blush = [0xf3u8, 0xc9, 0xd2, 0xff];
    let dot = if has_online_peer {
        [0x22u8, 0xc5, 0x5e, 0xff] // green
    } else {
        [0xeau8, 0xb3, 0x08, 0xff] // amber
    };

    for y in 0..ICON_SIZE {
        for x in 0..ICON_SIZE {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            let dx = (fx - 16.0).abs() - 9.0;
            let dy = (fy - 16.0).abs() - 9.0;
            if dx.max(0.0).hypot(dy.max(0.0)) > 6.0 {
                continue;
            }

            let mut col = bg;

            let head = ((fx - 16.0) / 9.5).powi(2) + ((fy - 19.0) / 7.5).powi(2) <= 1.0;
            let left_ear = (9.0..=14.5).contains(&fx)
                && (7.0..=15.0).contains(&fy)
                && (fy - 7.0) >= (fx - 10.5).abs() * 1.4;
            let right_ear = (17.5..=23.0).contains(&fx)
                && (7.0..=15.0).contains(&fy)
                && (fy - 7.0) >= (fx - 21.5).abs() * 1.4;
            if head || left_ear || right_ear {
                col = white;
            }

            if ((fx - 10.0) / 2.0).powi(2) + ((fy - 21.5) / 1.4).powi(2) <= 1.0
                || ((fx - 22.0) / 2.0).powi(2) + ((fy - 21.5) / 1.4).powi(2) <= 1.0
            {
                col = blush;
            }

            let in_tri = (15.5..=22.5).contains(&fy) && (fx - 16.0).abs() <= (fy - 14.5) * 0.58;
            let inner_hole =
                (18.0..=20.8).contains(&fy) && (fx - 16.0).abs() <= (fy - 17.5) * 0.45;
            if in_tri && !inner_hole {
                col = navy;
            }

            let d_dot = (fx - 26.0).hypot(fy - 26.0);
            if d_dot <= 4.8 {
                col = if d_dot <= 3.6 { dot } else { navy };
            }

            let idx = (y * ICON_SIZE + x) * 4;
            rgba[idx..idx + 4].copy_from_slice(&col);
        }
    }

    rgba
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tracing::{info, warn};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIconBuilder};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, KillTimer, MSG, PostThreadMessageW, SetTimer,
        TranslateMessage, WM_QUIT, WM_TIMER,
    };

    pub struct TrayHandle {
        thread_id: u32,
        stop: Arc<AtomicBool>,
        join: Option<std::thread::JoinHandle<()>>,
    }

    impl TrayHandle {
        pub async fn shutdown(mut self) {
            self.stop.store(true, Ordering::SeqCst);
            unsafe {
                PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
            }
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }

    pub async fn spawn_tray(node: KoyukiNode) -> Option<(TrayHandle, oneshot::Receiver<()>)> {
        let (quit_tx, quit_rx) = oneshot::channel();
        let (tid_tx, tid_rx) = std::sync::mpsc::channel::<Result<u32, String>>();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = stop.clone();

        let join = std::thread::Builder::new()
            .name("koyukid-tray".into())
            .spawn(move || {
                let tid = unsafe { GetCurrentThreadId() };
                let device_name = node.device_meta().name;

                let (online, trusted, revoked) = snapshot_counts(&node);
                let status_item = MenuItem::new(
                    format_status(&device_name, online, trusted, revoked),
                    false,
                    None,
                );
                let prune_item = MenuItem::new(format_prune_label(revoked), revoked > 0, None);
                let quit_item = MenuItem::new("Quit Koyuki", true, None);

                let menu = Menu::new();
                let _ = menu.append(&status_item);
                let _ = menu.append(&PredefinedMenuItem::separator());
                let _ = menu.append(&prune_item);
                let _ = menu.append(&quit_item);

                let icon =
                    Icon::from_rgba(build_koyuki_rgba(online > 0), ICON_SIZE as u32, ICON_SIZE as u32)
                        .expect("valid 32x32 RGBA tray icon");
                let tray = match TrayIconBuilder::new()
                    .with_menu(Box::new(menu))
                    .with_tooltip(format_status(&device_name, online, trusted, revoked))
                    .with_icon(icon)
                    .build()
                {
                    Ok(t) => t,
                    Err(err) => {
                        let _ = tid_tx.send(Err(err.to_string()));
                        return;
                    }
                };

                let _ = tid_tx.send(Ok(tid));

                let timer_id = unsafe { SetTimer(std::ptr::null_mut() as HWND, 1, 1500, None) };
                let mut last = (online, trusted, revoked);
                let mut quit_tx = Some(quit_tx);
                let menu_rx = MenuEvent::receiver();

                let mut msg: MSG = unsafe { std::mem::zeroed() };
                while !stop_clone.load(Ordering::SeqCst) {
                    let ret = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
                    if ret <= 0 {
                        break;
                    }
                    unsafe {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }

                    while let Ok(ev) = menu_rx.try_recv() {
                        if ev.id == prune_item.id() {
                            match node.peers().prune_revoked(None) {
                                Ok(removed) => {
                                    info!(count = removed.len(), "pruned revoked peers from tray");
                                }
                                Err(err) => {
                                    warn!("tray prune failed: {err:#}");
                                }
                            }
                        } else if ev.id == quit_item.id() {
                            if let Some(tx) = quit_tx.take() {
                                let _ = tx.send(());
                            }
                            stop_clone.store(true, Ordering::SeqCst);
                            break;
                        }
                    }

                    if msg.message == WM_TIMER {
                        let cur = snapshot_counts(&node);
                        if cur != last {
                            let text = format_status(&device_name, cur.0, cur.1, cur.2);
                            let _ = tray.set_tooltip(Some(&text));
                            status_item.set_text(&text);
                            prune_item.set_text(format_prune_label(cur.2));
                            prune_item.set_enabled(cur.2 > 0);
                            if (cur.0 > 0) != (last.0 > 0) {
                                let next_icon = Icon::from_rgba(
                                    build_koyuki_rgba(cur.0 > 0),
                                    ICON_SIZE as u32,
                                    ICON_SIZE as u32,
                                )
                                .expect("valid 32x32 RGBA tray icon");
                                let _ = tray.set_icon(Some(next_icon));
                            }
                            last = cur;
                        }
                    }
                }

                if timer_id != 0 {
                    unsafe {
                        KillTimer(std::ptr::null_mut() as HWND, timer_id);
                    }
                }
                drop(tray);
            })
            .ok()?;

        match tid_rx.recv() {
            Ok(Ok(thread_id)) => Some((
                TrayHandle {
                    thread_id,
                    stop,
                    join: Some(join),
                },
                quit_rx,
            )),
            Ok(Err(err)) => {
                warn!("failed to create Windows system tray icon: {err}");
                None
            }
            Err(_) => None,
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use ksni::TrayMethods;
    use std::time::Duration;
    use tracing::{info, warn};

    struct KoyukiLinuxTray {
        node: KoyukiNode,
        device_name: String,
        online: usize,
        trusted: usize,
        revoked: usize,
        quit_tx: Option<oneshot::Sender<()>>,
    }

    impl ksni::Tray for KoyukiLinuxTray {
        fn id(&self) -> String {
            "koyuki".into()
        }

        fn title(&self) -> String {
            "Koyuki".into()
        }

        fn category(&self) -> ksni::Category {
            ksni::Category::SystemServices
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let mut data = build_koyuki_rgba(self.online > 0);
            for px in data.as_chunks_mut::<4>().0 {
                px.rotate_right(1); // RGBA -> ARGB32 network byte order for StatusNotifierItem
            }
            vec![ksni::Icon {
                width: ICON_SIZE as i32,
                height: ICON_SIZE as i32,
                data,
            }]
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                title: "Koyuki".into(),
                description: format_status(&self.device_name, self.online, self.trusted, self.revoked),
                ..Default::default()
            }
        }

        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            use ksni::menu::{MenuItem, StandardItem};
            vec![
                StandardItem {
                    label: format_status(&self.device_name, self.online, self.trusted, self.revoked),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: format_prune_label(self.revoked),
                    enabled: self.revoked > 0,
                    activate: Box::new(|this: &mut Self, _| {
                        match this.node.peers().prune_revoked(None) {
                            Ok(removed) => {
                                info!(count = removed.len(), "pruned revoked peers from tray");
                                let (o, t, r) = snapshot_counts(&this.node);
                                this.online = o;
                                this.trusted = t;
                                this.revoked = r;
                            }
                            Err(err) => warn!("tray prune failed: {err:#}"),
                        }
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Quit Koyuki".into(),
                    activate: Box::new(|this: &mut Self, _| {
                        if let Some(tx) = this.quit_tx.take() {
                            let _ = tx.send(());
                        }
                    }),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    pub struct TrayHandle {
        handle: ksni::Handle<KoyukiLinuxTray>,
        refresh_task: tokio::task::JoinHandle<()>,
    }

    impl TrayHandle {
        pub async fn shutdown(self) {
            self.refresh_task.abort();
            self.handle.shutdown().await;
        }
    }

    pub async fn spawn_tray(node: KoyukiNode) -> Option<(TrayHandle, oneshot::Receiver<()>)> {
        let (quit_tx, quit_rx) = oneshot::channel();
        let (online, trusted, revoked) = snapshot_counts(&node);
        let tray = KoyukiLinuxTray {
            device_name: node.device_meta().name,
            node: node.clone(),
            online,
            trusted,
            revoked,
            quit_tx: Some(quit_tx),
        };

        // assume_sni_available(true) lets koyukid register cleanly even when started before Hyprland/koyukishell.
        let handle = match tray.assume_sni_available(true).spawn().await {
            Ok(h) => h,
            Err(err) => {
                warn!("Linux StatusNotifierItem tray unavailable (headless/no D-Bus?): {err}");
                return None;
            }
        };

        let mut pres_rx = node.subscribe_presence();
        let update_handle = handle.clone();
        let refresh_task = tokio::spawn(async move {
            let mut last = (online, trusted, revoked);
            let mut tick = tokio::time::interval(Duration::from_secs(3));
            loop {
                tokio::select! {
                    _ = pres_rx.recv() => {}
                    _ = tick.tick() => {}
                }
                let cur = snapshot_counts(&node);
                if cur != last {
                    last = cur;
                    let _ = update_handle
                        .update(move |t| {
                            t.online = cur.0;
                            t.trusted = cur.1;
                            t.revoked = cur.2;
                        })
                        .await;
                }
            }
        });

        Some((
            TrayHandle {
                handle,
                refresh_task,
            },
            quit_rx,
        ))
    }
}

pub use platform::spawn_tray;

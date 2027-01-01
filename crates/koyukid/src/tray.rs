//! Windows System Tray icon for `koyukid` showing live peer status,
//! a one-click "Prune Revoked Peers" action, and clean Quit.

#![cfg(windows)]

use koyuki_core::KoyukiNode;
use koyuki_proto::PeerStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::oneshot;
use tracing::{info, warn};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIconBuilder};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, KillTimer, MSG, PostThreadMessageW, SetTimer, TranslateMessage,
    WM_QUIT, WM_TIMER,
};

pub struct TrayHandle {
    thread_id: u32,
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl TrayHandle {
    pub fn shutdown(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        unsafe {
            PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Spawn the Windows System Tray on a dedicated Win32 message-pump thread.
/// Returns `(TrayHandle, quit_rx)` where `quit_rx` resolves if the user clicks "Quit Koyuki".
pub fn spawn_windows_tray(node: KoyukiNode) -> Option<(TrayHandle, oneshot::Receiver<()>)> {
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
            let status_item = MenuItem::new(format_status(&device_name, online, trusted, revoked), false, None);
            let prune_item = MenuItem::new(format_prune_label(revoked), revoked > 0, None);
            let quit_item = MenuItem::new("Quit Koyuki", true, None);

            let menu = Menu::new();
            let _ = menu.append(&status_item);
            let _ = menu.append(&PredefinedMenuItem::separator());
            let _ = menu.append(&prune_item);
            let _ = menu.append(&quit_item);

            let icon = build_koyuki_icon(online > 0);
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

            // 1.5s Win32 timer refreshes tooltip/menu and polls menu click events without busy spinning.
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
                            let _ = tray.set_icon(Some(build_koyuki_icon(cur.0 > 0)));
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

/// Generate a crisp 32x32 Koyuki brand badge (`#b3bee2` / `#ffffff` / `#22303f`) with live status dot.
fn build_koyuki_icon(has_online_peer: bool) -> Icon {
    const SIZE: usize = 32;
    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    let bg = [0xb3u8, 0xbe, 0xe2, 0xff];
    let white = [0xffu8, 0xff, 0xff, 0xff];
    let navy = [0x22u8, 0x30, 0x3f, 0xff];
    let blush = [0xf3u8, 0xc9, 0xd2, 0xff];
    let dot = if has_online_peer {
        [0x22u8, 0xc5, 0x5e, 0xff] // green
    } else {
        [0xeau8, 0xb3, 0x08, 0xff] // amber
    };

    for y in 0..SIZE {
        for x in 0..SIZE {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            // Rounded square background
            let dx = (fx - 16.0).abs() - 9.0;
            let dy = (fy - 16.0).abs() - 9.0;
            let in_bg = dx.max(0.0).hypot(dy.max(0.0)) <= 6.0;
            if !in_bg {
                continue;
            }

            let mut col = bg;

            // White head oval + cat ears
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

            // Pink cheeks
            if ((fx - 10.0) / 2.0).powi(2) + ((fy - 21.5) / 1.4).powi(2) <= 1.0
                || ((fx - 22.0) / 2.0).powi(2) + ((fy - 21.5) / 1.4).powi(2) <= 1.0
            {
                col = blush;
            }

            // Center navy mesh triangle mark
            let in_tri = (15.5..=22.5).contains(&fy) && (fx - 16.0).abs() <= (fy - 14.5) * 0.58;
            let inner_hole =
                (18.0..=20.8).contains(&fy) && (fx - 16.0).abs() <= (fy - 17.5) * 0.45;
            if in_tri && !inner_hole {
                col = navy;
            }

            // Bottom-right live status dot with dark ring
            let d_dot = (fx - 26.0).hypot(fy - 26.0);
            if d_dot <= 4.8 {
                col = if d_dot <= 3.6 { dot } else { navy };
            }

            let idx = (y * SIZE + x) * 4;
            rgba[idx..idx + 4].copy_from_slice(&col);
        }
    }

    Icon::from_rgba(rgba, SIZE as u32, SIZE as u32).expect("valid 32x32 RGBA tray icon")
}

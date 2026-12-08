//! Opt-in Windows toast capture. Content is saved before the source entry is removed.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::{AsyncOperationCompletedHandler, AsyncStatus};
use windows::Win32::System::WinRT::{
    RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED, RO_INIT_SINGLETHREADED,
};
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};

use crate::server::{AppEvent, Shared};
use crate::store::CapturedNotification;

fn access_label(status: UserNotificationListenerAccessStatus) -> &'static str {
    match status {
        UserNotificationListenerAccessStatus::Allowed => "allowed",
        UserNotificationListenerAccessStatus::Denied => "denied",
        UserNotificationListenerAccessStatus::Unspecified => "not_requested",
        _ => "unavailable",
    }
}

fn short(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

fn unpack(
    item: &windows::UI::Notifications::UserNotification,
) -> windows::core::Result<CapturedNotification> {
    let app = item.AppInfo()?;
    let source_key = app.Id()?.to_string();
    let source = app.DisplayInfo()?.DisplayName()?.to_string();
    let notification = item.Notification()?;
    let visual = notification.Visual()?;
    let binding_name = KnownNotificationBindings::ToastGeneric()?;
    let binding = visual.GetBinding(&binding_name)?;
    let elements = binding.GetTextElements()?;
    let mut text = Vec::new();
    for index in 0..elements.Size()? {
        if let Ok(element) = elements.GetAt(index) {
            if let Ok(value) = element.Text() {
                let value = value.to_string();
                if !value.trim().is_empty() {
                    text.push(value);
                }
            }
        }
    }
    let title = text.first().map(String::as_str).unwrap_or("Notification");
    let body = text
        .iter()
        .skip(1)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    let created = item.CreationTime()?.UniversalTime;
    let timestamp = ((created / 10_000_000) - 11_644_473_600).max(0) as u64;
    Ok(CapturedNotification {
        id: 0,
        source: short(
            if source.trim().is_empty() {
                &source_key
            } else {
                &source
            },
            120,
        ),
        source_key,
        title: short(title, 512),
        body: short(&body, 4000),
        at: timestamp,
        platform_id: item.Id()?,
        platform_time: created,
        read: false,
    })
}

fn set_access(shared: &Arc<Mutex<Shared>>, status: &str) {
    if let Ok(mut sh) = shared.lock() {
        sh.live.notification_access = status.to_string();
    }
}

fn remove_source(listener: &UserNotificationListener, id: u32) {
    if let Err(e) = listener.RemoveNotification(id) {
        crate::log(&format!(
            "could not remove captured Windows notification: {e}"
        ));
    }
}

fn capture_one(
    shared: &Arc<Mutex<Shared>>,
    tx: &Sender<AppEvent>,
    listener: &UserNotificationListener,
    item: &windows::UI::Notifications::UserNotification,
) {
    let captured = match unpack(item) {
        Ok(value) => value,
        Err(e) => {
            crate::log(&format!("could not read a Windows notification: {e}"));
            return;
        }
    };
    let mut sh = match shared.lock() {
        Ok(value) => value,
        Err(_) => return,
    };
    let exists = sh.store.notifications.iter().any(|saved| {
        saved.platform_id == captured.platform_id
            && saved.source_key == captured.source_key
            && saved.platform_time == captured.platform_time
    });
    if exists {
        drop(sh);
        remove_source(listener, captured.platform_id);
        return;
    }
    let mut record = captured;
    record.id = sh.store.new_id();
    let local_id = record.id;
    let source = record.source.clone();
    let voice_ready = matches!(
        sh.live.voice_status.as_str(),
        "wake_listening" | "listening" | "thinking" | "speaking" | "followup"
    );
    let quiet = sh.store.prefs.quiet_while_coding && sh.live.category == "code";
    let prompted = !quiet && record.at >= crate::server::unix_now().saturating_sub(60)
        && sh.store.prefs.voice_enabled
        && voice_ready;
    let hide_banners = sh.store.prefs.hide_banners;
    sh.store.notifications.push(record);
    if let Err(e) = sh.store.save_checked() {
        sh.store.notifications.retain(|n| n.id != local_id);
        crate::log(&format!(
            "kept a Windows notification because Nyxie's inbox could not be saved: {e}"
        ));
        return;
    }
    if prompted {
        // Leave enough time for four quiet 15-second listening attempts. The
        // prompt stays available until handled or this window expires.
        sh.live.notification_prompt = Some((local_id, crate::server::unix_now() + 60));
    }
    drop(sh);

    // Only after the copy is safely saved.
    if hide_banners {
        if let Ok(app) = item.AppInfo().and_then(|app| app.AppUserModelId()) {
            let app = app.to_string();
            if !app.starts_with("Mukul.Nyxie") {
                crate::banners::hide(&app);
            }
        }
    }

    // The original notification is removed only after its contents are durably in Nyxie's inbox.
    if quiet || tx
        .send(AppEvent::NotificationCaptured { source, prompted })
        .is_ok()
    {
        remove_source(listener, item.Id().unwrap_or_default());
    }
}

/// Starts a lightweight toast poller. Permission is granted separately by the user's Settings action.
pub fn spawn(shared: Arc<Mutex<Shared>>, tx: Sender<AppEvent>) {
    thread::spawn(move || {
        unsafe {
            if let Err(e) = RoInitialize(RO_INIT_MULTITHREADED) {
                set_access(&shared, "unavailable");
                crate::log(&format!(
                    "notification listener COM initialization failed: {e}"
                ));
                return;
            }
        }
        let listener = match UserNotificationListener::Current() {
            Ok(value) => value,
            Err(e) => {
                set_access(&shared, "unavailable");
                crate::log(&format!("notification listener is unavailable: {e}"));
                unsafe { RoUninitialize() };
                return;
            }
        };
        loop {
            let status = listener
                .GetAccessStatus()
                .map(access_label)
                .unwrap_or("unavailable");
            set_access(&shared, status);
            if status == "allowed" {
                match listener
                    .GetNotificationsAsync(NotificationKinds::Toast)
                    .and_then(|op| op.get())
                {
                    Ok(items) => {
                        for index in 0..items.Size().unwrap_or(0) {
                            if let Ok(item) = items.GetAt(index) {
                                capture_one(&shared, &tx, &listener, &item);
                            }
                        }
                    }
                    Err(e) => crate::log(&format!("could not list Windows notifications: {e}")),
                }
            }
            thread::sleep(Duration::from_millis(500));
        }
    });
}

/// Must be initiated by the packaged app's UI thread so Windows can show its consent prompt.
pub fn request_access() -> Result<String, String> {
    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED).map_err(|e| e.to_string())?;
    }
    let result = (|| {
        let listener = UserNotificationListener::Current().map_err(|e| e.to_string())?;
        let operation = listener.RequestAccessAsync().map_err(|e| e.to_string())?;
        let completed = AsyncOperationCompletedHandler::<UserNotificationListenerAccessStatus>::new(
            move |operation, status| {
                if status != AsyncStatus::Completed {
                    crate::log(&format!(
                        "notification access request finished with async status {status:?}"
                    ));
                    return Ok(());
                }
                let Some(operation) = operation else {
                    crate::log("notification access request completed without a result handle");
                    return Ok(());
                };
                match operation.GetResults() {
                    Ok(access) => crate::log(&format!(
                        "notification access permission: {}",
                        access_label(access)
                    )),
                    Err(e) => {
                        crate::log(&format!("could not read notification access result: {e}"))
                    }
                }
                Ok(())
            },
        );
        operation
            .SetCompleted(&completed)
            .map_err(|e| e.to_string())?;
        Ok("request_started".to_string())
    })();
    unsafe { RoUninitialize() };
    result
}

/// Emits a one-off toast through Nyxie's packaged identity for end-to-end testing.
pub fn send_test_toast() -> Result<(), String> {
    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED).map_err(|e| e.to_string())?;
    }
    let result = (|| {
        let xml = XmlDocument::new().map_err(|e| e.to_string())?;
        let payload = "<toast><visual><binding template=\"ToastGeneric\"><text>Nyxie relay test</text><text>If this appears in Nyxie's inbox, Windows notification capture is working.</text></binding></visual></toast>";
        xml.LoadXml(&windows::core::HSTRING::from(payload))
            .map_err(|e| e.to_string())?;
        let toast = windows::UI::Notifications::ToastNotification::CreateToastNotification(&xml)
            .map_err(|e| e.to_string())?;
        let notifier = windows::UI::Notifications::ToastNotificationManager::CreateToastNotifier()
            .map_err(|e| e.to_string())?;
        notifier.Show(&toast).map_err(|e| e.to_string())
    })();
    unsafe { RoUninitialize() };
    result
}

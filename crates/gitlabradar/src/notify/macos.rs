//! Local notifications under the running app's own bundle identity. macOS
//! rejects legacy NSUserNotification clients after a bundle has used this API.

use block2::{DynBlock, RcBlock};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{define_class, msg_send, ClassType};
use objc2_foundation::{NSBundle, NSError, NSObject, NSObjectProtocol, NSString, NSUUID};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
    UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions as Presentation,
    UNNotificationRequest, UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

use super::{open_url, Notice};

fn center() -> Option<Retained<UNUserNotificationCenter>> {
    // UserNotifications aborts for a bare executable (e.g. cargo run).
    NSBundle::mainBundle().bundleIdentifier()?;
    Some(UNUserNotificationCenter::currentNotificationCenter())
}

define_class!(
    // SAFETY: stateless NSObject subclass; callbacks may run on any thread.
    #[unsafe(super(NSObject))]
    struct GitLabRadarNotificationDelegate;

    unsafe impl NSObjectProtocol for GitLabRadarNotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for GitLabRadarNotificationDelegate {
        // Otherwise macOS suppresses the test while Preferences is frontmost.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            complete: &DynBlock<dyn Fn(Presentation)>,
        ) {
            complete.call((Presentation::Banner | Presentation::List | Presentation::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn respond(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            complete: &DynBlock<dyn Fn()>,
        ) {
            if let Some(url) = click_url(
                &response.actionIdentifier(),
                &response.notification().request(),
            ) {
                open_url(&url);
            }
            complete.call(());
        }
    }
);

/// The center's delegate is weak. Keep this object alive across the app run.
#[must_use]
pub fn install_delegate() -> Option<Retained<NSObject>> {
    autoreleasepool(|_| {
        let center = center()?;
        // SAFETY: no instance variables; NSObject's inherited +new initializes the delegate.
        let delegate: Retained<GitLabRadarNotificationDelegate> =
            unsafe { msg_send![GitLabRadarNotificationDelegate::class(), new] };
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        Some(delegate.into_super())
    })
}

fn request(notice: &Notice) -> Retained<UNNotificationRequest> {
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&notice.title));
    content.setBody(&NSString::from_str(&notice.body));
    content.setSound(Some(&UNNotificationSound::defaultSound()));
    if let Some(url) = &notice.url {
        // Keep the destination with the notification, even across a relaunch.
        content.setTargetContentIdentifier(Some(&NSString::from_str(url)));
    }
    UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSUUID::UUID().UUIDString(),
        &content,
        None,
    )
}

fn click_url(action: &NSString, request: &UNNotificationRequest) -> Option<String> {
    // SAFETY: the framework exports this immutable system action identifier.
    let default_action = unsafe { UNNotificationDefaultActionIdentifier };
    if !default_action.isEqualToString(action) {
        return None;
    }
    let url = request.content().targetContentIdentifier()?.to_string();
    (url.starts_with("https://") || url.starts_with("http://")).then_some(url)
}

fn authorization(granted: bool, error: Option<&NSError>) -> Result<(), String> {
    if let Some(error) = error {
        return Err(error.localizedDescription().to_string());
    }
    if !granted {
        return Err("Allow GitLabRadar in System Settings → Notifications.".into());
    }
    Ok(())
}

pub(super) async fn deliver(notice: Notice) -> Result<(), String> {
    let (tx, rx) = async_channel::bounded(1);
    autoreleasepool(|_| {
        let Some(center) = center() else {
            return Err("Open GitLabRadar.app to use macOS notifications.");
        };
        // Wait for the first permission prompt and honor subsequent changes in Settings.
        let authorize = RcBlock::new(move |granted: Bool, error: *mut NSError| {
            // SAFETY: both callbacks borrow their nullable NSError only for the call.
            if let Err(reason) = authorization(granted.as_bool(), unsafe { error.as_ref() }) {
                let _ = tx.try_send(Err(reason));
                return;
            }
            let tx = tx.clone();
            let submitted = RcBlock::new(move |error: *mut NSError| {
                let result = match unsafe { error.as_ref() } {
                    Some(error) => Err(error.localizedDescription().to_string()),
                    None => Ok(()),
                };
                let _ = tx.try_send(result);
            });
            UNUserNotificationCenter::currentNotificationCenter()
                .addNotificationRequest_withCompletionHandler(&request(&notice), Some(&submitted));
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &authorize,
        );
        Ok(())
    })?;
    rx.recv().await.map_err(|_| "No response from macOS.")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_user_notifications::UNNotificationDismissActionIdentifier;

    #[test]
    fn denied_permission_points_to_settings_instead_of_reporting_success() {
        assert!(authorization(false, None)
            .unwrap_err()
            .contains("System Settings"));
        assert_eq!(authorization(true, None), Ok(()));
    }

    #[test]
    fn repeated_tests_are_distinct_immediate_alerts_with_no_click_target() {
        autoreleasepool(|_| {
            let first = request(&Notice::test());
            let second = request(&Notice::test());
            assert_ne!(
                first.identifier().to_string(),
                second.identifier().to_string()
            );
            assert!(first.trigger().is_none());
            assert_eq!(
                first.content().body().to_string(),
                "This is a test notification."
            );
            assert!(first.content().sound().is_some());
            assert!(click_url(unsafe { UNNotificationDefaultActionIdentifier }, &first).is_none());
        });
    }

    #[test]
    fn only_a_default_click_opens_the_corresponding_gitlab_web_page() {
        autoreleasepool(|_| {
            let default = unsafe { UNNotificationDefaultActionIdentifier };
            let dismiss = unsafe { UNNotificationDismissActionIdentifier };
            let mut notice = Notice::test();
            let url = "https://gitlab.example/team/project/-/merge_requests/43";
            notice.url = Some(url.into());
            let mr = request(&notice);
            assert_eq!(click_url(default, &mr).as_deref(), Some(url));
            assert!(click_url(dismiss, &mr).is_none());
            notice.url = Some("file:///tmp/untrusted".into());
            assert!(click_url(default, &request(&notice)).is_none());
        });
    }
}

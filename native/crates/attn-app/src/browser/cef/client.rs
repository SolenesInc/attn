use std::os::raw::c_int;

use cef::*;
use objc2_app_kit::NSEvent;

use super::super::AlertKind;
use super::super::permissions::Devices;
use super::pages::{Owner, pre_key};
use super::session::BLANK;
use super::{agent, downloads, find, permissions};

pub(super) fn new(owner: Owner) -> Client {
    TabClient::new(owner)
}

handler! { wrap_client!
    struct TabClient {
        owner: Owner,
    }

    impl Client {
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(TabDisplay::new(self.owner))
        }

        fn focus_handler(&self) -> Option<FocusHandler> {
            Some(TabFocus::new(self.owner))
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(TabLife::new(self.owner))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(TabLoad::new(self.owner))
        }

        fn jsdialog_handler(&self) -> Option<JsdialogHandler> {
            Some(TabDialogs::new(self.owner))
        }

        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(TabKeys::new(self.owner))
        }

        fn find_handler(&self) -> Option<FindHandler> {
            Some(find::handler(self.owner))
        }

        fn input_handler(&self) -> Option<InputHandler> {
            Some(TabInput::new(self.owner))
        }

        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(TabDownloads::new(self.owner))
        }

        fn permission_handler(&self) -> Option<PermissionHandler> {
            Some(TabPermissions::new(self.owner))
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(TabRequests::new(self.owner))
        }
    }
}

handler! { wrap_display_handler!
    struct TabDisplay {
        owner: Owner,
    }

    impl DisplayHandler {
        fn on_address_change(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            if let (Some(url), true) = (url, frame.is_some_and(|f| f.is_main() == 1)) {
                self.owner.moved(url.to_string());
            }
        }

        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            self.owner.titled(title.map(ToString::to_string).unwrap_or_default());
        }

        fn on_media_access_change(
            &self,
            browser: Option<&mut Browser>,
            has_video_access: c_int,
            has_audio_access: c_int,
        ) {
            if let Some(browser) = browser {
                let devices = Devices {
                    camera: has_video_access == 1,
                    microphone: has_audio_access == 1,
                };
                let tile = self.owner.tile().map(|(_, _, tile)| tile);
                permissions::capturing(browser, tile, devices);
            }
        }
    }
}

handler! { wrap_focus_handler!
    struct TabFocus {
        owner: Owner,
    }

    impl FocusHandler {
        fn on_set_focus(&self, _browser: Option<&mut Browser>, source: FocusSource) -> c_int {
            let navigation = source.get_raw() == FocusSource::NAVIGATION.get_raw();
            c_int::from(navigation && !self.owner.holds_keys())
        }

        fn on_got_focus(&self, _browser: Option<&mut Browser>) {
            self.owner.focused();
        }
    }
}

handler! { wrap_jsdialog_handler!
    struct TabDialogs {
        owner: Owner,
    }

    impl JsdialogHandler {
        fn on_jsdialog(
            &self,
            _browser: Option<&mut Browser>,
            _origin_url: Option<&CefString>,
            dialog_type: JsdialogType,
            message_text: Option<&CefString>,
            default_prompt_text: Option<&CefString>,
            callback: Option<&mut JsdialogCallback>,
            _suppress_message: Option<&mut c_int>,
        ) -> c_int {
            let Some(callback) = callback else {
                return 0;
            };
            let kind = if dialog_type.get_raw() == JsdialogType::CONFIRM.get_raw() {
                AlertKind::Confirm
            } else if dialog_type.get_raw() == JsdialogType::PROMPT.get_raw() {
                AlertKind::Prompt
            } else {
                AlertKind::Alert
            };
            let message = message_text.map(ToString::to_string).unwrap_or_default();
            let default_text = (kind == AlertKind::Prompt)
                .then(|| default_prompt_text.map(ToString::to_string))
                .flatten();
            c_int::from(self.owner.agent_takes_dialog(kind, message, default_text, callback.clone()))
        }

        fn on_before_unload_dialog(
            &self,
            _browser: Option<&mut Browser>,
            _message_text: Option<&CefString>,
            _is_reload: c_int,
            callback: Option<&mut JsdialogCallback>,
        ) -> c_int {
            let Some(callback) = callback else {
                return 0;
            };
            callback.cont(1, None);
            1
        }
    }
}

handler! { wrap_load_handler!
    struct TabLoad {
        owner: Owner,
    }

    impl LoadHandler {
        fn on_loading_state_change(
            &self,
            _browser: Option<&mut Browser>,
            is_loading: c_int,
            _can_go_back: c_int,
            _can_go_forward: c_int,
        ) {
            if is_loading == 0 {
                self.owner.stopped();
            } else {
                self.owner.loads();
            }
            self.owner.history_changed();
        }

        fn on_load_start(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            transition_type: TransitionType,
        ) {
            if let Some(frame) = frame.filter(|f| f.is_main() == 1) {
                let url = CefString::from(&frame.url()).to_string();
                if let Some(browser) = browser {
                    permissions::left(browser);
                    if !url.is_empty() && url != BLANK {
                        downloads::navigated(browser);
                    }
                }
                self.owner.committed();
                self.owner.loading(&url);
                if url != BLANK {
                    self.owner.new_document(find::reloads(&transition_type));
                }
                self.owner.show_once_painted(false);
            }
        }

        fn on_load_end(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            http_status_code: c_int,
        ) {
            if let Some(frame) = frame.filter(|f| f.is_main() == 1) {
                let blank = CefString::from(&frame.url()).to_string() == BLANK;
                self.owner.show_once_painted(!blank);
                if !blank {
                    self.owner.document_loaded();
                }
                if (200..400).contains(&http_status_code) {
                    self.owner.loaded();
                }
                super::run::settled();
            }
        }

        fn on_load_error(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            error_code: Errorcode,
            _error_text: Option<&CefString>,
            _failed_url: Option<&CefString>,
        ) {
            if frame.is_some_and(|f| f.is_main() == 1) {
                if error_code.get_raw() != Errorcode::ABORTED.get_raw() {
                    self.owner.committed();
                }
                super::run::settled();
            }
        }
    }
}

wrap_keyboard_handler! {
    struct TabKeys {
        owner: Owner,
    }

    impl KeyboardHandler {
        fn on_pre_key_event(
            &self,
            browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            os_event: *mut u8,
            _is_keyboard_shortcut: Option<&mut c_int>,
        ) -> c_int {
            let (Some(browser), Some(event)) = (browser, event) else {
                return 0;
            };
            if event.type_.get_raw() != KeyEventType::RAWKEYDOWN.get_raw() {
                return 0;
            }
            // SAFETY: on macOS CEF hands the NSEvent it is handling, alive for this call.
            let Some(os_event) = (unsafe { os_event.cast::<NSEvent>().as_ref() }) else {
                return 0;
            };
            if pre_key(browser, &self.owner, os_event) {
                return 1;
            }
            if matches!(event.windows_key_code, 0x0D | 0x20) {
                downloads::note_input(browser);
                self.owner.pressed(browser);
            }
            0
        }

        fn on_key_event(
            &self,
            browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            os_event: *mut u8,
        ) -> c_int {
            let (Some(browser), Some(event)) = (browser, event) else {
                return 0;
            };
            if event.type_.get_raw() != KeyEventType::RAWKEYDOWN.get_raw() {
                return 0;
            }
            // SAFETY: as in `on_pre_key_event`.
            let os_event = unsafe { os_event.cast::<NSEvent>().as_ref() };
            c_int::from(os_event.is_some_and(|event| find::left_by_page(browser, &self.owner, event)))
        }
    }
}

wrap_input_handler! {
    struct TabInput {
        owner: Owner,
    }

    impl InputHandler {
        fn on_pre_mouse_event(
            &self,
            browser: Option<&mut Browser>,
            event: Option<&MouseInputEvent>,
        ) -> c_int {
            if let (Some(browser), Some(event)) = (browser, event) {
                let kind = event.type_.get_raw();
                let press = kind == MouseInputEventType::DOWN.get_raw()
                    || kind == MouseInputEventType::UP.get_raw();
                let button = event.button.get_raw();
                let activates = button == MouseButtonType::LEFT.get_raw()
                    || button == MouseButtonType::MIDDLE.get_raw();
                if press && activates {
                    downloads::note_input(browser);
                    self.owner.pressed(browser);
                }
            }
            0
        }

        fn on_pre_gesture_event(
            &self,
            browser: Option<&mut Browser>,
            event: Option<&GestureInputEvent>,
        ) -> c_int {
            if let (Some(browser), Some(event)) = (browser, event)
                && event.type_.get_raw() == GestureInputEventType::TAP.get_raw()
            {
                downloads::note_input(browser);
                self.owner.pressed(browser);
            }
            0
        }
    }
}

handler! { wrap_request_handler!
    struct TabRequests {
        owner: Owner,
    }

    impl RequestHandler {
        fn on_before_browse(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            user_gesture: c_int,
            is_redirect: c_int,
        ) -> c_int {
            if let (Some(browser), Some(request)) = (browser, request) {
                let url = CefString::from(&request.url()).to_string();
                let tile = self.owner.tile().map(|(_, _, tile)| tile);
                let main = frame.is_some_and(|f| f.is_main() == 1);
                if main && is_redirect == 0 {
                    self.owner.leaves();
                }
                downloads::note_browse(
                    tile.as_ref(),
                    browser,
                    main,
                    url,
                    user_gesture == 1,
                    is_redirect == 1,
                );
            }
            0
        }

        fn on_open_urlfrom_tab(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            target_url: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            user_gesture: c_int,
        ) -> c_int {
            let (Some(browser), Some(url)) = (browser, target_url) else {
                return 0;
            };
            c_int::from(self.owner.link(
                browser,
                url.to_string(),
                &target_disposition,
                user_gesture == 1,
            ))
        }

        fn on_render_process_terminated(
            &self,
            browser: Option<&mut Browser>,
            _status: TerminationStatus,
            _error_code: c_int,
            _error_string: Option<&CefString>,
        ) {
            if let Some(browser) = browser {
                permissions::left(browser);
                downloads::navigated(browser);
            }
        }
    }
}

handler! { wrap_life_span_handler!
    struct TabLife {
        owner: Owner,
    }

    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _popup_id: c_int,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            user_gesture: c_int,
            _popup_features: Option<&PopupFeatures>,
            window_info: Option<&mut WindowInfo>,
            client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut c_int>,
        ) -> c_int {
            let (Some(browser), Some(url)) = (browser, target_url) else {
                return 1;
            };
            let from_page = frame.is_some_and(|f| f.is_main() == 1);
            let tab = self.owner.popup(
                browser,
                from_page,
                url.to_string(),
                &target_disposition,
                user_gesture == 1,
            );
            match (tab, window_info, client) {
                (Some((info, made)), Some(window_info), Some(client)) => {
                    *window_info = info;
                    *client = Some(made);
                    0
                }
                _ => 1,
            }
        }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                self.owner.created(browser.clone());
            }
        }

        fn do_close(&self, browser: Option<&mut Browser>) -> c_int {
            if let Some(browser) = browser {
                self.owner.closing(browser);
            }
            1
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                agent::closed(browser);
            }
        }
    }
}

handler! { wrap_download_handler!
    struct TabDownloads {
        owner: Owner,
    }

    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> c_int {
            c_int::from(self.owner.tile().is_some())
        }

        fn on_before_download(
            &self,
            browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            suggested_name: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> c_int {
            if let (Some(browser), Some(item), Some(callback)) = (browser, download_item, callback) {
                let name = suggested_name.map(ToString::to_string).unwrap_or_default();
                downloads::begin(self.owner, browser, item, &name, callback);
            }
            1
        }

        fn on_download_updated(
            &self,
            browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            callback: Option<&mut DownloadItemCallback>,
        ) {
            if let (Some(browser), Some(item)) = (browser, download_item) {
                downloads::updated(browser, item, callback.as_deref());
            }
        }
    }
}

handler! { wrap_permission_handler!
    struct TabPermissions {
        owner: Owner,
    }

    impl PermissionHandler {
        fn on_request_media_access_permission(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut MediaAccessCallback>,
        ) -> c_int {
            if let (Some(browser), Some(callback)) = (browser, callback) {
                let site = requesting_origin.map(ToString::to_string).unwrap_or_default();
                let framed = frame.is_some_and(|frame| frame.is_main() == 0);
                let (owner, wanted) = (self.owner, requested_permissions);
                permissions::media(owner, browser, framed, &site, wanted, callback);
            }
            1
        }

        fn on_show_permission_prompt(
            &self,
            browser: Option<&mut Browser>,
            prompt_id: u64,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> c_int {
            if let (Some(browser), Some(callback)) = (browser, callback) {
                let site = requesting_origin.map(ToString::to_string).unwrap_or_default();
                let (owner, wanted) = (self.owner, requested_permissions);
                permissions::prompt(owner, browser, prompt_id, &site, wanted, callback);
            }
            1
        }

        fn on_dismiss_permission_prompt(
            &self,
            browser: Option<&mut Browser>,
            prompt_id: u64,
            _result: PermissionRequestResult,
        ) {
            if let Some(browser) = browser {
                permissions::prompt_gone(browser, prompt_id);
            }
        }
    }
}

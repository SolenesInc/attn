use std::cell::{OnceCell, RefCell};
use std::ffi::CStr;
use std::os::raw::c_int;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use cef::*;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_app_kit::{NSApplication, NSWindow, NSWindowDidBecomeKeyNotification};
use objc2_foundation::{NSNotification, NSNotificationCenter};

use super::pages::view_of;
use super::{extensions, run};

/// The longest attn waits for its closing windows. Chromium's quit with one open never ends.
const LONGEST_CLOSE_SECONDS: f64 = 3.0;

const FIRST: Rect = Rect {
    x: 60,
    y: 60,
    width: 1200,
    height: 860,
};

thread_local! {
    /// The browser of each window, as Chromium makes and closes them.
    static OPEN: RefCell<Vec<Opened>> = const { RefCell::new(Vec::new()) };
    static MANAGER_WATCH: OnceCell<Retained<ProtocolObject<dyn NSObjectProtocol>>> =
        const { OnceCell::new() };
}

struct Opened {
    browser: Browser,
    /// Whether the person asked for it in another profile's window.
    strays: bool,
}

/// The space at the right end of Chromium's toolbar that its profile button and its menu take, which
/// the window leaves out of view, because CEF 158 can hide neither. When Chromium has an error to
/// tell, its menu button grows and moves the profile button into view, so attn also closes what
/// that button opens: another attn profile's window and Chromium's profile manager.
const LEFT_OUT: c_int = 88;

/// The title of the profile manager's window, which can delete an attn profile's sign-ins.
const MANAGER: &str = "Chromium";

/// Opens `url` in a window with the buttons of the profile's extensions, which CEF 158 has only in
/// Chrome style, which takes no parent view on macOS.
pub(super) fn open(url: &str, context: &mut RequestContext) {
    MANAGER_WATCH.with(|watch| {
        watch.get_or_init(close_manager);
    });
    let page = browser_view_create(
        Some(&mut client()),
        Some(&CefString::from(url)),
        Some(&BrowserSettings::default()),
        None,
        Some(context),
        Some(&mut PageView::new()),
    );
    if page.and_then(show).is_none() {
        eprintln!("attn-app: Chromium opened no window for {url}");
    }
}

fn show(page: BrowserView) -> Option<Window> {
    window_create_top_level(Some(&mut PageWindow::new(Rc::new(RefCell::new(Some(
        page,
    ))))))
}

wrap_browser_view_delegate! {
    struct PageView {}

    impl ViewDelegate {}

    impl BrowserViewDelegate {
        fn chrome_toolbar_type(&self, _page: Option<&mut BrowserView>) -> ChromeToolbarType {
            ChromeToolbarType::NORMAL
        }

        fn browser_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::CHROME
        }

        fn delegate_for_popup_browser_view(
            &self,
            _page: Option<&mut BrowserView>,
            _settings: Option<&BrowserSettings>,
            _client: Option<&mut Client>,
            is_devtools: c_int,
        ) -> Option<BrowserViewDelegate> {
            (is_devtools == 0).then(PageView::new)
        }

        fn on_popup_browser_view_created(
            &self,
            _page: Option<&mut BrowserView>,
            popup: Option<&mut BrowserView>,
            is_devtools: c_int,
        ) -> c_int {
            let shown = (is_devtools == 0).then(|| popup.cloned().and_then(show)).flatten();
            c_int::from(shown.is_some())
        }
    }
}

/// Puts Chromium's toolbar above the page. The page of a popup has one only once its browser is made,
/// after the window.
fn add_toolbar(window: &Window, page: &BrowserView) {
    let Some((toolbar, mut buttons)) = panel_create(None).zip(page.chrome_toolbar()) else {
        return;
    };
    toolbar.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 1,
        default_flex: 1,
        cross_axis_alignment: AxisAlignment::STRETCH,
        inside_border_insets: Insets {
            right: -LEFT_OUT,
            ..Default::default()
        },
        ..Default::default()
    }));
    toolbar.add_child_view(Some(&mut buttons));
    buttons.set_visible(1);
    window.add_child_view_at(Some(&mut View::from(&toolbar)), 0);
}

/// A window's page, which the window gives up as it goes. The page also holds the window, and with it
/// the profile's context, which would otherwise outlive a restart of the profile's browser.
type HeldPage = Rc<RefCell<Option<BrowserView>>>;

wrap_window_delegate! {
    struct PageWindow {
        page: HeldPage,
    }

    impl ViewDelegate {}

    impl PanelDelegate {}

    impl WindowDelegate {
        fn on_window_created(&self, window: Option<&mut Window>) {
            let Some((window, page_view)) = window.zip(self.page.borrow().clone()) else {
                return;
            };
            let rows = window.set_to_box_layout(Some(&BoxLayoutSettings {
                cross_axis_alignment: AxisAlignment::STRETCH,
                ..Default::default()
            }));
            let mut page = View::from(&page_view);
            window.add_child_view(Some(&mut page));
            if let Some(rows) = rows {
                rows.set_flex_for_view(Some(&mut page), 1);
            }
            window.show();
            let window = window.clone();
            run::after(0.0, move || add_toolbar(&window, &page_view));
        }

        fn on_window_destroyed(&self, _window: Option<&mut Window>) {
            self.page.take();
        }

        fn initial_bounds(&self, _window: Option<&mut Window>) -> Rect {
            let step = 24 * OPEN.with_borrow(|open| open.len() % 8) as c_int;
            Rect {
                x: FIRST.x + step,
                y: FIRST.y + step,
                ..FIRST
            }
        }

        fn with_standard_window_buttons(&self, _window: Option<&mut Window>) -> c_int {
            1
        }

        fn can_resize(&self, _window: Option<&mut Window>) -> c_int {
            1
        }

        fn can_maximize(&self, _window: Option<&mut Window>) -> c_int {
            1
        }

        fn can_minimize(&self, _window: Option<&mut Window>) -> c_int {
            1
        }

        fn can_close(&self, _window: Option<&mut Window>) -> c_int {
            let page = self.page.borrow().clone();
            (page.and_then(|page| page.browser()?.host()))
                .map_or(1, |host| host.try_close_browser())
        }

        fn window_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::CHROME
        }
    }
}

/// The client of every browser in a window, also of those the person or an extension opens there,
/// which Chromium gives the app's default client. It would otherwise tell attn of none of them.
/// attn's questions about the camera, the microphone and downloads show in a tile, so in a window
/// attn refuses all of them, and Chromium stores no answer that would hold in tiles too.
pub(super) fn client() -> Client {
    WindowClient::new()
}

/// Closes the windows of the Chromium profile in `folder`, or of all, then runs `then`.
pub(super) fn close(folder: Option<PathBuf>, then: impl FnOnce() + 'static) {
    let theirs = move || {
        OPEN.with_borrow(|open| {
            (open.iter())
                .map(|of| &of.browser)
                .filter(|browser| {
                    (folder.as_deref()).is_none_or(|at| folder_of(browser).as_deref() == Some(at))
                })
                .cloned()
                .collect::<Vec<_>>()
        })
    };
    for host in theirs().iter().filter_map(Browser::host) {
        host.close_dev_tools();
        host.close_browser(1);
    }
    run::once(
        LONGEST_CLOSE_SECONDS,
        move || theirs().is_empty(),
        move |closed| {
            if !closed {
                eprintln!("attn-app: a Chromium window did not close");
            }
            extensions::forget_last_window();
            then();
        },
    );
}

fn folder_of(browser: &Browser) -> Option<PathBuf> {
    let context = browser.host()?.request_context()?;
    Some(CefString::from(&context.cache_path()).to_string().into())
}

/// Whether Chromium made this browser while another profile's window is in front, as when the person picks this browser's profile
/// in the menu of that window's profile button.
fn strays(browser: &Browser) -> bool {
    if is_attns(browser) {
        return false;
    }
    let front =
        MainThreadMarker::new().and_then(|mtm| NSApplication::sharedApplication(mtm).mainWindow());
    front.is_some_and(|front| {
        OPEN.with_borrow(|open| {
            (open.iter())
                .find(|of| shows(&of.browser, &front))
                .is_some_and(|of| folder_of(&of.browser) != folder_of(browser))
        })
    })
}

fn shows(browser: &Browser, window: &NSWindow) -> bool {
    let of = view_of(browser).and_then(|view| view.window());
    of.as_deref() == Some(window)
}

fn close_manager() -> Retained<ProtocolObject<dyn NSObjectProtocol>> {
    let close = RcBlock::new(|came: NonNull<NSNotification>| {
        // SAFETY: the centre hands the block a live notification.
        let window = unsafe { came.as_ref() }.object();
        let Some(window) = window.and_then(|window| window.downcast::<NSWindow>().ok()) else {
            return;
        };
        let pages = OPEN.with_borrow(|open| open.iter().any(|of| shows(&of.browser, &window)));
        if window.title().to_string() == MANAGER && !pages {
            run::after(0.0, move || window.performClose(None));
        }
    });
    // SAFETY: the block takes the notification that the centre hands it, on the main thread.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSWindowDidBecomeKeyNotification),
            None,
            None,
            &close,
        )
    }
}

wrap_client! {
    struct WindowClient;

    impl Client {
        fn command_handler(&self) -> Option<CommandHandler> {
            Some(WindowCommands::new())
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(WindowTitle::new())
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(WindowLife::new())
        }

        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(NoDownloads::new())
        }

        fn permission_handler(&self) -> Option<PermissionHandler> {
            Some(NoPermissions::new())
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(WindowRequests::new())
        }
    }
}

/// Chromium's commands that lead to a window of its own, where its profile button opens the pages of
/// the other attn profiles, or to a context attn does not know.
const LEAVES_THE_WINDOW: [&CStr; 11] = [
    c"IDC_NEW_TAB",
    c"IDC_NEW_WINDOW",
    c"IDC_NEW_INCOGNITO_WINDOW",
    SHOWS_PROFILES,
    c"IDC_PROFILE_MENU_IN_APP_MENU",
    c"IDC_PROFILE_MAIN_MENU",
    c"IDC_ADD_NEW_PROFILE",
    c"IDC_OPEN_GUEST_PROFILE",
    c"IDC_MANAGE_CHROME_PROFILES",
    c"IDC_CONTENT_CONTEXT_OPENLINKINPROFILE",
    c"IDC_CONTENT_CONTEXT_OPENLINKOFFTHERECORD",
];
const SHOWS_PROFILES: &CStr = c"IDC_SHOW_AVATAR_MENU";

fn leaves_the_window(id: c_int) -> bool {
    LEAVES_THE_WINDOW.iter().any(|name| command(name) == id)
}

fn command(name: &CStr) -> c_int {
    // SAFETY: the engine is loaded, and the name ends in NUL.
    unsafe { super::library::cef_id_for_command_id_name(name.as_ptr()) }
}

/// Whether Chromium made this browser a window of its own with a profile button, as it does for a
/// tab that an extension opens. A popup of an extension has no such button.
fn shows_profiles(browser: &Browser) -> bool {
    !is_attns(browser)
        && (browser.host())
            .is_some_and(|host| host.can_execute_chrome_command(command(SHOWS_PROFILES)) == 1)
}

/// Whether the browser is in a window that attn laid out.
fn is_attns(browser: &Browser) -> bool {
    browser_view_get_for_browser(Some(&mut browser.clone())).is_some()
}

wrap_request_handler! {
    struct WindowRequests;

    impl RequestHandler {
        fn on_before_browse(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: c_int,
            _is_redirect: c_int,
        ) -> c_int {
            let Some(browser) = browser.cloned().filter(shows_profiles) else {
                return 0;
            };
            rehome(browser, request.map(|request| CefString::from(&request.url()).to_string()));
            1
        }
    }
}

/// Closes a browser whose window shows profiles, and opens `url` in a window of attn's instead,
/// unless the browser strays.
fn rehome(browser: Browser, url: Option<String>) {
    run::after(0.0, move || {
        let id = browser.identifier();
        let strays = OPEN.with_borrow(|open| {
            (open.iter().find(|of| of.browser.identifier() == id)).map(|of| of.strays)
        });
        let Some((strays, host)) = strays.zip(browser.host()) else {
            return;
        };
        if let Some((url, mut context)) = url.zip(host.request_context()).filter(|_| !strays) {
            open(&url, &mut context);
        }
        host.close_browser(1);
    });
}

wrap_command_handler! {
    struct WindowCommands;

    impl CommandHandler {
        fn on_chrome_command(
            &self,
            _browser: Option<&mut Browser>,
            command_id: c_int,
            _disposition: WindowOpenDisposition,
        ) -> c_int {
            c_int::from(leaves_the_window(command_id))
        }

        fn is_chrome_app_menu_item_visible(
            &self,
            _browser: Option<&mut Browser>,
            command_id: c_int,
        ) -> c_int {
            c_int::from(!leaves_the_window(command_id))
        }

        fn is_chrome_app_menu_item_enabled(
            &self,
            _browser: Option<&mut Browser>,
            _command_id: c_int,
        ) -> c_int {
            1
        }

        fn is_chrome_page_action_icon_visible(&self, _icon_type: ChromePageActionIconType) -> c_int {
            1
        }

        fn is_chrome_toolbar_button_visible(&self, _button_type: ChromeToolbarButtonType) -> c_int {
            1
        }
    }
}

wrap_display_handler! {
    struct WindowTitle;

    impl DisplayHandler {
        fn on_title_change(&self, browser: Option<&mut Browser>, title: Option<&CefString>) {
            if let Some(window) = browser_view_get_for_browser(browser).and_then(|page| page.window()) {
                window.set_title(title);
            }
        }
    }
}

/// How long a window of Chromium's may take to load its page. An empty one never does.
const BLANK_SECONDS: f64 = 1.0;

wrap_life_span_handler! {
    struct WindowLife;

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                                let (strays, browser) = (strays(browser), browser.clone());
                let opened = Opened {
                    browser: browser.clone(),
                    strays,
                };
                OPEN.with_borrow_mut(|open| open.push(opened));
                run::after(if strays { 0.0 } else { BLANK_SECONDS }, move || {
                    if strays || shows_profiles(&browser) {
                        rehome(browser, Some("about:blank".into()));
                    }
                });
            }
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                let gone = browser.identifier();
                OPEN.with_borrow_mut(|open| open.retain(|of| of.browser.identifier() != gone));
            }
        }
    }
}

wrap_download_handler! {
    struct NoDownloads;

    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> c_int {
            0
        }

        fn on_before_download(
            &self,
            _browser: Option<&mut Browser>,
            _download_item: Option<&mut DownloadItem>,
            _suggested_name: Option<&CefString>,
            _callback: Option<&mut BeforeDownloadCallback>,
        ) -> c_int {
            1
        }
    }
}

wrap_permission_handler! {
    struct NoPermissions;

    impl PermissionHandler {
        fn on_request_media_access_permission(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _requesting_origin: Option<&CefString>,
            _requested_permissions: u32,
            callback: Option<&mut MediaAccessCallback>,
        ) -> c_int {
            if let Some(callback) = callback {
                callback.cancel();
            }
            1
        }

        fn on_show_permission_prompt(
            &self,
            _browser: Option<&mut Browser>,
            _prompt_id: u64,
            _requesting_origin: Option<&CefString>,
            _requested_permissions: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> c_int {
            if let Some(callback) = callback {
                callback.cont(PermissionRequestResult::DISMISS);
            }
            1
        }
    }
}

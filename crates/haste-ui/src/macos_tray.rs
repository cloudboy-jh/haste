//! macOS menu-bar tray: the hare template icon opens a native dropdown, with
//! the full-color app icon on the top "Open Haste…" item.

use crate::tray::TrayCallbacks;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSImage, NSImageScaling, NSMenu, NSMenuDelegate, NSMenuItem, NSStatusBar, NSStatusItem,
};
use objc2_foundation::{NSData, NSObject, NSSize, NSString};
use std::cell::RefCell;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
enum MenuAction {
    Settings,
    History,
    Pin(bool),
    Quit,
}

struct MenuState {
    status: String,
    pinned: bool,
}

struct MenuIvars {
    actions: Vec<MenuAction>,
    callbacks: Arc<TrayCallbacks>,
}

struct StatusIvars {
    state: Arc<Mutex<MenuState>>,
    callbacks: Arc<TrayCallbacks>,
    settings_icon: Retained<NSImage>,
    last_target: RefCell<Option<Retained<MenuTarget>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HasteTrayMenuTarget"]
    #[ivars = MenuIvars]
    struct MenuTarget;

    unsafe impl NSObjectProtocol for MenuTarget {}

    impl MenuTarget {
        #[unsafe(method(hasteTrayPick:))]
        fn pick(&self, sender: &NSMenuItem) {
            let _keep = self.retain();
            let tag = sender.tag();
            let Ok(index) = usize::try_from(tag) else {
                return;
            };
            let Some(action) = self.ivars().actions.get(index).cloned() else {
                return;
            };
            let callbacks = self.ivars().callbacks.clone();
            match action {
                MenuAction::Settings => (callbacks.on_open_settings)(),
                MenuAction::History => (callbacks.on_open_history)(),
                MenuAction::Pin(pin) => (callbacks.on_toggle_pin)(pin),
                MenuAction::Quit => (callbacks.on_quit)(),
            }
        }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HasteTrayStatusTarget"]
    #[ivars = StatusIvars]
    struct StatusTarget;

    unsafe impl NSObjectProtocol for StatusTarget {}

    unsafe impl NSMenuDelegate for StatusTarget {
        #[unsafe(method(menuNeedsUpdate:))]
        #[allow(non_snake_case)]
        fn menuNeedsUpdate(&self, menu: &NSMenu) {
            self.rebuild(menu);
        }
    }
);

impl StatusTarget {
    fn rebuild(&self, menu: &NSMenu) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let (status, pinned) = {
            let state = self.ivars().state.lock().unwrap_or_else(|e| e.into_inner());
            (state.status.clone(), state.pinned)
        };

        menu.removeAllItems();
        let actions = vec![
            MenuAction::Settings,
            MenuAction::History,
            MenuAction::Pin(!pinned),
            MenuAction::Quit,
        ];
        let callbacks = self.ivars().callbacks.clone();
        // SAFETY: main-thread NSObject initialization immediately following set_ivars.
        let target: Retained<MenuTarget> = unsafe {
            msg_send![
                super(mtm.alloc().set_ivars(MenuIvars { actions, callbacks })),
                init
            ]
        };
        let target_obj: &AnyObject = &target;

        let open = make_item(mtm, "Open Haste…", true, None, target_obj, 0);
        open.setImage(Some(&self.ivars().settings_icon));
        menu.addItem(&open);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&make_item(
            mtm,
            &format!("Haste: {status}"),
            false,
            None,
            target_obj,
            -1,
        ));
        menu.addItem(&make_item(
            mtm,
            "History & Artifacts",
            true,
            None,
            target_obj,
            1,
        ));
        menu.addItem(&make_item(
            mtm,
            "Always show pill",
            true,
            Some(pinned),
            target_obj,
            2,
        ));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&make_item(
            mtm,
            "Quit Haste",
            true,
            None,
            target_obj,
            3,
        ));
        *self.ivars().last_target.borrow_mut() = Some(target);
    }
}

fn make_item(
    mtm: MainThreadMarker,
    label: &str,
    enabled: bool,
    checked: Option<bool>,
    target: &AnyObject,
    tag: isize,
) -> Retained<NSMenuItem> {
    // SAFETY: main-thread NSMenuItem; target is retained until the next menu rebuild.
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str(label),
            Some(sel!(hasteTrayPick:)),
            &NSString::from_str(""),
        )
    };
    // SAFETY: target responds to hasteTrayPick:.
    unsafe { item.setTarget(Some(target)) };
    item.setTag(tag);
    item.setEnabled(enabled);
    if let Some(checked) = checked {
        item.setState(if checked { 1 } else { 0 });
    }
    item
}

fn png_image(
    mtm: MainThreadMarker,
    one: &[u8],
    two: &[u8],
    point: f64,
    template: bool,
) -> Retained<NSImage> {
    let space = NSSize::new(point, point);
    let image = NSImage::initWithSize(mtm.alloc(), space);
    for bytes in [one, two] {
        let data = NSData::with_bytes(bytes);
        if let Some(rep) = objc2_app_kit::NSBitmapImageRep::imageRepWithData(&data) {
            rep.setSize(space);
            image.addRepresentation(&rep);
        }
    }
    image.setTemplate(template);
    image
}

thread_local! {
    static ITEMS: RefCell<Vec<(Retained<NSStatusItem>, Retained<StatusTarget>)>> =
        RefCell::new(Vec::new());
}

pub(crate) struct MacTray {
    state: Arc<Mutex<MenuState>>,
}

impl MacTray {
    pub fn install(initial_pinned: bool, callbacks: TrayCallbacks) -> Self {
        let state = Arc::new(Mutex::new(MenuState {
            status: "Idle".into(),
            pinned: initial_pinned,
        }));
        let Some(mtm) = MainThreadMarker::new() else {
            eprintln!("haste: tray unavailable: must install on the main thread");
            return Self { state };
        };
        let callbacks = Arc::new(callbacks);
        let settings_icon = png_image(
            mtm,
            include_bytes!("../../../assets/app-icon/menu-app-16.png"),
            include_bytes!("../../../assets/app-icon/menu-app-32.png"),
            16.0,
            false,
        );
        let hare = png_image(
            mtm,
            include_bytes!("../../../assets/tray/hareTemplate.png"),
            include_bytes!("../../../assets/tray/hareTemplate@2x.png"),
            16.0,
            true,
        );
        let target: Retained<StatusTarget> = unsafe {
            msg_send![
                super(mtm.alloc().set_ivars(StatusIvars {
                    state: state.clone(),
                    callbacks,
                    settings_icon,
                    last_target: RefCell::new(None),
                })),
                init
            ]
        };
        let item = NSStatusBar::systemStatusBar()
            .statusItemWithLength(objc2_app_kit::NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            button.setImage(Some(&hare));
            button.setImageScaling(NSImageScaling::ScaleProportionallyDown);
            button.setToolTip(Some(&NSString::from_str("Haste: hold the hotkey to speak")));
        }
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        menu.setDelegate(Some(ProtocolObject::from_ref(&*target)));
        item.setMenu(Some(&menu));
        target.rebuild(&menu);
        ITEMS.with(|items| items.borrow_mut().push((item, target)));
        Self { state }
    }

    pub fn set_status(&self, status: &str) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.status != status {
            status.clone_into(&mut state.status);
        }
    }

    pub fn set_pinned(&self, pinned: bool) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.pinned = pinned;
    }
}


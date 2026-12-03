use async_channel::Sender;
use objc2::{
    ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength,
};
use objc2_foundation::{NSObject, NSString, ns_string};

use super::{TransportAvailability, TrayCommand};

const ACTIONS: [(&str, TrayCommand); 5] = [
    ("Воспроизвести / пауза", TrayCommand::TogglePlayback),
    ("Предыдущий трек", TrayCommand::Previous),
    ("Следующий трек", TrayCommand::Next),
    ("Открыть Mediadeka", TrayCommand::Open),
    ("Выйти из Mediadeka", TrayCommand::Quit),
];

define_class!(
    #[unsafe(super = NSObject)]
    #[name = "MediadekaStatusMenuTarget"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Sender<TrayCommand>]
    struct MenuTarget;

    impl MenuTarget {
        #[unsafe(method(dispatchMediadekaTrayCommand:))]
        fn dispatch(&self, item: &NSMenuItem) {
            let action = usize::try_from(item.tag()).ok().and_then(|tag| ACTIONS.get(tag));
            if item.isEnabled() && let Some((_, command)) = action {
                let _ = self.ivars().try_send(*command);
            }
        }
    }
);

pub(super) struct Tray {
    status_bar: Retained<NSStatusBar>,
    status_item: Retained<NSStatusItem>,
    menu: Retained<NSMenu>,
    _target: Retained<MenuTarget>,
    _thread: MainThreadMarker,
}

impl Tray {
    pub(super) fn new(
        commands: Sender<TrayCommand>,
        availability: TransportAvailability,
    ) -> Result<Self, String> {
        let thread = MainThreadMarker::new()
            .ok_or("Меню Mediadeka можно создать только в главном потоке macOS.")?;
        let target = MenuTarget::alloc(thread).set_ivars(commands);
        let target: Retained<MenuTarget> = unsafe { msg_send![super(target), init] };
        let title = ns_string!("Mediadeka");
        let menu = NSMenu::initWithTitle(NSMenu::alloc(thread), title);
        menu.setAutoenablesItems(false);

        for (index, (label, command)) in ACTIONS.iter().enumerate() {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(thread),
                    &NSString::from_str(label),
                    Some(sel!(dispatchMediadekaTrayCommand:)),
                    ns_string!(""),
                )
            };
            item.setTag(index as isize);
            unsafe { item.setTarget(Some(target.as_super().as_super())) };
            item.setEnabled(availability.allows(command));
            menu.addItem(&item);
            if matches!(command, TrayCommand::Next) {
                menu.addItem(&NSMenuItem::separatorItem(thread));
            }
        }

        let status_bar = NSStatusBar::systemStatusBar();
        let status_item = status_bar.statusItemWithLength(NSVariableStatusItemLength);
        let Some(button) = status_item.button(thread) else {
            status_bar.removeStatusItem(&status_item);
            return Err("Не удалось создать значок Mediadeka в строке меню.".into());
        };
        button.setAccessibilityLabel(Some(title));
        button.setToolTip(Some(title));
        if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            ns_string!("music.note"),
            Some(title),
        ) {
            image.setTemplate(true);
            button.setImage(Some(&image));
        } else {
            button.setTitle(title);
        }
        status_item.setMenu(Some(&menu));

        Ok(Self {
            status_bar,
            status_item,
            menu,
            _target: target,
            _thread: thread,
        })
    }

    pub(super) fn set_transport_availability(&self, availability: TransportAvailability) {
        for item in self.menu.itemArray().iter() {
            if !item.isSeparatorItem()
                && let Some((_, command)) = usize::try_from(item.tag())
                    .ok()
                    .and_then(|tag| ACTIONS.get(tag))
            {
                item.setEnabled(availability.allows(command));
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        for item in self.menu.itemArray().iter() {
            unsafe {
                item.setAction(None);
                item.setTarget(None);
            }
        }
        self.menu.cancelTracking();
        self.status_item.setMenu(None);
        self.status_bar.removeStatusItem(&self.status_item);
    }
}

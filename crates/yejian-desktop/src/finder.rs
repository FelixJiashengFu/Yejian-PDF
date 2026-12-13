//! Finder sends "open documents" Apple events, not command-line arguments.
//! Listen before winit starts AppKit, without replacing winit's app delegate.

use std::cell::{OnceCell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;

use objc2::rc::{Retained, autoreleasepool};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::NSApplicationWillFinishLaunchingNotification;
use objc2_core_services::{kAEOpenDocuments, kCoreEventClass, keyDirectObject, typeAEList};
use objc2_foundation::{
    NSAppleEventDescriptor as Descriptor, NSAppleEventManager, NSNotification,
    NSNotificationCenter, NSObject,
};

#[derive(Default)]
struct Inbox {
    paths: RefCell<VecDeque<PathBuf>>,
    context: OnceCell<egui::Context>,
}

fn pdf_path(item: &Descriptor) -> Option<PathBuf> {
    // Foundation also coerces Finder aliases to file URLs. Never parse URL strings by hand.
    let url = item.fileURLValue()?;
    if !url.isFileURL() {
        return None;
    }
    let path = url.to_file_path()?;
    path.extension()?
        .eq_ignore_ascii_case("pdf")
        .then_some(path)
}

impl Inbox {
    fn receive(&self, event: &Descriptor) {
        let Some(files) = event.paramDescriptorForKeyword(keyDirectObject) else {
            return;
        };
        if files.descriptorType() == typeAEList {
            // Apple event lists are one-based.
            for index in 1..=files.numberOfItems() {
                if let Some(item) = files.descriptorAtIndex(index)
                    && let Some(path) = pdf_path(&item)
                {
                    self.paths.borrow_mut().push_back(path);
                }
            }
        } else if let Some(path) = pdf_path(&files) {
            self.paths.borrow_mut().push_back(path);
        }
        // On cold launch there is no window yet. The first frame drains the queue.
        if let Some(ctx) = self.context.get() {
            ctx.request_repaint();
        }
    }
}

define_class!(
    // SAFETY: NSObject has no extra subclassing requirements. AppKit delivers
    // both notifications and Apple events on the main thread.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Inbox]
    #[name = "YejianDocumentObserver"]
    struct Observer;

    impl Observer {
        #[unsafe(method(yejianWillLaunch:))]
        fn will_launch(&self, _notification: &NSNotification) {
            // SAFETY: the selector below accepts the event and reply descriptors.
            unsafe {
                NSAppleEventManager::sharedAppleEventManager()
                    .setEventHandler_andSelector_forEventClass_andEventID(
                        self, sel!(yejianOpen:reply:), kCoreEventClass, kAEOpenDocuments,
                    );
            }
        }

        #[unsafe(method(yejianOpen:reply:))]
        fn open(&self, event: &Descriptor, _reply: Option<&Descriptor>) {
            self.ivars().receive(event);
        }
    }
);

pub struct Finder(Retained<Observer>);

impl Finder {
    pub fn install() -> Self {
        let mtm = MainThreadMarker::new().expect("Finder integration requires the main thread");
        autoreleasepool(|_| {
            let observer = Observer::alloc(mtm).set_ivars(Inbox::default());
            // SAFETY: NSObject's init returns the initialized observer. The
            // notification selector takes one NSNotification, and Finder owns
            // the observer until it unregisters in Drop.
            unsafe {
                let observer: Retained<Observer> = msg_send![super(observer), init];
                NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                    &observer,
                    sel!(yejianWillLaunch:),
                    Some(NSApplicationWillFinishLaunchingNotification),
                    None,
                );
                Self(observer)
            }
        })
    }

    pub fn attach(self, ctx: &egui::Context) -> Self {
        self.0.ivars().context.get_or_init(|| ctx.clone());
        self
    }

    pub fn next_path(&self) -> Option<PathBuf> {
        self.0.ivars().paths.borrow_mut().pop_front()
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        // SAFETY: remove the same observer that we registered in install.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(&self.0) };
        NSAppleEventManager::sharedAppleEventManager()
            .removeEventHandlerForEventClass_andEventID(kCoreEventClass, kAEOpenDocuments);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_foundation::NSURL;

    fn file(path: &str) -> Retained<Descriptor> {
        Descriptor::descriptorWithFileURL(&NSURL::from_file_path(path).unwrap())
    }

    fn open_event(files: &Descriptor) -> Retained<Descriptor> {
        let event =
            Descriptor::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
                kCoreEventClass,
                kAEOpenDocuments,
                None,
                -1,
                0,
            );
        event.setParamDescriptor_forKeyword(files, keyDirectObject);
        event
    }

    #[test]
    fn queues_launch_and_running_events_in_order() {
        autoreleasepool(|_| {
            let inbox = Inbox::default();
            let first = "/Users/Shared/页间 #1 %.pdf";
            let second = "/Users/Shared/第二份.PDF";
            let list = Descriptor::listDescriptor();
            list.insertDescriptor_atIndex(&file(first), 1);
            list.insertDescriptor_atIndex(&file("/Users/Shared/test.txt"), 2);
            list.insertDescriptor_atIndex(&file(second), 3);
            inbox.receive(&open_event(&list));
            inbox.context.get_or_init(egui::Context::default);
            inbox.receive(&open_event(&file(first)));
            let paths: Vec<_> = inbox.paths.into_inner().into_iter().collect();
            assert_eq!(paths, [first, second, first].map(PathBuf::from));
        });
    }
}

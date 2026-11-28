//! Process-lifetime Desktop instance ownership.

/// Minimal application operations needed for instance ownership. The native shell
/// implements this over its platform single-instance primitive.
pub trait DesktopSingleInstanceApplication {
    fn request_single_instance_lock(&mut self) -> bool;
    fn quit(&mut self);
    fn on_second_instance(&mut self, listener: Box<dyn FnMut() + Send + 'static>);
}

/// Claim the process-lifetime Desktop lock and route later launches to the owner.
/// Returns true only in the process that may access the Desktop profile.
pub fn claim_desktop_single_instance(
    application: &mut dyn DesktopSingleInstanceApplication,
    focus_owner: impl FnMut() + Send + 'static,
) -> bool {
    if !application.request_single_instance_lock() {
        application.quit();
        return false;
    }
    application.on_second_instance(Box::new(focus_owner));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Application {
        lock: bool,
        quit: bool,
        listeners: usize,
    }

    impl DesktopSingleInstanceApplication for Application {
        fn request_single_instance_lock(&mut self) -> bool {
            self.lock
        }

        fn quit(&mut self) {
            self.quit = true;
        }

        fn on_second_instance(&mut self, _listener: Box<dyn FnMut() + Send + 'static>) {
            self.listeners += 1;
        }
    }

    #[test]
    fn losing_process_quits_without_listener() {
        let mut application = Application::default();
        assert!(!claim_desktop_single_instance(&mut application, || {}));
        assert!(application.quit);
        assert_eq!(application.listeners, 0);
        application.lock = true;
        application.quit = false;
        assert!(claim_desktop_single_instance(&mut application, || {}));
        assert!(!application.quit);
        assert_eq!(application.listeners, 1);
    }
}

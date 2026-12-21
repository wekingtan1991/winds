//! Use-case orchestration and side-effect ports.

/// Side-effect port for shell interactions.
pub trait ShellPort {}

/// Side-effect port for native dialogs.
pub trait DialogPort {}

/// Side-effect port for application updates.
pub trait UpdatePort {}

/// Persistence port for application settings.
pub trait SettingsStore {}

#[cfg(test)]
mod tests {
    use super::{DialogPort, SettingsStore, ShellPort, UpdatePort};

    struct Ports;

    impl ShellPort for Ports {}
    impl DialogPort for Ports {}
    impl UpdatePort for Ports {}
    impl SettingsStore for Ports {}

    #[test]
    fn all_ports_are_implementable_by_a_host() {
        fn assert_ports<T: ShellPort + DialogPort + UpdatePort + SettingsStore>(_: &T) {}
        assert_ports(&Ports);
    }
}

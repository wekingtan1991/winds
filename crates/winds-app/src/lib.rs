//! Use-case orchestration and side-effect ports.

pub mod ports;

#[cfg(test)]
mod tests {
    use super::ports::{
        dialog::DialogPort, settings::SettingsStore, shell::ShellPort, update::UpdatePort,
    };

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

//! Use-case orchestration and side-effect ports.

pub mod cancellation;
pub mod ports;
pub mod usecases;

#[cfg(test)]
mod tests {
    use super::cancellation::CancelToken;
    use super::ports::{
        dialog::DialogPort,
        directory::{DirectoryError, DirectoryPort},
        settings::SettingsStore,
        shell::ShellPort,
        update::UpdatePort,
    };
    use winds_core::contract::{DirTarget, PageRequest, PageResponse};
    use winds_core::paths::{AddressLocation, PathsError};

    struct Ports;

    impl ShellPort for Ports {}
    impl DialogPort for Ports {}
    impl UpdatePort for Ports {}
    impl SettingsStore for Ports {}

    impl DirectoryPort for Ports {
        fn resolve_address(&self, _input: &str) -> Result<AddressLocation, DirectoryError> {
            Err(DirectoryError::Paths(PathsError::InvalidAddress {
                context: winds_core::diagnostics::DiagnosticContext::new("ports-test"),
            }))
        }

        fn resolve_child_directory(
            &self,
            _parent: &DirTarget,
            _name: &str,
        ) -> Result<AddressLocation, DirectoryError> {
            Err(DirectoryError::Paths(PathsError::InvalidAddress {
                context: winds_core::diagnostics::DiagnosticContext::new("ports-test"),
            }))
        }

        async fn list_page(
            &self,
            _request: PageRequest,
            _cancel: CancelToken,
        ) -> Result<PageResponse, DirectoryError> {
            Err(DirectoryError::Cancelled)
        }
    }

    #[test]
    fn all_ports_are_implementable_by_a_host() {
        fn assert_ports<T: ShellPort + DialogPort + UpdatePort + SettingsStore + DirectoryPort>(
            _: &T,
        ) {
        }
        assert_ports(&Ports);
    }
}

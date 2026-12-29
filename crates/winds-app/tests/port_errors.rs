//! Behavioral specifications for port-owned error enums.

use winds_app::ports::dialog::DialogError;
use winds_app::ports::settings::SettingsError;
use winds_app::ports::shell::ShellError;
use winds_app::ports::update::UpdateError;
use winds_core::diagnostics::{MessageKey, UserFacingError};

const INTERNAL_PATH: &str = r"D:\winds-fixture\private\report.txt";

#[test]
fn port_errors_are_distinct_types() {
    fn assert_distinct<A, B, C, D>(_: &A, _: &B, _: &C, _: &D) {}

    assert_distinct(
        &ShellError::Cancelled,
        &DialogError::Cancelled,
        &UpdateError::CheckFailed,
        &SettingsError::LoadFailed,
    );
}

#[test]
fn each_port_error_maps_to_its_own_locale_key() {
    assert_eq!(
        ShellError::LaunchFailed.message_key(),
        MessageKey::SHELL_FAILED
    );
    assert_eq!(
        DialogError::ShowFailed.message_key(),
        MessageKey::DIALOG_FAILED
    );
    assert_eq!(
        UpdateError::InstallFailed.message_key(),
        MessageKey::UPDATE_FAILED
    );
    assert_eq!(
        SettingsError::SaveFailed.message_key(),
        MessageKey::SETTINGS_SAVE_FAILED
    );
    assert_eq!(
        ShellError::LaunchFailed.user_summary().key(),
        MessageKey::SHELL_FAILED
    );
}

#[test]
fn port_error_output_never_contains_path_details() {
    let errors: Vec<&dyn UserFacingError> = vec![
        &ShellError::LaunchFailed,
        &ShellError::Cancelled,
        &DialogError::ShowFailed,
        &DialogError::Cancelled,
        &UpdateError::CheckFailed,
        &UpdateError::InstallFailed,
        &SettingsError::LoadFailed,
        &SettingsError::SaveFailed,
    ];

    for error in errors {
        let summary = error.user_summary();
        assert!(
            !format!("{summary:?}").contains(INTERNAL_PATH),
            "user summary must not contain path details",
        );
        assert!(
            !summary.key().as_str().contains(INTERNAL_PATH),
            "locale key must not contain path details",
        );
    }

    assert!(!format!("{}", ShellError::LaunchFailed).contains(INTERNAL_PATH));
    assert!(!format!("{:?}", ShellError::LaunchFailed).contains(INTERNAL_PATH));
}

#![cfg(debug_assertions)]

use frontend::{
    forms::{FormUpdate, apply},
    game::{MCConfig, MCInfo, MCType, ui_game_list},
    ui::{AppWindow, GameStep, JavaCheckResult},
};
use i_slint_backend_testing::{
    ElementHandle, TestingBackend, TestingBackendOptions, mock_elapsed_time,
};
use slint::{ComponentHandle, LogicalSize, platform::PointerEventButton};
use std::time::Duration;

fn window() -> AppWindow {
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        mock_time: true,
        renderer_name: Some("software".into()),
        ..Default::default()
    })))
    .unwrap();
    let ui = AppWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    ui.window().set_size(LogicalSize::new(650., 460.));
    ui.show().unwrap();
    ui
}

fn settle(ui: &AppWindow) {
    ui.window().take_snapshot().unwrap();
    mock_elapsed_time(Duration::from_millis(300));
    ui.window().take_snapshot().unwrap();
}

fn button(ui: &AppWindow, text: &str) -> ElementHandle {
    settle(ui);
    ElementHandle::find_by_accessible_label(ui, text)
        .find(|item| item.computed_opacity() > 0.9 && item.size().width > 0.)
        .unwrap_or_else(|| panic!("missing button {text}"))
}

fn click(ui: &AppWindow, text: &str) {
    button(ui, text).mock_single_click(PointerEventButton::Left);
}

#[test]
fn java_back_and_reopen_discards_previous_checks() {
    let ui = window();
    click(&ui, "Java");
    assert_eq!(button(&ui, "Delete").accessible_enabled(), Some(false));
    click(&ui, "Add");
    assert!(ui.get_adding_java());
    ui.set_java_path("first".into());
    click(&ui, "Detect");
    let first = ui.get_java_request();
    assert_ne!(first, 0);
    click(&ui, "Back");
    assert!(!ui.get_adding_java());
    click(&ui, "Add");
    assert!(ui.get_java_path().is_empty());
    ui.set_java_path("second".into());
    click(&ui, "Detect");
    let second = ui.get_java_request();
    assert_ne!(first, second);
    apply(&ui, first, FormUpdate::Saved);
    assert!(ui.get_adding_java());
    assert_eq!(ui.get_java_request(), second);
    ui.set_java_path("changed".into());
    apply(
        &ui,
        second,
        FormUpdate::JavaCheck("second".into(), JavaCheckResult::Detected, "21".into()),
    );
    assert_eq!(ui.get_check_result(), JavaCheckResult::None);
    assert_eq!(ui.get_java_request(), 0);
    click(&ui, "Detect");
    apply(
        &ui,
        ui.get_java_request(),
        FormUpdate::JavaCheck("changed".into(), JavaCheckResult::Detected, "21".into()),
    );
    assert_eq!(ui.get_check_version(), "21");
}

fn settings() -> FormUpdate {
    FormUpdate::Settings(
        Box::new(MCConfig {
            description: "original".into(),
            game_args: vec![],
            height: 480,
            java_index: -1,
            jvm_args: vec![],
            separated: false,
            width: 800,
            wrapper: String::new(),
            xms: String::new(),
            xmx: String::new(),
        }),
        vec![],
    )
}

#[test]
fn game_navigation_rejects_stale_results_and_recovers_after_failure() {
    let ui = window();
    click(&ui, "Games");
    assert_eq!(button(&ui, "Edit").accessible_enabled(), Some(false));
    click(&ui, "Add");
    assert_eq!(ui.get_game_step(), GameStep::SelectVersion);
    let first = ui.get_game_request();
    assert_ne!(first, 0);
    assert_eq!(button(&ui, "Next").accessible_enabled(), Some(false));
    apply(&ui, first, FormUpdate::Failed);
    click(&ui, "Retry");
    assert_ne!(ui.get_game_request(), first);
    click(&ui, "Back");
    assert_eq!(ui.get_game_step(), GameStep::List);
    ui.set_game_model(ui_game_list(&vec![MCInfo {
        version: "test".into(),
        game_type: MCType::Release,
        description: String::new(),
    }]));
    ui.set_game_index(0);
    click(&ui, "Edit");
    assert_eq!(ui.get_edit_version(), "test");
    apply(&ui, first, FormUpdate::Saved);
    assert_eq!(ui.get_game_step(), GameStep::Edit);
    apply(&ui, ui.get_game_request(), settings());
    assert!(ui.get_game_ready());
    assert_eq!(ui.get_game_config().java_index, -1);
    click(&ui, "Save");
    apply(&ui, ui.get_game_request(), FormUpdate::Failed);
    assert_eq!(ui.get_game_step(), GameStep::Edit);
    click(&ui, "Save");
    apply(&ui, ui.get_game_request(), FormUpdate::Saved);
    assert_eq!(ui.get_game_step(), GameStep::List);
}

#[test]
fn accounts_only_allow_login_after_the_browser_request_succeeds() {
    let ui = window();
    click(&ui, "Account");
    click(&ui, "Add");
    assert!(ui.get_adding_account());
    let first = ui.get_account_request();
    apply(
        &ui,
        first,
        FormUpdate::OfflineAccount("Example".into(), "uuid".into()),
    );
    assert_eq!(ui.get_offline_name(), "Example");
    assert_eq!(
        button(&ui, "Finish Login").accessible_enabled(),
        Some(false)
    );
    click(&ui, "Open in Web Browser");
    apply(
        &ui,
        ui.get_account_request(),
        FormUpdate::LoginReady(
            "ABCD-1234".into(),
            "https://microsoft.com/devicelogin".into(),
        ),
    );
    assert!(ui.get_login_ready());
    assert_eq!(ui.get_login_code(), "ABCD-1234");
    assert_eq!(ui.get_login_url(), "https://microsoft.com/devicelogin");
    click(&ui, "Finish Login");
    apply(&ui, ui.get_account_request(), FormUpdate::Failed);
    assert!(!ui.get_login_ready());
    assert!(ui.get_adding_account());
    click(&ui, "Add Offline Account");
    apply(&ui, ui.get_account_request(), FormUpdate::Saved);
    assert!(!ui.get_adding_account());
}

#[test]
fn version_selection_survives_back_from_settings() {
    let ui = window();
    click(&ui, "Games");
    click(&ui, "Add");
    apply(
        &ui,
        ui.get_game_request(),
        FormUpdate::Versions(vec![frontend::game::MCDL {
            version: "1.21.1".into(),
            game_type: MCType::Release,
            url: String::new(),
        }]),
    );
    settle(&ui);
    let table = ElementHandle::find_by_element_id(&ui, "GamesPage::games")
        .next()
        .unwrap();
    let loaders = ElementHandle::find_by_element_id(&ui, "GamesPage::mods")
        .next()
        .unwrap();
    assert!(table.absolute_position().x + table.size().width <= loaders.absolute_position().x);
    assert!(loaders.size().width >= 180.);
    assert!(loaders.absolute_position().x + loaders.size().width <= 650.);
    let mut position = table.absolute_position();
    position.x += 50.;
    position.y += 60.;
    use slint::platform::WindowEvent;
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    click(&ui, "Next");
    assert_eq!(ui.get_game_step(), GameStep::Customize);
    apply(&ui, ui.get_game_request(), settings());
    let mut config = ui.get_game_config();
    config.description = "draft".into();
    ui.set_game_config(config);
    click(&ui, "Back");
    assert_eq!(ui.get_game_step(), GameStep::SelectVersion);
    click(&ui, "Next");
    assert_eq!(ui.get_game_step(), GameStep::Customize);
    apply(&ui, ui.get_game_request(), settings());
    assert_eq!(ui.get_game_config().description, "draft");
}

#[test]
fn closing_game_page_invalidates_pending_responses() {
    let ui = window();
    click(&ui, "Games");
    click(&ui, "Add");
    let previous = ui.get_game_request();
    click(&ui, "Java");
    assert_eq!(slint::Model::row_count(&ui.get_game_versions()), 0);
    assert_eq!(slint::Model::row_count(&ui.get_game_loaders()), 0);
    click(&ui, "Games");
    assert_eq!(ui.get_game_step(), GameStep::List);
    click(&ui, "Add");
    let current = ui.get_game_request();
    apply(&ui, previous, FormUpdate::Failed);
    assert_eq!(ui.get_game_request(), current);
    slint::select_bundled_translation("zh_CN").unwrap();
    ui.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
    ui.window().set_size(LogicalSize::new(900., 675.));
    ui.window()
        .dispatch_event(slint::platform::WindowEvent::Resized {
            size: LogicalSize::new(600., 450.),
        });
    click(&ui, "返回");
    assert_eq!(ui.get_game_step(), GameStep::List);
    apply(&ui, current, FormUpdate::Saved);
    assert_eq!(ui.get_game_step(), GameStep::List);
}

#[test]
fn account_actions_stay_stacked_and_add_is_under_switch() {
    use frontend::account::{Account, AccountType, ui_acc_list};

    let ui = window();
    ui.set_acc_list(ui_acc_list(
        &vec![Account {
            account_type: AccountType::Legacy,
            avatar: None,
            token: String::new(),
            user_name: "Example".into(),
            uuid: "uuid".into(),
        }],
        48,
    ));
    click(&ui, "Account");
    let edit = button(&ui, "Edit");
    let switch = button(&ui, "Switch");
    assert_eq!(edit.absolute_position().x, switch.absolute_position().x);
    assert!(edit.absolute_position().y + edit.size().height <= switch.absolute_position().y);
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "Add")
            .next()
            .is_none()
    );
    click(&ui, "Switch");
    assert!(button(&ui, "Add").absolute_position().y > switch.absolute_position().y);
    click(&ui, "Add");
    assert!(ui.get_adding_account());
    click(&ui, "Back");
    assert!(!ui.get_adding_account());
    click(&ui, "Add");
    assert!(ui.get_adding_account());
}

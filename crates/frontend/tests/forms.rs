#![cfg(debug_assertions)]

use frontend::{
    forms::{FormUpdate, apply},
    game::{MCConfig, MCInfo, MCType, ui_game_list},
    ui::{AppWindow, GameStep, JavaCheckResult},
};
use i_slint_backend_testing::{
    AccessibleRole, ElementHandle, TestingBackend, TestingBackendOptions, mock_elapsed_time,
};
use slint::{
    ComponentHandle, LogicalSize, ModelRc, StandardListViewItem, VecModel,
    platform::PointerEventButton,
};
use std::rc::Rc;
use std::time::Duration;

fn window() -> AppWindow {
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        mock_time: true,
        renderer_name: Some("software".into()),
        ..Default::default()
    })))
    .unwrap();
    let ui = AppWindow::new().unwrap();
    frontend::game::bind_instances(&ui, tokio::sync::mpsc::unbounded_channel().0);
    ui.on_instance(|_, _, _, _| {});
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
        .find(|item| {
            item.accessible_role() == Some(AccessibleRole::Button)
                && item.computed_opacity() > 0.9
                && item.size().width > 0.
        })
        .unwrap_or_else(|| panic!("missing button {text}"))
}

fn click(ui: &AppWindow, text: &str) {
    button(ui, text).mock_single_click(PointerEventButton::Left);
}

fn popup_menu_items(ui: &AppWindow) -> Vec<ElementHandle> {
    settle(ui);
    ElementHandle::find_by_element_type_name(ui, "MenuRow")
        .filter(|item| item.size().width > 0. && item.computed_opacity() > 0.9)
        .collect()
}

fn menu_items(ui: &AppWindow, trigger: &str) -> Vec<ElementHandle> {
    click(ui, trigger);
    popup_menu_items(ui)
}

fn menu_item<'a>(items: &'a [ElementHandle], title: &str) -> &'a ElementHandle {
    items
        .iter()
        .find(|item| item.accessible_label().as_deref() == Some(title))
        .unwrap_or_else(|| panic!("missing menu item {title}"))
}

fn menu_has(items: &[ElementHandle], title: &str) -> bool {
    items
        .iter()
        .any(|item| item.accessible_label().as_deref() == Some(title))
}

fn menu_item_enabled(items: &[ElementHandle], title: &str) -> bool {
    menu_item(items, title).accessible_enabled() != Some(false)
}

fn choose_menu(ui: &AppWindow, trigger: &str, title: &str) {
    let items = menu_items(ui, trigger);
    menu_item(&items, title).mock_single_click(PointerEventButton::Left);
    settle(ui);
}

fn file_rows() -> ModelRc<ModelRc<StandardListViewItem>> {
    let row: ModelRc<StandardListViewItem> = ModelRc::from(Rc::new(VecModel::from(vec![
        StandardListViewItem::from("example.jar"),
        StandardListViewItem::from("Enabled"),
        StandardListViewItem::from("1"),
    ])));
    ModelRc::from(Rc::new(VecModel::from(vec![row])))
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
            icon: String::new(),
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
        id: "test".into(),
        instance_name: None,
        profile: "test".into(),
        loader: String::new(),
        separated: false,
        version: "test".into(),
        game_type: MCType::Release,
        description: String::new(),
        icon: String::new(),
    }]));
    ui.set_game_index(0);
    click(&ui, "test");
    assert_eq!(ui.get_game_step(), GameStep::Instances);
    assert_eq!(button(&ui, "Add").accessible_enabled(), Some(false));
    let delete_version = button(&ui, "Delete version");
    let back = button(&ui, "Back");
    assert!((delete_version.absolute_position().y - back.absolute_position().y).abs() < 2.);
    choose_menu(&ui, "More instance actions for Default", "Edit");
    assert_eq!(ui.get_edit_version(), "test");
    assert_eq!(ui.get_edit_name(), "Default");
    assert!(!ui.get_custom_edit());
    apply(&ui, first, FormUpdate::Saved);
    assert_eq!(ui.get_game_step(), GameStep::Edit);
    apply(&ui, ui.get_game_request(), settings());
    assert!(ui.get_game_ready());
    assert_eq!(ui.get_game_config().java_index, -1);
    settle(&ui);
    assert!(
        !ElementHandle::find_by_accessible_label(&ui, "Delete instance")
            .any(|e| e.computed_opacity() > 0.9)
    );
    ui.invoke_delete_confirmed("test".into());
    assert_eq!(ui.get_game_request(), 0);
    click(&ui, "Save");
    apply(&ui, ui.get_game_request(), FormUpdate::Failed);
    assert_eq!(ui.get_game_step(), GameStep::Edit);
    click(&ui, "Save");
    apply(&ui, ui.get_game_request(), FormUpdate::Saved);
    assert_eq!(ui.get_game_step(), GameStep::Instances);

    let token = std::rc::Rc::new(std::cell::Cell::new(0));
    let captured = token.clone();
    ui.on_del_version(move |id, group| {
        assert_eq!(group, "test");
        captured.set(id);
    });
    click(&ui, "Delete version");
    assert_ne!(token.get(), 0);
    assert_eq!(ui.get_game_request(), 0);
    click(&ui, "Back");
    click(&ui, "test");
    ui.invoke_version_delete_confirmed(token.get(), "test".into());
    assert_eq!(ui.get_game_request(), 0);
    click(&ui, "Delete version");
    ui.invoke_version_delete_confirmed(token.get(), "test".into());
    assert_ne!(ui.get_game_request(), 0);
    ui.set_game_model(Default::default());
    apply(&ui, ui.get_game_request(), FormUpdate::Saved);
    assert_eq!(ui.get_game_step(), GameStep::List);
}

#[test]
fn instance_management_uses_id_and_disables_actions_until_loaded() {
    let ui = window();
    let games = [
        MCInfo {
            id: "fabric-old/survival".into(),
            instance_name: Some("survival".into()),
            profile: "fabric-old".into(),
            loader: "fabric".into(),
            separated: true,
            version: "fabric-old".into(),
            game_type: MCType::Release,
            description: String::new(),
            icon: String::new(),
        },
        MCInfo {
            id: "fabric-old".into(),
            instance_name: None,
            profile: "fabric-old".into(),
            loader: "fabric".into(),
            separated: true,
            version: "fabric-old".into(),
            game_type: MCType::Release,
            description: String::new(),
            icon: String::new(),
        },
    ];
    use slint::Model;
    let labels = frontend::game::ui_combo_box_list(&ui, &games);
    assert_eq!(labels.row_data(0).unwrap(), "survival (fabric-old)");
    assert_eq!(labels.row_data(1).unwrap(), "fabric-old");
    ui.set_game_model(ui_game_list(&games));
    ui.set_game_index(0);
    click(&ui, "Games");
    click(&ui, "fabric-old");
    assert_eq!(button(&ui, "Add").accessible_enabled(), Some(true));
    ui.on_create_instance(|_, group, pattern| {
        assert_eq!(group, "fabric-old");
        assert_eq!(pattern, "Instance {n}");
    });
    click(&ui, "Add");
    assert_ne!(ui.get_game_request(), 0);
    apply(&ui, ui.get_game_request(), FormUpdate::Saved);
    ui.on_list_upgrades(|_, group| assert_eq!(group, "fabric-old"));
    click(&ui, "Switch loader");
    assert_eq!(ui.get_game_step(), GameStep::SwitchLoader);
    let request = ui.get_game_request();
    click(&ui, "Back");
    apply(&ui, request, FormUpdate::Loaders(vec!["stale".into()]));
    assert_eq!(ui.get_game_step(), GameStep::Instances);
    click(&ui, "Manage survival");
    assert_eq!(ui.get_game_step(), GameStep::Manage);
    assert_eq!(ui.get_instance_id(), "fabric-old/survival");
    assert_eq!(ui.get_instance_name(), "survival");
    assert!(ui.get_instance_busy());
    assert_eq!(button(&ui, "Refresh").accessible_enabled(), Some(false));
    ui.set_instance_busy(false);
    click(&ui, "Back");
    choose_menu(&ui, "More instance actions for survival", "Edit");
    assert_eq!(ui.get_edit_version(), "fabric-old/survival");
    assert!(ui.get_custom_edit());
    apply(&ui, ui.get_game_request(), settings());
    assert_eq!(
        button(&ui, "Delete instance").accessible_enabled(),
        Some(true)
    );
    assert_eq!(ui.get_edit_name(), "survival");
    ui.set_edit_name("".into());
    assert_eq!(button(&ui, "Save").accessible_enabled(), Some(false));
    ui.set_edit_name("Creative".into());
    ui.on_edit_game(|_, original, name, _| {
        assert_eq!(original, "fabric-old/survival");
        assert_eq!(name, "Creative");
    });
    click(&ui, "Save");
    assert_ne!(ui.get_game_request(), 0);
    apply(&ui, ui.get_game_request(), FormUpdate::Failed);
    assert_eq!(ui.get_edit_name(), "Creative");
    assert_eq!(ui.get_edit_version(), "fabric-old/survival");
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
    click(&ui, "Microsoft");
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
    click(&ui, "External");
    assert_eq!(button(&ui, "Sign In").accessible_enabled(), Some(false));
    ui.set_ygg_server("https://auth.example/api/yggdrasil".into());
    ui.set_ygg_user("user@example.com".into());
    ui.set_ygg_password("secret".into());
    click(&ui, "Sign In");
    apply(
        &ui,
        ui.get_account_request(),
        FormUpdate::YggdrasilProfiles(vec!["Alice".into(), "Bob".into()]),
    );
    let selected_profile = Rc::new(std::cell::Cell::new(-1));
    let captured_profile = selected_profile.clone();
    ui.on_select_ygg_profile(move |_, index| captured_profile.set(index));
    assert_eq!(
        button(&ui, "Confirm Profile").accessible_enabled(),
        Some(true)
    );
    click(&ui, "Confirm Profile");
    assert_eq!(selected_profile.get(), 0);
    click(&ui, "Offline");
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
            auth_server: String::new(),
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

#[test]
fn game_settings_memory_validation_allows_empty_and_blocks_invalid() {
    let ui = window();
    ui.on_validate_memory(|xms, xmx, allow_empty| {
        frontend::validate_memory_code(&xms, &xmx, allow_empty)
    });
    let games = [MCInfo {
        id: "1.21".into(),
        instance_name: None,
        profile: "1.21".into(),
        loader: String::new(),
        separated: true,
        version: "1.21".into(),
        game_type: MCType::Release,
        description: String::new(),
        icon: String::new(),
    }];
    ui.set_game_model(ui_game_list(&games));
    ui.set_game_index(0);
    click(&ui, "Games");
    click(&ui, "1.21");
    choose_menu(&ui, "More instance actions for Default", "Edit");
    apply(&ui, ui.get_game_request(), settings());

    // Empty xms/xmx is allowed in GameSettings
    assert_eq!(button(&ui, "Save").accessible_enabled(), Some(true));

    // Invalid unit disables Save
    let mut bad_unit = ui.get_game_config();
    bad_unit.xmx = "2TB".into();
    ui.set_game_config(bad_unit);
    settle(&ui);
    assert_eq!(button(&ui, "Save").accessible_enabled(), Some(false));

    // xms > xmx disables Save
    let mut reversed = ui.get_game_config();
    reversed.xms = "4G".into();
    reversed.xmx = "2G".into();
    ui.set_game_config(reversed);
    settle(&ui);
    assert_eq!(button(&ui, "Save").accessible_enabled(), Some(false));

    // Valid pair re-enables Save
    let mut valid = ui.get_game_config();
    valid.xms = "1G".into();
    valid.xmx = "4G".into();
    ui.set_game_config(valid);
    settle(&ui);
    assert_eq!(button(&ui, "Save").accessible_enabled(), Some(true));
}

#[test]
fn account_token_masking_hides_show_toggle_for_msa_and_authlib_injector() {
    use frontend::account::{Account, AccountType, ui_acc_list};

    let ui = window();
    click(&ui, "Account");
    for (acc_type, expect_toggle) in [
        (AccountType::MSA, false),
        (AccountType::AuthlibInjector, false),
        (AccountType::Other, true),
    ] {
        let auth_server = if matches!(acc_type, AccountType::AuthlibInjector) {
            "https://auth.example".into()
        } else {
            String::new()
        };
        ui.set_acc_list(ui_acc_list(
            &vec![Account {
                account_type: acc_type,
                auth_server,
                avatar: None,
                token: "secret-token".into(),
                user_name: "Player".into(),
                uuid: "uuid".into(),
            }],
            48,
        ));
        ui.set_acc_index(0);
        click(&ui, "Edit");
        settle(&ui);
        let show = ElementHandle::find_by_accessible_label(&ui, "Show").next();
        assert_eq!(show.is_some(), expect_toggle);
        if expect_toggle {
            click(&ui, "Show");
            assert!(
                ElementHandle::find_by_accessible_label(&ui, "Hide")
                    .next()
                    .is_some()
            );
        }
        click(&ui, "Edit");
    }
}

#[test]
fn instance_actions_use_scoped_controls_and_menus() {
    let ui = window();
    let games = [MCInfo {
        id: "fabric-1.21".into(),
        instance_name: None,
        profile: "fabric-1.21".into(),
        loader: "fabric".into(),
        separated: true,
        version: "fabric-1.21".into(),
        game_type: MCType::Release,
        description: String::new(),
        icon: String::new(),
    }];
    ui.set_game_model(ui_game_list(&games));
    ui.set_game_index(0);
    click(&ui, "Games");
    click(&ui, "fabric-1.21");
    click(&ui, "Manage Default");
    ui.set_instance_busy(false);
    ui.set_instance_mods(file_rows());
    settle(&ui);

    // Refresh stays a direct action; folder options use a labelled dropdown.
    assert_eq!(button(&ui, "Refresh").accessible_enabled(), Some(true));
    let folder = menu_items(&ui, "Open Folder");
    for title in [
        "Game Directory",
        "Mods",
        "Shaderpacks",
        "Resourcepacks",
        "Logs",
        "Crash Reports",
    ] {
        assert!(menu_item_enabled(&folder, title), "missing {title}");
    }
    assert!(!menu_has(&folder, "Refresh"));
    assert!(folder.iter().all(|item| item.size().width <= 170.));
    menu_item(&folder, "Game Directory").mock_single_click(PointerEventButton::Left);
    settle(&ui);

    // The enabled-state pill is itself the toggle control.
    assert_eq!(
        button(&ui, "Toggle example.jar").accessible_enabled(),
        Some(true)
    );
    click(&ui, "Toggle example.jar");
    assert!(ui.get_instance_busy());
    ui.set_instance_busy(false);
    settle(&ui);

    // Mods keep update and dependency commands in the file menu.
    let items = menu_items(&ui, "More file actions for example.jar");
    for title in ["Disable", "Update", "Install dependencies", "Delete"] {
        assert!(menu_item_enabled(&items, title), "missing {title}");
    }
    menu_item(&items, "Delete").mock_single_click(PointerEventButton::Left);
    settle(&ui);
    assert_eq!(button(&ui, "Delete").accessible_enabled(), Some(true));
    click(&ui, "Cancel");

    // Shaderpacks (1) and Resourcepacks (2) hide mod-only commands.
    for kind in [1, 2] {
        ui.set_instance_content_kind(kind);
        settle(&ui);
        let items = menu_items(&ui, "More file actions for example.jar");
        assert!(menu_item_enabled(&items, "Disable"));
        assert!(menu_item_enabled(&items, "Delete"));
        assert!(!menu_has(&items, "Update"));
        assert!(!menu_has(&items, "Install dependencies"));
        menu_item(&items, "Delete").mock_single_click(PointerEventButton::Left);
        settle(&ui);
        click(&ui, "Cancel");
    }

    // Right-clicking the row opens the same scoped actions as the arrow trigger.
    let row = button(&ui, "example.jar");
    row.mock_single_click(PointerEventButton::Right);
    let items = popup_menu_items(&ui);
    assert!(menu_has(&items, "Disable"));
    assert!(menu_has(&items, "Delete"));
    menu_item(&items, "Delete").mock_single_click(PointerEventButton::Left);
    settle(&ui);
    click(&ui, "Cancel");
}

#[test]
fn instance_right_click_targets_the_clicked_row() {
    let ui = window();
    let games = [
        MCInfo {
            id: "fabric-old/survival".into(),
            instance_name: Some("survival".into()),
            profile: "fabric-old".into(),
            loader: "fabric".into(),
            separated: true,
            version: "fabric-old".into(),
            game_type: MCType::Release,
            description: String::new(),
            icon: String::new(),
        },
        MCInfo {
            id: "fabric-old".into(),
            instance_name: None,
            profile: "fabric-old".into(),
            loader: "fabric".into(),
            separated: true,
            version: "fabric-old".into(),
            game_type: MCType::Release,
            description: String::new(),
            icon: String::new(),
        },
    ];
    ui.set_game_model(ui_game_list(&games));
    ui.set_game_index(0);
    click(&ui, "Games");
    click(&ui, "fabric-old");

    let default_row = button(&ui, "Default");
    default_row.mock_single_click(PointerEventButton::Right);
    let items = popup_menu_items(&ui);
    for title in ["Edit", "Duplicate", "Open Folder"] {
        assert!(menu_has(&items, title), "missing context item {title}");
    }
    menu_item(&items, "Edit").mock_single_click(PointerEventButton::Left);
    settle(&ui);

    assert_eq!(ui.get_game_step(), GameStep::Edit);
    assert_eq!(ui.get_edit_version(), "fabric-old");
    assert_eq!(ui.get_edit_name(), "Default");
    assert_eq!(ui.get_game_index(), 0);
}

#[test]
fn home_has_no_logs_button_and_settings_opens_logs() {
    let ui = window();
    assert!(
        !ElementHandle::find_by_accessible_label(&ui, "Logs")
            .any(|item| item.accessible_role() == Some(AccessibleRole::Button))
    );
    let opened = Rc::new(std::cell::Cell::new(false));
    let captured = opened.clone();
    ui.on_open_game_logs(move || captured.set(true));
    ui.set_has_game_logs(false);
    click(&ui, "Settings");
    assert_eq!(button(&ui, "Open Logs").accessible_enabled(), Some(false));
    ui.set_has_game_logs(true);
    settle(&ui);
    click(&ui, "Open Logs");
    assert!(opened.get());
    click(&ui, "Home");
    assert!(
        !ElementHandle::find_by_accessible_label(&ui, "Logs")
            .any(|item| item.accessible_role() == Some(AccessibleRole::Button))
    );
}

#[test]
fn settings_mirror_preset_discloses_custom_urls_and_proxy_apply_submits() {
    let ui = window();
    ui.window().set_size(LogicalSize::new(600., 620.));
    let mut cfg = ui.get_config();
    cfg.dl.assets_source = "https://resources.download.minecraft.net".into();
    cfg.dl.libraries_source = "https://libraries.minecraft.net".into();
    cfg.dl.game_source = "https://piston-meta.mojang.com".into();
    cfg.dl.fabric_source = "https://maven.fabricmc.net".into();
    cfg.dl.forge_source = "https://files.minecraftforge.net".into();
    cfg.dl.neoforge_source = "https://maven.neoforged.net/releases".into();
    cfg.dl.concurrency = 8;
    ui.set_config(cfg.clone());

    click(&ui, "Settings");
    settle(&ui);

    // Custom mirror source inputs stay hidden under the Official preset.
    assert!(
        !ElementHandle::find_by_accessible_label(&ui, "Minecraft Source")
            .any(|e| e.size().width > 0. && e.computed_opacity() > 0.9)
    );

    // Clicking Apply submits the proxy configuration without leaving the page.
    let saved_proxy = Rc::new(std::cell::RefCell::new(String::new()));
    let captured_proxy = saved_proxy.clone();
    ui.on_set_config(move |c| {
        *captured_proxy.borrow_mut() = c.dl.proxy.to_string();
    });
    cfg.dl.proxy = "http://127.0.0.1:7890".into();
    ui.set_config(cfg.clone());
    settle(&ui);
    let apply_btn = button(&ui, "Apply");
    assert!(apply_btn.absolute_position().x + apply_btn.size().width <= 600.);
    click(&ui, "Apply");
    assert_eq!(&*saved_proxy.borrow(), "http://127.0.0.1:7890");

    // Switching to Custom URLs programmatically discloses all source inputs.
    cfg.dl.game_source = "https://mirror.example.com".into();
    ui.set_config(cfg);
    settle(&ui);
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "Minecraft Source")
            .any(|e| e.size().width > 0. && e.computed_opacity() > 0.9)
    );
}

#[test]
fn settings_memory_recommendation_and_about_update_controls() {
    let ui = window();
    ui.on_validate_memory(|xms, xmx, allow_empty| {
        frontend::validate_memory_code(&xms, &xmx, allow_empty)
    });
    ui.set_system_memory_mb(16384);
    ui.set_recommended_xms("2G".into());
    ui.set_recommended_xmx("6G".into());
    let mut cfg = ui.get_config();
    cfg.mc.xms = "1G".into();
    cfg.mc.xmx = "2G".into();
    cfg.mc.width = 854;
    cfg.mc.height = 480;
    ui.set_config(cfg);

    click(&ui, "Settings");
    let mc_tab = ElementHandle::find_by_accessible_label(&ui, "Default Minecraft Settings")
        .find(|e| e.size().width > 0.)
        .expect("missing Default Minecraft Settings tab");
    mc_tab.mock_single_click(PointerEventButton::Left);
    settle(&ui);

    let apply_rec = button(&ui, "Apply Recommended");
    assert_eq!(apply_rec.accessible_enabled(), Some(true));
    assert!(apply_rec.size().width < 220.);
    click(&ui, "Apply Recommended");
    settle(&ui);
    assert_eq!(ui.get_config().mc.xms.as_str(), "2G");
    assert_eq!(ui.get_config().mc.xmx.as_str(), "6G");
    assert_eq!(
        button(&ui, "Apply Recommended").accessible_enabled(),
        Some(false)
    );

    let mut invalid = ui.get_config();
    invalid.mc.xmx = "bad".into();
    ui.set_config(invalid);
    settle(&ui);
    assert!(
        ElementHandle::find_by_accessible_label(
            &ui,
            "Invalid maximum memory format (use e.g. 2G or 4096M)."
        )
        .any(|e| e.computed_opacity() > 0.9)
    );

    let about_tab = ElementHandle::find_by_accessible_label(&ui, "About")
        .find(|e| e.size().width > 0.)
        .expect("missing About tab");
    about_tab.mock_single_click(PointerEventButton::Left);
    settle(&ui);

    assert_eq!(
        button(&ui, "Check for Updates").accessible_enabled(),
        Some(true)
    );
    assert!(
        !ElementHandle::find_by_accessible_label(&ui, "Open Release Page")
            .any(|e| e.size().width > 0. && e.computed_opacity() > 0.9)
    );

    let opened_url = Rc::new(std::cell::RefCell::new(String::new()));
    let captured_url = opened_url.clone();
    ui.on_open_resource_page(move |url| {
        *captured_url.borrow_mut() = url.to_string();
    });

    ui.set_update_status(3);
    ui.set_update_version("0.5.0".into());
    ui.set_update_url("https://example.com/release".into());
    settle(&ui);
    click(&ui, "Open Release Page");
    assert_eq!(&*opened_url.borrow(), "https://example.com/release");

    click(&ui, "Open");
    assert_eq!(&*opened_url.borrow(), "https://github.com/a2559fb/CEMCL");
}

#[test]
fn java_download_subpage_triggers_download() {
    let ui = window();
    let captured = Rc::new(std::cell::Cell::new((-1, -1)));
    let target = captured.clone();
    ui.on_download_java(move |provider, major| target.set((provider, major)));

    click(&ui, "Java");
    click(&ui, "Download Java");
    click(&ui, "Download");
    assert_eq!(captured.get(), (0, 21));
}

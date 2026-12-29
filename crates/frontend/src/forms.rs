//! 主窗口二级页的请求与回传。每次请求都带独立编号，返回、切换选项或重开后旧结果失效。
use crate::{
    JavaInfo, UICommand,
    game::{self, Fabric, Forge, MCConfig, MCDL, MCType, ModType},
    java, msg_box, ui,
};
use log::error;
use slint::ComponentHandle;
use tokio::sync::mpsc::UnboundedSender;

pub enum FormCommand {
    GetOfflineAccount,
    AddOfflineAccount(String, String),
    AddYggdrasilAccount(String, String, String),
    SelectYggdrasilProfile(u32),
    RequestLogin,
    FinishLogin,
    CheckJava(String),
    AddJava(String),
    GetVersions(Option<MCType>),
    GetLoaders(String, ModType),
    CreateInstance(String, String),
    DuplicateInstance(String, String),
    ListUpgrades(String),
    InstallUpgrade(String, u32),
    /// 版本名、是否编辑已安装的版本
    GetSettings(String, bool),
    AddGame(String, Option<ModType>, u32, Box<MCConfig>),
    EditGame(String, String, Box<MCConfig>),
    DelGame(String),
    DelVersion(String),
}

pub enum FormUpdate {
    OfflineAccount(String, String),
    LoginReady(String, String),
    YggdrasilProfiles(Vec<String>),
    JavaCheck(String, ui::JavaCheckResult, String),
    Versions(Vec<MCDL>),
    Fabric(Vec<Fabric>),
    Forge(Vec<Forge>),
    Loaders(Vec<String>),
    Settings(Box<MCConfig>, Vec<JavaInfo>),
    Saved,
    Failed,
}

fn loader(index: i32) -> Option<ModType> {
    match index {
        1 => Some(ModType::Forge),
        2 => Some(ModType::Fabric),
        3 => Some(ModType::Quilt),
        4 => Some(ModType::NeoForge),
        _ => None,
    }
}

pub(crate) fn bind(ui: &ui::AppWindow, tx: UnboundedSender<UICommand>) {
    let send = move |id, command| {
        if let Err(e) = tx.send(UICommand::Form(id, command)) {
            error!("{e}");
        }
    };
    use FormCommand::*;
    ui.on_get_offline({
        let send = send.clone();
        move |id| send(id, GetOfflineAccount)
    });
    ui.on_request_login({
        let send = send.clone();
        move |id| send(id, RequestLogin)
    });
    ui.on_finish_login({
        let send = send.clone();
        move |id| send(id, FinishLogin)
    });
    ui.on_add_offline({
        let send = send.clone();
        move |id, name, uuid| send(id, AddOfflineAccount(name.into(), uuid.into()))
    });
    ui.on_add_yggdrasil({
        let send = send.clone();
        move |id, server, user, pass| {
            send(
                id,
                AddYggdrasilAccount(server.into(), user.into(), pass.into()),
            )
        }
    });
    ui.on_select_ygg_profile({
        let send = send.clone();
        move |id, index| send(id, SelectYggdrasilProfile(index as u32))
    });
    ui.on_check_java({
        let send = send.clone();
        move |id, path| send(id, CheckJava(path.into()))
    });
    ui.on_add_java({
        let send = send.clone();
        move |id, path| send(id, AddJava(path.into()))
    });
    ui.on_load_versions({
        let send = send.clone();
        move |id, index| {
            let filter = match index {
                1 => Some(MCType::Release),
                2 => Some(MCType::Snapshot),
                3 => Some(MCType::OldAlpha),
                4 => Some(MCType::OldBeta),
                _ => None,
            };
            send(id, GetVersions(filter));
        }
    });
    ui.on_load_loaders({
        let send = send.clone();
        move |id, version, index| {
            if let Some(kind) = loader(index) {
                send(id, GetLoaders(version.into(), kind));
            }
        }
    });
    ui.on_create_instance({
        let send = send.clone();
        move |id, group, pattern| send(id, CreateInstance(group.into(), pattern.into()))
    });
    ui.on_duplicate_instance({
        let send = send.clone();
        move |id, source, pattern| send(id, DuplicateInstance(source.into(), pattern.into()))
    });
    ui.on_list_upgrades({
        let send = send.clone();
        move |id, group| send(id, ListUpgrades(group.into()))
    });
    ui.on_install_upgrade({
        let send = send.clone();
        move |id, group, index| send(id, InstallUpgrade(group.into(), index as u32))
    });
    ui.on_load_settings({
        let send = send.clone();
        move |id, version, editing| send(id, GetSettings(version.into(), editing))
    });
    ui.on_add_game({
        let send = send.clone();
        move |id, version, kind, index, config| {
            send(
                id,
                AddGame(
                    version.into(),
                    loader(kind),
                    index as u32,
                    Box::new(config.into()),
                ),
            );
        }
    });
    ui.on_edit_game({
        let send = send.clone();
        move |id, version, name, config| {
            send(
                id,
                EditGame(
                    version.into(),
                    name.trim().to_owned(),
                    Box::new(config.into()),
                ),
            )
        }
    });
    let weak = ui.as_weak();
    ui.on_del_game(move |version| {
        let weak = weak.clone();
        if let Err(e) = msg_box::ask_box(msg_box::AskID::DelGameConfirm, move || {
            if let Some(ui) = weak.upgrade() {
                ui.invoke_delete_confirmed(version.clone());
            }
        }) {
            error!("{e}");
        }
    });
    let weak = ui.as_weak();
    ui.on_del_version(move |token, group| {
        let weak = weak.clone();
        if let Err(e) = msg_box::ask_box(
            msg_box::AskID::DelVersionConfirm(group.to_string()),
            move || {
                if let Some(ui) = weak.upgrade() {
                    ui.invoke_version_delete_confirmed(token, group.clone());
                }
            },
        ) {
            error!("{e}");
        }
    });
    ui.on_confirm_delete_version({
        let send = send.clone();
        move |id, group| send(id, DelVersion(group.into()))
    });
    ui.on_confirm_delete(move |id, version| send(id, DelGame(version.into())));
}

pub fn apply(ui: &ui::AppWindow, id: i32, result: FormUpdate) {
    use FormUpdate::*;
    if id == 0 {
        return;
    }
    if ui.get_adding_account() && id == ui.get_account_request() {
        ui.set_account_request(0);
        match result {
            OfflineAccount(name, uuid) => {
                ui.set_offline_name(name.into());
                ui.set_offline_uuid(uuid.into());
            }
            LoginReady(code, url) => {
                ui.set_login_code(code.into());
                ui.set_login_url(url.into());
                ui.set_login_ready(true);
            }
            YggdrasilProfiles(profiles) => {
                let items: Vec<slint::SharedString> =
                    profiles.into_iter().map(Into::into).collect();
                ui.set_ygg_profiles(items.as_slice().into());
            }
            Saved => {
                ui.set_adding_account(false);
                ui.set_login_ready(false);
                ui.set_login_code("".into());
                ui.set_login_url("".into());
                ui.set_ygg_password("".into());
                ui.set_ygg_profiles(Default::default());
            }
            _ => {}
        }
    } else if ui.get_adding_java() && id == ui.get_java_request() {
        ui.set_java_request(0);
        match result {
            JavaCheck(path, result, version) if ui.get_java_path() == path.as_str() => {
                ui.set_check_result(result);
                ui.set_check_version(version.into());
            }
            Saved => ui.set_adding_java(false),
            _ => {}
        }
    } else if id == ui.get_game_request() {
        ui.set_game_request(0);
        match result {
            Versions(list) => ui.set_game_versions(game::ui_game_dl_list(&list)),
            Fabric(list) => ui.set_game_loaders(game::ui_fabric_list(&list)),
            Forge(list) => ui.set_game_loaders(game::ui_forge_list(&list)),
            Loaders(list) => ui.set_game_loaders(game::ui_mod_version_list(&list)),
            Settings(config, list) => {
                let items: Vec<slint::SharedString> = java::ui_java_combo_box_list(&list, ui)
                    .into_iter()
                    .map(Into::into)
                    .collect();
                ui.set_game_java_choices(items.as_slice().into());
                // 从配置页退回重选时保留草稿，只刷新 Java 兼容性。
                if !ui.get_game_ready() {
                    let mut config = *config;
                    if ui.get_game_step() == ui::GameStep::Edit && ui.get_custom_edit() {
                        config.separated = true;
                    }
                    ui.set_game_config(config.into());
                    ui.set_game_ready(true);
                }
            }
            Saved => {
                let group = ui.get_group_id();
                let return_to_group = matches!(
                    ui.get_game_step(),
                    ui::GameStep::Edit | ui::GameStep::Instances | ui::GameStep::SwitchLoader
                ) && ui.invoke_group_index(group) >= 0;
                ui.set_game_step(if return_to_group {
                    ui::GameStep::Instances
                } else {
                    ui::GameStep::List
                });
                ui.set_game_ready(false);
                ui.set_game_versions(Default::default());
                ui.set_game_loaders(Default::default());
                ui.set_game_java_choices(Default::default());
            }
            Failed if ui.get_game_step() == ui::GameStep::Edit && !ui.get_game_ready() => {
                ui.set_game_step(ui::GameStep::Instances);
            }
            _ => {}
        }
    }
}

//! AppWindow UI封装
use log::error;
use slint::{ComponentHandle, Model};
use std::sync::{Arc, Mutex};

use crate::game::{MCInfo, ui_combo_box_list, ui_game_list};
use crate::java::{self, JavaInfo};
use crate::settings::Config;
use crate::ui::{
    self, AddGameDialog, AddJavaDialog, EditGameDialog, ForgeDownloadDialog, LoginDialog,
    MsgBoxDialog,
};
use crate::{
    account::{self, Account},
    game::{self, Fabric, Forge, MCConfig, MCDL, MCType, ModType},
    home, msg_box,
};

// UI -> App
pub enum UICommand {
    /// User name and UUID
    AddOfflineAccount(String, String),
    AddGame(Option<MCType>, u32, Option<ModType>, u32, MCConfig),
    AddJava(String),
    CheckJava(String),
    DelAccount(u32),
    DelGame(u32),
    DelJava(u32),
    EditAccount(u32, Account),
    EditGame(u32, MCConfig),
    FinishLogin,
    GetAddGameDefault,
    GetAddGameJavaList(Option<MCType>, u32),
    /// Filter and MC version type combo index
    GetAddGameList(Option<MCType>, i32),
    /// Filter, MC version index, MC version type combo index, mod loader combo index
    GetAddModListFabric(Option<MCType>, u32, i32, i32),
    GetAddModListForge(Option<MCType>, u32, i32, i32),
    /// Filter, MC version index, MC version type combo index, mod loader type
    GetAddModList(Option<MCType>, u32, i32, i32, ModType),
    GetEditGameConfig(u32),
    GetEditGameVersion(u32),
    GetOfflineAccount,
    HideForgeDownloadDialog,
    CancelForgeDownload,
    PauseTaskSet(String),
    RequestLogin,
    ResumeTaskSet(String),
    CancelTaskSet(String),
    SearchResources(
        crate::resources::ResourceSource,
        crate::resources::ResourceKind,
        String,
        i32,
    ),
    /// Source, kind, project id, game index, allow automatic fallback
    GetResourceVersions(
        crate::resources::ResourceSource,
        crate::resources::ResourceKind,
        String,
        i32,
        bool,
    ),
    /// Source, kind, project id, version id, game index
    DownloadResource(
        crate::resources::ResourceSource,
        crate::resources::ResourceKind,
        String,
        String,
        i32,
    ),
    OpenResourcePage(String),
    SetConfig(Config),
    SetDefaultJava(i32),
    Start(u32, u32),
    SwitchAccount(u32),
    SwitchGame(u32),
}

// App -> UI
pub enum UIUpdate {
    SetAccountIndex(u32),
    SetAccountList(Vec<Account>),
    SetAddGameDefault(MCConfig),
    SetAddGameJavaList(Vec<JavaInfo>),
    /// List and MC version type combo index
    SetAddGameList(Vec<MCDL>, i32),
    /// List, MC version type combo index, MC version index, mod loader combo index
    SetAddModListFabric(Vec<Fabric>, i32, u32, i32),
    SetAddModListForge(Vec<Forge>, i32, u32, i32),
    /// Version list, MC version type combo index, MC version index, mod loader combo index
    SetAddModList(Vec<String>, i32, u32, i32),
    SetAuthors(String),
    SetConfig(Config),
    SetEditGameConfig(MCConfig),
    SetEditGameJavaList(Vec<JavaInfo>),
    SetEditGameVersion(String),
    SetHomePageProgress(f32, u32, u32),
    SetHomePageStatus(home::State),
    SetGameIndex(u32),
    SetGameList(Vec<MCInfo>),
    SetJavaIndex(i32),
    SetJavaList(Vec<JavaInfo>),
    SetJavaModel(Vec<JavaInfo>),
    SetJavaCheckResult(ui::JavaCheckResult, String),
    SetOfflineAccount(Account),
    SetTaskSetList(Vec<crate::downloader::TaskSetInfo>),
    /// Source, kind and the project list
    SetResourceList(
        crate::resources::ResourceSource,
        crate::resources::ResourceKind,
        Vec<crate::resources::ResourceProject>,
    ),
    /// Project id and its details; the UI drops responses for another project
    SetResourceDetails(String, crate::resources::ResourceDetails),
    /// Project id, selected instance and its versions; the UI drops responses for another project
    SetResourceVersions(String, i32, Vec<crate::resources::ResourceVersion>),
    /// Clear the Resources page loading indicators
    SetResourceIdle,
    SetVersion(String),
    /// Localized error category and its raw detail to display in the message box
    ShowMsgBox(msg_box::MsgID, String),
    /// Technical version id of the installer to install (e.g. `neoforge-21.1.2`)
    ShowForgeDownloadDialog(String),
    SetForgeDownloadProgress(f32),
    SetForgeDownloadInstalling(bool),
    QuitForgeDownloadDialog,
    Quit,
    QuitAddGameDialog,
    QuitAddJavaDialog,
    QuitEditGameDialog,
    QuitLoginDialog,
}

#[derive(Debug)]
pub enum AppWindowError {
    SlintPlatformError(slint::PlatformError),
    UpgradeWeakPtrError,
}

impl From<slint::PlatformError> for AppWindowError {
    fn from(err: slint::PlatformError) -> Self {
        AppWindowError::SlintPlatformError(err)
    }
}

impl std::fmt::Display for AppWindowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppWindowError::SlintPlatformError(e) => write!(f, "{e}"),
            AppWindowError::UpgradeWeakPtrError => write!(f, "Failed to upgrade a weak pointer."),
        }
    }
}

fn get<T>(value: Arc<Mutex<Option<slint::Weak<T>>>>) -> Result<slint::Weak<T>, AppWindowError>
where
    T: slint::StrongHandle,
{
    match value.lock() {
        Ok(v) => {
            if let Some(w) = &*v {
                Ok(w.clone())
            } else {
                Err(AppWindowError::UpgradeWeakPtrError)
            }
        }
        Err(e) => {
            error!("{e}");
            Err(AppWindowError::UpgradeWeakPtrError)
        }
    }
}

pub struct AppWindow {
    ui: crate::ui::AppWindow,
    update_sender: tokio::sync::mpsc::UnboundedSender<UIUpdate>,
    cmd_receiver: Option<tokio::sync::mpsc::UnboundedReceiver<UICommand>>,
    // dialogs
    add_game_dialog: Arc<Mutex<Option<slint::Weak<AddGameDialog>>>>,
    add_java_dialog: Arc<Mutex<Option<slint::Weak<AddJavaDialog>>>>,
    edit_game_dialog: Arc<Mutex<Option<slint::Weak<EditGameDialog>>>>,
    forge_download_dialog: Arc<Mutex<Option<slint::Weak<ForgeDownloadDialog>>>>,
    login_dialog: Arc<Mutex<Option<slint::Weak<LoginDialog>>>>,
    msg_box_dialog: Arc<Mutex<Option<slint::Weak<MsgBoxDialog>>>>,
}

impl AppWindow {
    pub fn new() -> Result<Self, AppWindowError> {
        let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let (update_tx, mut update_rx) = tokio::sync::mpsc::unbounded_channel();
        let ui = ui::AppWindow::new()?;
        let add_game_dialog = Arc::new(Mutex::new(None));
        let add_java_dialog = Arc::new(Mutex::new(None));
        let edit_game_dialog = Arc::new(Mutex::new(None));
        let forge_download_dialog = Arc::new(Mutex::new(None));
        let login_dialog = Arc::new(Mutex::new(None));
        let msg_box_dialog = Arc::new(Mutex::new(None));

        let ui_weak = ui.as_weak();

        let tx = cmd_tx.clone();
        ui.on_del_acc(move |index| {
            let tx = tx.clone();
            if let Err(e) = msg_box::ask_box(msg_box::AskID::DelAccConfirm, move || {
                if let Err(e) = tx.send(UICommand::DelAccount(index as u32)) {
                    error!("{e}");
                }
            }) {
                error!("{e}")
            }
        });

        let tx = cmd_tx.clone();
        ui.on_del_game(move |index| {
            let tx = tx.clone();
            if let Err(e) = msg_box::ask_box(msg_box::AskID::DelGameConfirm, move || {
                if let Err(e) = tx.send(UICommand::DelGame(index as u32)) {
                    error!("{e}");
                }
            }) {
                error!("{e}")
            }
        });

        let tx = cmd_tx.clone();
        ui.on_del_java(move |index| {
            if let Err(e) = tx.send(UICommand::DelJava(index as u32)) {
                error!("{e}")
            }
        });

        let tx = cmd_tx.clone();
        ui.on_edit_acc(move |index, account| {
            if let Err(e) = tx.send(UICommand::EditAccount(index as u32, account.into())) {
                error!("{e}")
            }
        });

        let tx = cmd_tx.clone();
        let dialog = add_game_dialog.clone();
        ui.on_open_add_game_dialog(move || match dialog.lock() {
            Ok(mut dialog) => {
                let tx = tx.clone();
                match game::add_game_dialog(tx) {
                    Ok(w) => {
                        *dialog = Some(w);
                    }
                    Err(e) => {
                        error!("{e}");
                    }
                }
            }
            Err(e) => {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        let dialog = add_java_dialog.clone();
        ui.on_open_add_java_dialog(move || match dialog.lock() {
            Ok(mut dialog) => {
                let tx = tx.clone();
                match java::add_java_dialog(tx) {
                    Ok(w) => {
                        *dialog = Some(w);
                    }
                    Err(e) => {
                        error!("{e}");
                    }
                }
            }
            Err(e) => {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        let dialog = edit_game_dialog.clone();
        ui.on_open_edit_game_dialog(move |index| match dialog.lock() {
            Ok(mut dialog) => {
                let tx = tx.clone();
                match game::edit_game_dialog(tx, index as u32) {
                    Ok(w) => {
                        *dialog = Some(w);
                    }
                    Err(e) => {
                        error!("{e}");
                    }
                }
            }
            Err(e) => {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_open_edit_java_dialog(move |index| {
            // TODO: implement edit java dialog
        });

        let tx = cmd_tx.clone();
        let dialog = login_dialog.clone();
        ui.on_open_login_dialog(move || match dialog.lock() {
            Ok(mut dialog) => {
                let tx = tx.clone();
                match account::login_dialog(tx) {
                    Ok(w) => {
                        *dialog = Some(w);
                    }
                    Err(e) => {
                        error!("{e}");
                    }
                }
            }
            Err(e) => {
                error!("{e}");
            }
        });

        let ui_weak_clone = ui_weak.clone();
        ui.on_drag_window(move || {
            if let Some(ui) = ui_weak_clone.upgrade() {
                ui::drag_window(&ui);
            }
        });

        let tx = cmd_tx.clone();
        ui.on_set_config(move |config| {
            if let Err(e) = tx.send(UICommand::SetConfig(config.into())) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_java_selected(move |index| {
            if let Err(e) = tx.send(UICommand::SetDefaultJava(index)) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_start(move |acc_index, ver_index| {
            if let Err(e) = tx.send(UICommand::Start(acc_index as u32, ver_index as u32)) {
                error!("{e}")
            }
        });

        let tx = cmd_tx.clone();
        ui.on_switch_acc(move |index| {
            if let Err(e) = tx.send(UICommand::SwitchAccount(index as u32)) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_switch_ver(move |index| {
            if let Err(e) = tx.send(UICommand::SwitchGame(index as u32)) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_pause_taskset(move |id| {
            if let Err(e) = tx.send(UICommand::PauseTaskSet(id.into())) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_resume_taskset(move |id| {
            if let Err(e) = tx.send(UICommand::ResumeTaskSet(id.into())) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_cancel_taskset(move |id| {
            if let Err(e) = tx.send(UICommand::CancelTaskSet(id.into())) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_search_resource(move |source, kind, query, instance| {
            let (Some(source), Some(kind)) = (
                crate::resources::ResourceSource::from_index(source),
                crate::resources::ResourceKind::from_index(kind),
            ) else {
                error!("Invalid resource source or kind");
                return;
            };
            if let Err(e) = tx.send(UICommand::SearchResources(
                source,
                kind,
                query.into(),
                instance,
            )) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_select_resource_project(move |source, kind, project, instance, automatic| {
            let (Some(source), Some(kind)) = (
                crate::resources::ResourceSource::from_index(source),
                crate::resources::ResourceKind::from_index(kind),
            ) else {
                error!("Invalid resource source or kind");
                return;
            };
            if let Err(e) = tx.send(UICommand::GetResourceVersions(
                source,
                kind,
                project.into(),
                instance,
                automatic,
            )) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_open_resource_page(move |url| {
            if let Err(e) = tx.send(UICommand::OpenResourcePage(url.into())) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_download_resource(move |source, kind, project, version, instance| {
            let (Some(source), Some(kind)) = (
                crate::resources::ResourceSource::from_index(source),
                crate::resources::ResourceKind::from_index(kind),
            ) else {
                error!("Invalid resource source or kind");
                return;
            };
            if let Err(e) = tx.send(UICommand::DownloadResource(
                source,
                kind,
                project.into(),
                version.into(),
                instance,
            )) {
                error!("{e}");
            }
        });

        let ui_weak_clone = ui_weak.clone();
        let add_game_dialog_clone = add_game_dialog.clone();
        let add_java_dialog_clone = add_java_dialog.clone();
        let edit_game_dialog_clone = edit_game_dialog.clone();
        let forge_download_dialog_clone = forge_download_dialog.clone();
        let login_dialog_clone = login_dialog.clone();
        let msg_box_dialog_clone = msg_box_dialog.clone();
        let cmd_tx_clone = cmd_tx.clone();
        tokio::spawn(async move {
            while let Some(update) = update_rx.recv().await {
                AppWindow::handle(
                    update,
                    ui_weak_clone.clone(),
                    add_game_dialog_clone.clone(),
                    add_java_dialog_clone.clone(),
                    edit_game_dialog_clone.clone(),
                    forge_download_dialog_clone.clone(),
                    login_dialog_clone.clone(),
                    msg_box_dialog_clone.clone(),
                    cmd_tx_clone.clone(),
                )
                .await;
            }
        });

        Ok(Self {
            ui,
            update_sender: update_tx,
            cmd_receiver: Some(cmd_rx),
            add_game_dialog,
            add_java_dialog,
            edit_game_dialog,
            forge_download_dialog,
            login_dialog,
            msg_box_dialog,
        })
    }

    async fn handle(
        update: UIUpdate,
        ui_weak: slint::Weak<ui::AppWindow>,
        add_game_dialog: Arc<Mutex<Option<slint::Weak<AddGameDialog>>>>,
        add_java_dialog: Arc<Mutex<Option<slint::Weak<AddJavaDialog>>>>,
        edit_game_dialog: Arc<Mutex<Option<slint::Weak<EditGameDialog>>>>,
        forge_download_dialog: Arc<Mutex<Option<slint::Weak<ForgeDownloadDialog>>>>,
        login_dialog: Arc<Mutex<Option<slint::Weak<LoginDialog>>>>,
        msg_box_dialog: Arc<Mutex<Option<slint::Weak<MsgBoxDialog>>>>,
        cmd_sender: tokio::sync::mpsc::UnboundedSender<UICommand>,
    ) {
        match update {
            UIUpdate::SetAccountIndex(index) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_acc_index(index as i32);
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetAccountList(list) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    let icon_size = account::ui_avatar_size(
                        ui.get_account_icon_size(),
                        ui.window().scale_factor(),
                    );
                    ui.set_acc_list(account::ui_acc_list(&list, icon_size));
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetAddGameDefault(config) => match get(add_game_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(|dialog| {
                        dialog.set_game_config(config.into());
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::SetAddGameJavaList(list) => match get(add_game_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        let Some(ui) = ui_weak.upgrade() else {
                            return;
                        };
                        let items: Vec<slint::SharedString> =
                            java::ui_java_combo_box_list(&list, &ui)
                                .iter()
                                .map(|s| s.as_str().into())
                                .collect();
                        dialog.set_java_combo_model(slint::ModelRc::from(std::rc::Rc::new(
                            slint::VecModel::from(items),
                        )));
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::SetAddGameList(list, combo_index) => match get(add_game_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        // Ignore responses for a version type the user already switched away from.
                        if dialog.get_game_type() != combo_index {
                            return;
                        }
                        dialog.set_game_list(game::ui_game_dl_list(&list));
                        dialog.set_game_loading(false);
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::SetAddModListFabric(list, mc_combo, mc_index, mod_combo) => {
                match get(add_game_dialog) {
                    Ok(w) => {
                        if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                            // Ignore responses for a selection the user already switched away from.
                            if dialog.get_game_type() != mc_combo
                                || dialog.get_game_index() != mc_index as i32
                                || dialog.get_mod_type() != mod_combo
                            {
                                return;
                            }
                            dialog.set_mod_list(game::ui_fabric_list(&list));
                            dialog.set_mod_loading(false);
                        }) {
                            error!("{e}");
                        }
                    }
                    Err(e) => {
                        error!("{e}");
                    }
                }
            }
            UIUpdate::SetAddModListForge(list, mc_combo, mc_index, mod_combo) => {
                match get(add_game_dialog) {
                    Ok(w) => {
                        if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                            // Ignore responses for a selection the user already switched away from.
                            if dialog.get_game_type() != mc_combo
                                || dialog.get_game_index() != mc_index as i32
                                || dialog.get_mod_type() != mod_combo
                            {
                                return;
                            }
                            dialog.set_mod_list(game::ui_forge_list(&list));
                            dialog.set_mod_loading(false);
                        }) {
                            error!("{e}");
                        }
                    }
                    Err(e) => {
                        error!("{e}");
                    }
                }
            }
            UIUpdate::SetAddModList(list, mc_combo, mc_index, mod_combo) => {
                match get(add_game_dialog) {
                    Ok(w) => {
                        if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                            // Ignore responses for a selection the user already switched away from.
                            if dialog.get_game_type() != mc_combo
                                || dialog.get_game_index() != mc_index as i32
                                || dialog.get_mod_type() != mod_combo
                            {
                                return;
                            }
                            dialog.set_mod_list(game::ui_mod_version_list(&list));
                            dialog.set_mod_loading(false);
                        }) {
                            error!("{e}");
                        }
                    }
                    Err(e) => {
                        error!("{e}");
                    }
                }
            }
            UIUpdate::SetAuthors(authors) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_authors(authors.into());
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetConfig(config) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_config(config.into());
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetEditGameConfig(config) => match get(edit_game_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        dialog.set_game_config(config.into());
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::SetEditGameJavaList(list) => match get(edit_game_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        let Some(ui) = ui_weak.upgrade() else {
                            return;
                        };
                        let items: Vec<slint::SharedString> =
                            java::ui_java_combo_box_list(&list, &ui)
                                .iter()
                                .map(|s| s.as_str().into())
                                .collect();
                        dialog.set_java_combo_model(slint::ModelRc::from(std::rc::Rc::new(
                            slint::VecModel::from(items),
                        )));
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::SetEditGameVersion(version) => match get(edit_game_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        dialog.set_version(version.into());
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::SetHomePageProgress(progress, current, total) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_progress(progress);
                    ui.set_progress_current(current as i32);
                    ui.set_progress_total(total as i32);
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetHomePageStatus(state) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_state(state.into());
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetGameIndex(index) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_game_index(index as i32);
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetGameList(list) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_game_model(ui_game_list(&list));
                    let filters: Vec<_> = std::iter::once(ui.get_all_versions())
                        .chain(list.iter().map(|game| game.version.clone().into()))
                        .collect();
                    // Instance indices are only valid while the list order stays the same.
                    if ui
                        .get_combo_box_model()
                        .iter()
                        .ne(filters.iter().skip(1).cloned())
                    {
                        ui.set_resource_filter(0);
                        ui.set_resource_instance(-1);
                        ui.set_resource_selected_project(-1);
                        ui.set_resource_project_id("".into());
                        ui.set_resource_results(Default::default());
                        ui.set_resource_loading_versions(false);
                    }
                    ui.set_resource_filters(filters.as_slice().into());
                    ui.set_combo_box_model(ui_combo_box_list(&list));
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetJavaList(list) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_java_model(java::ui_java_list(&list));
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetJavaModel(list) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    let items: Vec<slint::SharedString> = java::ui_java_combo_box_list(&list, &ui)
                        .iter()
                        .map(|s| s.as_str().into())
                        .collect();
                    ui.set_java_combo_model(slint::ModelRc::from(std::rc::Rc::new(
                        slint::VecModel::from(items),
                    )));
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetJavaIndex(index) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_java_index(index);
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetJavaCheckResult(result, version) => match get(add_java_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        dialog.set_check_result(result);
                        dialog.set_check_version(version.into());
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::SetOfflineAccount(account) => match get(login_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        dialog.set_user_name(account.user_name.into());
                        dialog.set_uuid(account.uuid.into());
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::SetTaskSetList(list) => {
                let unfinished: Vec<crate::downloader::TaskSetInfo> = list
                    .iter()
                    .filter(|info| {
                        info.status != crate::downloader::TaskSetStatus::Completed
                            && info.status != crate::downloader::TaskSetStatus::Failed
                            && info.status != crate::downloader::TaskSetStatus::Cancelled
                    })
                    .cloned()
                    .collect();
                let finished: Vec<crate::downloader::TaskSetInfo> = list
                    .iter()
                    .filter(|info| {
                        info.status == crate::downloader::TaskSetStatus::Completed
                            || info.status == crate::downloader::TaskSetStatus::Failed
                            || info.status == crate::downloader::TaskSetStatus::Cancelled
                    })
                    .cloned()
                    .collect();
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_unfinished_list(crate::downloader::ui_task_set_list(&unfinished));
                    ui.set_finished_list(crate::downloader::ui_task_set_list(&finished));
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetResourceList(source, kind, list) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    // Ignore responses for a source/kind the user already switched away from
                    if ui.get_resource_source() != source.index()
                        || ui.get_resource_kind() != kind.index()
                    {
                        return;
                    }
                    ui.set_resource_results(crate::resources::ui_resource_project_list(&list));
                    ui.set_resource_details(Default::default());
                    ui.set_resource_searching(false);
                    ui.set_resource_selected_project(-1);
                    ui.set_resource_selected_version(-1);
                    ui.set_resource_project_id("".into());
                    ui.set_resource_versions(Default::default());
                    ui.set_resource_version_model(Default::default());
                    ui.set_resource_version_ids(Default::default());
                    ui.set_resource_loading_versions(false);
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetResourceDetails(project, details) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    if ui.get_resource_project_id() != project.as_str() {
                        return;
                    }
                    ui.set_resource_details(crate::resources::ui_resource_details(&details));
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetResourceVersions(project, instance, list) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    if ui.get_resource_project_id() != project.as_str() {
                        return;
                    }
                    ui.set_resource_instance(instance);
                    ui.set_resource_versions(crate::resources::ui_resource_version_list(&list));
                    ui.set_resource_version_model(crate::resources::ui_resource_version_model(
                        &list,
                    ));
                    ui.set_resource_version_ids(crate::resources::ui_resource_version_ids(&list));
                    ui.set_resource_loading_versions(false);
                    ui.set_resource_selected_version(if list.is_empty() { -1 } else { 0 });
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetResourceIdle => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_resource_searching(false);
                    ui.set_resource_loading_versions(false);
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetVersion(version) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_version(version.into());
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::ShowMsgBox(msgid, detail) => {
                let dialog = msg_box_dialog.clone();
                if let Err(e) = slint::invoke_from_event_loop(move || {
                    let mut dialog = match dialog.lock() {
                        Ok(d) => d,
                        Err(e) => {
                            error!("{e}");
                            return;
                        }
                    };
                    // Reuse the existing window instead of stacking message boxes
                    if let Some(ui) = dialog.as_ref().and_then(|w| w.upgrade()) {
                        msg_box::set_msg(&ui, msgid, detail);
                        if let Err(e) = ui.show() {
                            error!("{e}");
                        }
                        return;
                    }
                    match msg_box::msg_box(msgid, detail) {
                        Ok(w) => *dialog = Some(w),
                        Err(e) => error!("{e}"),
                    }
                }) {
                    error!("{e}");
                }
            }
            UIUpdate::ShowForgeDownloadDialog(message) => {
                let dialog = forge_download_dialog.clone();
                let cmd_sender = cmd_sender.clone();
                if let Err(e) = slint::invoke_from_event_loop(move || {
                    match game::forge_download_dialog(cmd_sender) {
                        Ok(w) => match dialog.lock() {
                            Ok(mut d) => {
                                if let Some(dialog) = w.upgrade() {
                                    dialog.set_message(message.into());
                                }
                                *d = Some(w);
                            }
                            Err(e) => {
                                error!("{e}");
                            }
                        },
                        Err(e) => {
                            error!("{e}");
                        }
                    }
                }) {
                    error!("{e}");
                }
            }
            UIUpdate::SetForgeDownloadProgress(progress) => match get(forge_download_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        dialog.set_progress(progress);
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::SetForgeDownloadInstalling(installing) => match get(forge_download_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        dialog.set_installing(installing);
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::QuitForgeDownloadDialog => match get(forge_download_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        dialog.hide().unwrap();
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::Quit => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(|ui| {
                    ui.hide().unwrap();
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::QuitAddGameDialog => match get(add_game_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        dialog.hide().unwrap();
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::QuitAddJavaDialog => match get(add_java_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        dialog.hide().unwrap();
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::QuitEditGameDialog => match get(edit_game_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        dialog.hide().unwrap();
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
            UIUpdate::QuitLoginDialog => match get(login_dialog) {
                Ok(w) => {
                    if let Err(e) = w.upgrade_in_event_loop(move |dialog| {
                        dialog.hide().unwrap();
                    }) {
                        error!("{e}");
                    }
                }
                Err(e) => {
                    error!("{e}");
                }
            },
        }
    }

    pub fn get_update_sender(&self) -> tokio::sync::mpsc::UnboundedSender<UIUpdate> {
        self.update_sender.clone()
    }

    pub fn take_cmd_receiver(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<UICommand>> {
        self.cmd_receiver.take()
    }

    pub fn run(&self) -> Result<(), slint::PlatformError> {
        self.ui.run()
    }
}

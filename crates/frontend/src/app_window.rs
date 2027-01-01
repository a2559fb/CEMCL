//! AppWindow UI封装
use log::error;
use slint::{ComponentHandle, Model};
use std::sync::{Arc, Mutex};

use crate::game::{MCInfo, ui_combo_box_list, ui_game_list};
use crate::java::{self, JavaInfo};
use crate::settings::Config;
use crate::ui::{self, ForgeDownloadDialog, MsgBoxDialog};
use crate::{
    account::{self, Account},
    forms::{self, FormCommand, FormUpdate},
    game, home, msg_box,
};

// UI -> App
pub enum UICommand {
    Form(i32, FormCommand),
    Instance(String, game::InstanceAction),
    CancelLogin,
    ClearGameCache,
    DelAccount(u32),
    DelJava(u32),
    EditAccount(u32, Box<Account>),
    HideForgeDownloadDialog,
    CancelForgeDownload,
    PauseTaskSet(String),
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
    /// Source, kind, project id, version id, stable instance ID
    DownloadResource(
        crate::resources::ResourceSource,
        crate::resources::ResourceKind,
        String,
        String,
        String,
    ),
    OpenResourcePage(String),
    Browse(crate::settings::BrowseTarget),
    CheckUpdate,
    DownloadJava(crate::java::JavaProvider, u32),
    ExportGameLogs(String),
    SetConfig(Box<Config>),
    SetDefaultJava(i32),
    Start(u32, String),
    StopGame,
    SwitchAccount(u32),
    SwitchGame(String),
}

// App -> UI
pub enum UIUpdate {
    SetAccountIndex(u32),
    SetAccountList(Vec<Account>),
    /// 单个账号头像更新完成（按 uuid 就地刷新，避免重建全部账号与位图）
    SetAccountAvatar(String, account::Avatar),
    /// 后台自动轮询微软登录完成后关闭添加账号表单
    AccountLoginFinished,
    Form(i32, FormUpdate),
    SetAuthors(String),
    SetConfig(Box<Config>),
    SetMemoryInfo {
        total_mb: u32,
        rec_xms: String,
        rec_xmx: String,
    },
    SetUpdateStatus(crate::settings::UpdateStatus),
    BrowseResult(crate::settings::BrowseTarget, String),
    ClearGameLog(String),
    AppendGameLog(Vec<(String, bool)>),
    JavaDownloadProgress(bool, f32, String),
    PromptDownloadJava(u32),
    SetHomePageProgress(f32, u32, u32),
    SetHomePageStatus(home::State),
    SetGameIndex(u32),
    SetGameList(Vec<MCInfo>),
    Instance(String, game::ContentKind, Vec<(String, bool)>),
    InstanceFailed(String),
    SetJavaIndex(i32),
    SetJavaList(Vec<JavaInfo>),
    SetJavaModel(Vec<JavaInfo>),
    SetTaskSetList(Vec<crate::downloader::TaskSetInfo>),
    /// Source, kind and the project list
    SetResourceList(
        crate::resources::ResourceSource,
        crate::resources::ResourceKind,
        Vec<crate::resources::ResourceProject>,
    ),
    /// Project id and its details; the UI drops responses for another project
    SetResourceDetails(String, Box<crate::resources::ResourceDetails>),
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
}

#[derive(Debug, thiserror::Error)]
pub enum AppWindowError {
    #[error("Failed to initialize the UI: {0}")]
    SlintPlatformError(#[from] slint::PlatformError),
    #[error("The UI component is no longer available")]
    UpgradeWeakPtrError,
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

// The installation list can be re-sorted before the runtime receives a command.
fn i_instance_id(ui: &slint::Weak<ui::AppWindow>, index: i32) -> Option<String> {
    let model = ui.upgrade()?.get_game_model();
    Some(
        model
            .row_data(usize::try_from(index).ok()?)?
            .row_data(0)?
            .text
            .into(),
    )
}

fn refresh_game_log_dialog(dialog: &ui::GameLogDialog, buf: &crate::game_log::GameLogBuffer) {
    let query = dialog.get_query();
    let level = dialog.get_level_filter();
    let entries = buf.filtered(&query, level);
    let rows: Vec<ui::GameLogRow> = entries
        .into_iter()
        .map(|entry| ui::GameLogRow {
            text: entry.text.into(),
            level: entry.level.as_code(),
        })
        .collect();
    dialog.set_version_name(buf.version().into());
    dialog.set_shown_count(rows.len() as i32);
    dialog.set_total_count(buf.len() as i32);
    dialog.set_rows(slint::ModelRc::from(std::rc::Rc::new(
        slint::VecModel::from(rows),
    )));
}

pub struct AppWindow {
    ui: crate::ui::AppWindow,
    update_sender: tokio::sync::mpsc::UnboundedSender<UIUpdate>,
    cmd_receiver: Option<tokio::sync::mpsc::UnboundedReceiver<UICommand>>,
}

impl AppWindow {
    pub fn new() -> Result<Self, AppWindowError> {
        let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let (update_tx, mut update_rx) = tokio::sync::mpsc::unbounded_channel();
        let ui = ui::AppWindow::new()?;
        // 主窗口关闭时一起退出，避免独立日志窗口或消息框留住事件循环。
        ui.window().on_close_requested(|| {
            if let Err(e) = slint::quit_event_loop() {
                error!("{e}");
            }
            slint::CloseRequestResponse::HideWindow
        });
        game::bind_instances(&ui, cmd_tx.clone());
        let forge_download_dialog = Arc::new(Mutex::new(None));
        let msg_box_dialog = Arc::new(Mutex::new(None));
        let game_log_buffer = Arc::new(Mutex::new(crate::game_log::GameLogBuffer::new()));
        let game_log_dialog: Arc<Mutex<Option<slint::Weak<ui::GameLogDialog>>>> =
            Arc::new(Mutex::new(None));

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
        ui.on_del_java(move |index| {
            if let Err(e) = tx.send(UICommand::DelJava(index as u32)) {
                error!("{e}")
            }
        });

        let tx = cmd_tx.clone();
        ui.on_edit_acc(move |index, account| {
            if let Err(e) = tx.send(UICommand::EditAccount(
                index as u32,
                Box::new(account.into()),
            )) {
                error!("{e}")
            }
        });

        let tx = cmd_tx.clone();
        ui.on_clear_game_cache(move || {
            if let Err(e) = tx.send(UICommand::ClearGameCache) {
                error!("{e}")
            }
        });

        forms::bind(&ui, cmd_tx.clone());

        let ui_weak_clone = ui_weak.clone();
        ui.on_drag_window(move || {
            if let Some(ui) = ui_weak_clone.upgrade() {
                ui::drag_window(&ui);
            }
        });

        let tx = cmd_tx.clone();
        ui.on_set_config(move |config| {
            if let Err(e) = tx.send(UICommand::SetConfig(Box::new(config.into()))) {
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
        ui.on_cancel_login(move || {
            if let Err(e) = tx.send(UICommand::CancelLogin) {
                error!("{e}")
            }
        });

        let tx = cmd_tx.clone();
        let weak = ui.as_weak();
        ui.on_start(move |acc_index, ver_index| {
            let Some(id) = i_instance_id(&weak, ver_index) else {
                return;
            };
            if let Err(e) = tx.send(UICommand::Start(acc_index as u32, id)) {
                error!("{e}")
            }
        });

        let tx = cmd_tx.clone();
        ui.on_stop_game(move || {
            if let Err(e) = tx.send(UICommand::StopGame) {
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
        let weak = ui.as_weak();
        ui.on_switch_ver(move |index| {
            let Some(id) = i_instance_id(&weak, index) else {
                return;
            };
            if let Err(e) = tx.send(UICommand::SwitchGame(id)) {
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

        ui.on_validate_memory(|xms, xmx, allow_empty| {
            crate::settings::validate_memory_code(&xms, &xmx, allow_empty)
        });

        let tx = cmd_tx.clone();
        ui.on_browse_game_path(move || {
            if let Err(e) = tx.send(UICommand::Browse(crate::settings::BrowseTarget::GamePath)) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_browse_java(move || {
            if let Err(e) = tx.send(UICommand::Browse(crate::settings::BrowseTarget::JavaHome)) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_check_update(move || {
            if let Err(e) = tx.send(UICommand::CheckUpdate) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_download_java(move |provider, major| {
            if let Err(e) = tx.send(UICommand::DownloadJava(
                crate::java::JavaProvider::from_index(provider),
                major as u32,
            )) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_browse_icon(move |id| {
            if let Err(e) = tx.send(UICommand::Browse(
                crate::settings::BrowseTarget::InstanceIcon(id.into()),
            )) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_import_modpack(move || {
            if let Err(e) = tx.send(UICommand::Browse(
                crate::settings::BrowseTarget::ImportModpack,
            )) {
                error!("{e}");
            }
        });

        let tx = cmd_tx.clone();
        ui.on_open_folder(move |id, folder| {
            if let Err(e) = tx.send(UICommand::Instance(
                id.into(),
                game::InstanceAction::OpenFolder(game::InstanceFolder::from_index(folder)),
            )) {
                error!("{e}");
            }
        });

        let icon_cache: std::rc::Rc<
            std::cell::RefCell<std::collections::HashMap<String, slint::Image>>,
        > = Default::default();
        ui.on_load_icon(move |path| {
            let key = path.as_str();
            if key.is_empty() {
                return slint::Image::default();
            }
            if let Some(img) = icon_cache.borrow().get(key) {
                return img.clone();
            }
            let img = slint::Image::load_from_path(std::path::Path::new(key)).unwrap_or_default();
            if icon_cache.borrow().len() >= 128 {
                icon_cache.borrow_mut().clear();
            }
            icon_cache.borrow_mut().insert(key.to_string(), img.clone());
            img
        });

        {
            let log_buffer = game_log_buffer.clone();
            let log_dialog = game_log_dialog.clone();
            let tx = cmd_tx.clone();
            let main_weak = ui.as_weak();
            ui.on_open_game_logs(move || {
                let Ok(mut slot) = log_dialog.lock() else {
                    return;
                };
                if let Some(dialog) = slot.as_ref().and_then(|w| w.upgrade()) {
                    if let Ok(buf) = log_buffer.lock() {
                        refresh_game_log_dialog(&dialog, &buf);
                    }
                    if let Err(e) = dialog.show() {
                        error!("{e}");
                    }
                    return;
                }
                let dialog = match ui::GameLogDialog::new() {
                    Ok(d) => d,
                    Err(e) => {
                        error!("{e}");
                        return;
                    }
                };
                if let Ok(buf) = log_buffer.lock() {
                    refresh_game_log_dialog(&dialog, &buf);
                }
                {
                    let dialog_weak = dialog.as_weak();
                    let buf = log_buffer.clone();
                    dialog.on_filter_changed(move |_query, _level| {
                        if let Some(d) = dialog_weak.upgrade()
                            && let Ok(guard) = buf.lock()
                        {
                            refresh_game_log_dialog(&d, &guard);
                        }
                    });
                }
                {
                    let dialog_weak = dialog.as_weak();
                    let buf = log_buffer.clone();
                    let main_weak = main_weak.clone();
                    dialog.on_clear_clicked(move || {
                        if let Ok(mut guard) = buf.lock() {
                            guard.clear();
                            if let Some(d) = dialog_weak.upgrade() {
                                refresh_game_log_dialog(&d, &guard);
                            }
                        }
                        if let Some(main) = main_weak.upgrade() {
                            main.set_has_game_logs(false);
                        }
                    });
                }
                {
                    let dialog_weak = dialog.as_weak();
                    let buf = log_buffer.clone();
                    let tx = tx.clone();
                    dialog.on_export_clicked(move || {
                        let (query, level) = dialog_weak
                            .upgrade()
                            .map(|d| (d.get_query().to_string(), d.get_level_filter()))
                            .unwrap_or_default();
                        let text = buf
                            .lock()
                            .map(|guard| guard.export_text(&query, level))
                            .unwrap_or_default();
                        if let Err(e) = tx.send(UICommand::ExportGameLogs(text)) {
                            error!("{e}");
                        }
                    });
                }
                {
                    let dialog_weak = dialog.as_weak();
                    dialog.on_drag_window(move || {
                        if let Some(d) = dialog_weak.upgrade() {
                            ui::drag_window(&d);
                        }
                    });
                }
                if let Err(e) = dialog.show() {
                    error!("{e}");
                    return;
                }
                *slot = Some(dialog.as_weak());
            });
        }

        let tx = cmd_tx.clone();
        let weak = ui.as_weak();
        ui.on_download_resource(move |source, kind, project, version, instance| {
            let (Some(source), Some(kind)) = (
                crate::resources::ResourceSource::from_index(source),
                crate::resources::ResourceKind::from_index(kind),
            ) else {
                error!("Invalid resource source or kind");
                return;
            };
            let instance = if kind == crate::resources::ResourceKind::Modpack {
                String::new()
            } else {
                let Some(id) = i_instance_id(&weak, instance) else {
                    return;
                };
                id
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

        tokio::spawn(async move {
            let mut last_finished: Vec<crate::downloader::TaskSetInfo> = Vec::new();
            while let Some(update) = update_rx.recv().await {
                AppWindow::handle(
                    update,
                    ui_weak.clone(),
                    forge_download_dialog.clone(),
                    msg_box_dialog.clone(),
                    game_log_buffer.clone(),
                    game_log_dialog.clone(),
                    cmd_tx.clone(),
                    &mut last_finished,
                )
                .await;
            }
        });

        Ok(Self {
            ui,
            update_sender: update_tx,
            cmd_receiver: Some(cmd_rx),
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle(
        update: UIUpdate,
        ui_weak: slint::Weak<ui::AppWindow>,
        forge_download_dialog: Arc<Mutex<Option<slint::Weak<ForgeDownloadDialog>>>>,
        msg_box_dialog: Arc<Mutex<Option<slint::Weak<MsgBoxDialog>>>>,
        game_log_buffer: Arc<Mutex<crate::game_log::GameLogBuffer>>,
        game_log_dialog: Arc<Mutex<Option<slint::Weak<ui::GameLogDialog>>>>,
        cmd_sender: tokio::sync::mpsc::UnboundedSender<UICommand>,
        last_finished: &mut Vec<crate::downloader::TaskSetInfo>,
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
            UIUpdate::SetAccountAvatar(uuid, avatar) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    let icon_size = account::ui_avatar_size(
                        ui.get_account_icon_size(),
                        ui.window().scale_factor(),
                    );
                    account::update_account_avatar(&ui.get_acc_list(), &uuid, &avatar, icon_size);
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::AccountLoginFinished => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    if ui.get_adding_account() {
                        ui.set_adding_account(false);
                    }
                    ui.set_login_ready(false);
                    ui.set_login_code("".into());
                    ui.set_login_url("".into());
                }) {
                    error!("{e}");
                }
            }
            UIUpdate::Form(request, result) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    forms::apply(&ui, request, result);
                }) {
                    error!("{e}");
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
                    ui.set_config((*config).into());
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetMemoryInfo {
                total_mb,
                rec_xms,
                rec_xmx,
            } => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_system_memory_mb(total_mb as i32);
                    ui.set_recommended_xms(rec_xms.into());
                    ui.set_recommended_xmx(rec_xmx.into());
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetUpdateStatus(status) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| match status {
                    crate::settings::UpdateStatus::Idle => {
                        ui.set_update_status(0);
                        ui.set_update_version("".into());
                        ui.set_update_url("".into());
                    }
                    crate::settings::UpdateStatus::Checking => {
                        ui.set_update_status(1);
                    }
                    crate::settings::UpdateStatus::UpToDate => {
                        ui.set_update_status(2);
                        ui.set_update_version("".into());
                        ui.set_update_url("".into());
                    }
                    crate::settings::UpdateStatus::Available { version, url } => {
                        ui.set_update_status(3);
                        ui.set_update_version(version.into());
                        ui.set_update_url(url.into());
                    }
                    crate::settings::UpdateStatus::Failed => {
                        ui.set_update_status(4);
                    }
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::BrowseResult(target, path) => {
                let cmd_sender = cmd_sender.clone();
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| match target {
                    crate::settings::BrowseTarget::GamePath => {
                        let mut cfg = ui.get_config();
                        cfg.general.game_path = path.into();
                        ui.set_config(cfg.clone());
                        if let Err(e) = cmd_sender.send(UICommand::SetConfig(Box::new(cfg.into())))
                        {
                            error!("{e}");
                        }
                    }
                    crate::settings::BrowseTarget::JavaHome => {
                        ui.invoke_trigger_check_java(path.into());
                    }
                    crate::settings::BrowseTarget::InstanceIcon(target_id) => {
                        let editing_same = (ui.get_game_step() == ui::GameStep::Edit
                            && ui.get_edit_version() == target_id.as_str())
                            || (ui.get_game_step() == ui::GameStep::Customize
                                && target_id.is_empty());
                        if editing_same {
                            let mut cfg = ui.get_game_config();
                            cfg.icon = path.into();
                            ui.set_game_config(cfg);
                        }
                    }
                    _ => {}
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::ClearGameLog(version) => {
                if let Ok(mut buf) = game_log_buffer.lock() {
                    buf.clear();
                    buf.set_version(version);
                }
                let log_dialog = game_log_dialog.clone();
                let log_buffer = game_log_buffer.clone();
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_has_game_logs(false);
                    if let Ok(slot) = log_dialog.lock()
                        && let Some(dialog) = slot.as_ref().and_then(|w| w.upgrade())
                        && let Ok(buf) = log_buffer.lock()
                    {
                        refresh_game_log_dialog(&dialog, &buf);
                    }
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::AppendGameLog(batch) => {
                if batch.is_empty() {
                    return;
                }
                let has_logs = if let Ok(mut buf) = game_log_buffer.lock() {
                    buf.push_batch(batch);
                    !buf.is_empty()
                } else {
                    false
                };
                let log_dialog = game_log_dialog.clone();
                let log_buffer = game_log_buffer.clone();
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_has_game_logs(has_logs);
                    if let Ok(slot) = log_dialog.lock()
                        && let Some(dialog) = slot.as_ref().and_then(|w| w.upgrade())
                        && let Ok(buf) = log_buffer.lock()
                    {
                        refresh_game_log_dialog(&dialog, &buf);
                    }
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::JavaDownloadProgress(busy, progress, status) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_java_download_busy(busy);
                    ui.set_java_download_progress(progress);
                    ui.set_java_download_status(status.into());
                    if !busy && progress >= 1.0 {
                        ui.set_downloading_java(false);
                    }
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::PromptDownloadJava(major) => {
                let cmd_sender = cmd_sender.clone();
                let ui_weak = ui_weak.clone();
                if let Err(e) = slint::invoke_from_event_loop(move || {
                    if let Err(e) =
                        msg_box::ask_box(msg_box::AskID::DownloadJavaConfirm(major), move || {
                            if let Some(ui) = ui_weak.upgrade() {
                                ui.invoke_open_java_download();
                            }
                            if let Err(e) = cmd_sender.send(UICommand::DownloadJava(
                                crate::java::JavaProvider::Adoptium,
                                major,
                            )) {
                                error!("{e}");
                            }
                        })
                    {
                        error!("{e}");
                    }
                }) {
                    error!("{e}");
                }
            }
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
            UIUpdate::Instance(id, kind, files) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    if ui.get_instance_id() != id.as_str()
                        || ui.get_instance_content_kind() != kind.index()
                    {
                        return;
                    }
                    ui.set_instance_mods(game::ui_mods(&ui, files));
                    ui.set_instance_failed(false);
                    ui.set_instance_busy(false);
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::InstanceFailed(id) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    if ui.get_instance_id() == id.as_str() {
                        ui.set_instance_failed(true);
                        ui.set_instance_busy(false);
                    }
                }) {
                    error!("{e}")
                }
            }
            UIUpdate::SetGameList(list) => {
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    let id = ui.get_instance_id();
                    if let Some(game) = list.iter().find(|game| game.id == id.as_str()) {
                        ui.set_instance_name(
                            game.instance_name
                                .as_deref()
                                .map(Into::into)
                                .unwrap_or_else(|| ui.get_default_instance_text()),
                        );
                        ui.set_instance_separated(game.separated);
                    } else if ui.get_game_step() == ui::GameStep::Manage {
                        ui.set_game_step(ui::GameStep::List);
                    }
                    let profiles_changed =
                        ui.get_game_model().iter().zip(&list).any(|(row, game)| {
                            row.row_data(4)
                                .is_none_or(|cell| cell.text != game.profile.as_str())
                        });
                    ui.set_game_model(ui_game_list(&list));
                    let labels = ui_combo_box_list(&ui, &list);
                    let filters: Vec<_> = std::iter::once(ui.get_all_versions())
                        .chain(labels.iter())
                        .collect();
                    // Instance indices are only valid while the list order stays the same.
                    if profiles_changed
                        || ui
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
                    ui.set_combo_box_model(labels);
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
            UIUpdate::SetTaskSetList(list) => {
                let (finished, unfinished): (Vec<_>, Vec<_>) = list.into_iter().partition(|info| {
                    matches!(
                        info.status,
                        crate::downloader::TaskSetStatus::Completed
                            | crate::downloader::TaskSetStatus::Failed
                            | crate::downloader::TaskSetStatus::Cancelled
                    )
                });
                let finished_update = if finished != *last_finished {
                    *last_finished = finished.clone();
                    Some(finished)
                } else {
                    None
                };
                if let Err(e) = ui_weak.upgrade_in_event_loop(move |ui| {
                    if let Some(new_model) = crate::downloader::update_task_set_list(
                        &ui.get_unfinished_list(),
                        unfinished,
                    ) {
                        ui.set_unfinished_list(new_model);
                    }
                    if let Some(finished) = finished_update
                        && let Some(new_model) = crate::downloader::update_task_set_list(
                            &ui.get_finished_list(),
                            finished,
                        )
                    {
                        ui.set_finished_list(new_model);
                    }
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
                    ui.set_resource_results(crate::resources::ui_resource_project_list(list));
                    ui.set_resource_details(Default::default());
                    ui.set_resource_searching(false);
                    ui.set_resource_selected_project(-1);
                    ui.set_resource_selected_version(-1);
                    ui.set_resource_project_id("".into());
                    ui.set_resource_versions(Default::default());
                    ui.set_resource_version_model(Default::default());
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
                    ui.set_resource_details(crate::resources::ui_resource_details(*details));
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
                        &ui, &list,
                    ));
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
                if let Err(e) = slint::quit_event_loop() {
                    error!("{e}")
                }
            }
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

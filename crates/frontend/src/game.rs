//! MC相关

use log::error;
use slint::{
    ComponentHandle, Model, ModelRc, ModelTracker, SharedString, StandardListViewItem, VecModel,
};
use std::any::Any;
use std::rc;
use tokio::sync::mpsc::UnboundedSender;

use crate::app_window::UICommand;
use crate::ui::{self, ForgeDownloadDialog};

pub enum ModType {
    Fabric,
    Forge,
    Quilt,
    NeoForge,
}

#[derive(Clone, PartialEq, Eq)]
pub enum MCType {
    Release,
    Snapshot,
    OldAlpha,
    OldBeta,
}

/// Fabric信息
#[derive(Clone)]
pub struct Fabric {
    pub loader_version: String,
    pub intermediary_version: String,
}

/// Forge信息
#[derive(Clone)]
pub struct Forge {
    pub version: String,
    pub branch: String,
    pub modified: String,
}

/// MC信息，下载用
pub struct MCDL {
    pub game_type: MCType,
    pub url: String,
    pub version: String,
}

/// MC配置
pub struct MCConfig {
    pub description: String,
    pub game_args: Vec<String>,
    pub height: u32,
    pub icon: String,
    /// java 列表中的索引，-1 表示未选择
    pub java_index: i32,
    pub jvm_args: Vec<String>,
    pub separated: bool,
    pub width: u32,
    pub wrapper: String,
    pub xms: String,
    pub xmx: String,
}

/// MC信息
pub struct MCInfo {
    /// Command key, not a display label.
    pub id: String,
    pub instance_name: Option<String>,
    pub profile: String,
    pub loader: String,
    pub separated: bool,
    pub description: String,
    pub icon: String,
    pub game_type: MCType,
    pub version: String,
}

/// 实例管理页的本地内容分类
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentKind {
    Mods,
    Shaderpacks,
    Resourcepacks,
}

impl ContentKind {
    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Shaderpacks,
            2 => Self::Resourcepacks,
            _ => Self::Mods,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::Mods => 0,
            Self::Shaderpacks => 1,
            Self::Resourcepacks => 2,
        }
    }
}

/// 实例常用目录快捷打开目标
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstanceFolder {
    GameDir,
    Mods,
    Shaderpacks,
    Resourcepacks,
    Logs,
    CrashReports,
}

impl InstanceFolder {
    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Mods,
            2 => Self::Shaderpacks,
            3 => Self::Resourcepacks,
            4 => Self::Logs,
            5 => Self::CrashReports,
            _ => Self::GameDir,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstanceAction {
    Refresh(ContentKind),
    Toggle(ContentKind, String),
    Delete(ContentKind, String),
    Update(String),
    Dependencies(String),
    OpenFolder(InstanceFolder),
}

impl MCType {
    fn as_str(&self) -> &str {
        match self {
            MCType::OldAlpha => "old_alpha",
            MCType::OldBeta => "old_beta",
            MCType::Release => "release",
            MCType::Snapshot => "snapshot",
        }
    }
}

impl From<ui::MCConfig> for MCConfig {
    fn from(value: ui::MCConfig) -> Self {
        let game_args = if value.game_args.is_empty() {
            Vec::new()
        } else {
            value.game_args.split(" ").map(|s| s.to_string()).collect()
        };

        let jvm_args = if value.jvm_args.is_empty() {
            Vec::new()
        } else {
            value.jvm_args.split(" ").map(|s| s.to_string()).collect()
        };

        Self {
            description: value.description.into(),
            game_args,
            height: value.height as u32,
            icon: value.icon.into(),
            java_index: value.java_index,
            jvm_args,
            separated: value.separated,
            width: value.width as u32,
            wrapper: value.wrapper.into(),
            xms: value.xms.into(),
            xmx: value.xmx.into(),
        }
    }
}

impl From<MCConfig> for ui::MCConfig {
    fn from(value: MCConfig) -> Self {
        let mut game_args = String::new();
        for arg in value.game_args {
            game_args += &arg;
            game_args += " ";
        }
        game_args.pop();

        let mut jvm_args = String::new();
        for arg in value.jvm_args {
            jvm_args += &arg;
            jvm_args += " ";
        }
        jvm_args.pop();

        Self {
            description: value.description.into(),
            game_args: game_args.into(),
            height: value.height as i32,
            icon: value.icon.into(),
            java_index: value.java_index,
            jvm_args: jvm_args.into(),
            separated: value.separated,
            width: value.width as i32,
            wrapper: value.wrapper.into(),
            xms: value.xms.into(),
            xmx: value.xmx.into(),
        }
    }
}

/// 只读固定列数行模型：避免每个表格行各自分配一个 `VecModel` + `ModelNotify`
struct FlatRowModel<const N: usize>([SharedString; N]);

impl<const N: usize> Model for FlatRowModel<N> {
    type Data = StandardListViewItem;

    fn row_count(&self) -> usize {
        N
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        self.0.get(row).cloned().map(StandardListViewItem::from)
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// 扁平存储的二维只读表格模型：整张表只做一次 `Vec` 分配，行模型仅在视口访问时按需创建
struct FlatTableModel<const N: usize>(Vec<[SharedString; N]>);

impl<const N: usize> Model for FlatTableModel<N> {
    type Data = ModelRc<StandardListViewItem>;

    fn row_count(&self) -> usize {
        self.0.len()
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        self.0
            .get(row)
            .cloned()
            .map(|cells| ModelRc::from(rc::Rc::new(FlatRowModel(cells))))
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// 获取ui用的download_fabric_list
pub fn ui_fabric_list(fabric_list: &[Fabric]) -> ModelRc<ModelRc<StandardListViewItem>> {
    let rows = fabric_list
        .iter()
        .map(|fabric| [SharedString::from(fabric.loader_version.as_str())])
        .collect();
    ModelRc::from(rc::Rc::new(FlatTableModel(rows)))
}

/// 获取ui用的download_forge_list
pub fn ui_forge_list(forge_list: &[Forge]) -> ModelRc<ModelRc<StandardListViewItem>> {
    let rows = forge_list
        .iter()
        .map(|forge| {
            let date = forge.modified.split('T').next().unwrap_or("");
            [
                SharedString::from(forge.version.as_str()),
                SharedString::from(date),
            ]
        })
        .collect();
    ModelRc::from(rc::Rc::new(FlatTableModel(rows)))
}

/// 获取ui用的mod列表（单列版本号，Quilt/NeoForge 共用）
pub fn ui_mod_version_list(list: &[String]) -> ModelRc<ModelRc<StandardListViewItem>> {
    let rows = list
        .iter()
        .map(|version| [SharedString::from(version.as_str())])
        .collect();
    ModelRc::from(rc::Rc::new(FlatTableModel(rows)))
}

/// 获取ui用的game_list
pub fn ui_game_list(game_list: &[MCInfo]) -> ModelRc<ModelRc<StandardListViewItem>> {
    let mut counts = std::collections::HashMap::new();
    for game in game_list {
        *counts.entry(&game.version).or_insert(0usize) += 1;
    }
    let rows = game_list
        .iter()
        .map(|game| {
            [
                SharedString::from(game.id.as_str()),
                SharedString::from(game.version.as_str()),
                SharedString::from(game.description.as_str()),
                SharedString::from(if game.separated { "1" } else { "0" }),
                SharedString::from(game.profile.as_str()),
                SharedString::from(match game.loader.as_str() {
                    "fabric" => "Fabric",
                    "forge" => "Forge",
                    "quilt" => "Quilt",
                    "neoforge" => "NeoForge",
                    other => other,
                }),
                SharedString::from(counts[&game.version].to_string()),
                SharedString::from(game.instance_name.as_deref().unwrap_or_default()),
                SharedString::from(game.icon.as_str()),
            ]
        })
        .collect();
    ModelRc::from(rc::Rc::new(FlatTableModel(rows)))
}

pub fn ui_combo_box_list(ui: &ui::AppWindow, game_list: &[MCInfo]) -> ModelRc<SharedString> {
    let list: Vec<SharedString> = game_list
        .iter()
        .map(|v| match &v.instance_name {
            Some(name) => {
                ui.invoke_qualified_label(name.as_str().into(), v.version.as_str().into())
            }
            None => v.version.as_str().into(),
        })
        .collect();
    ModelRc::from(rc::Rc::new(VecModel::from(list)))
}

pub fn bind_instances(ui: &ui::AppWindow, tx: UnboundedSender<UICommand>) {
    let weak = ui.as_weak();
    ui.on_group_index(move |id| {
        weak.upgrade()
            .and_then(|ui| {
                ui.get_game_model()
                    .iter()
                    .position(|row| row.row_data(0).is_some_and(|cell| cell.text == id))
            })
            .map_or(-1, |i| i as i32)
    });
    let weak = ui.as_weak();
    ui.on_filter_games(move |model, query, group, selected| {
        let default_name = weak
            .upgrade()
            .map(|ui| ui.get_default_instance_text())
            .unwrap_or_default();
        let query = query.trim().to_lowercase();
        let mut rows = Vec::new();
        let mut indices = Vec::new();
        let mut current = -1;
        let parent = usize::try_from(group)
            .ok()
            .and_then(|i| model.row_data(i))
            .and_then(|r| r.row_data(0))
            .map(|c| c.text);
        let first = (group >= 0).then_some(group as usize);
        for index in first
            .into_iter()
            .chain((0..model.row_count()).filter(|i| Some(*i) != first))
        {
            let Some(row) = model.row_data(index) else {
                continue;
            };
            let Some(id) = row.row_data(0) else { continue };
            let Some(version) = row.row_data(1) else {
                continue;
            };
            if (group < 0 && id.text != version.text)
                || (group >= 0 && parent.as_ref() != Some(&version.text))
            {
                continue;
            }
            if !query.is_empty()
                && !row
                    .iter()
                    .take(5)
                    .any(|v| v.text.to_lowercase().contains(&query))
            {
                continue;
            }
            if selected == index as i32 {
                current = rows.len() as i32;
            }
            indices.push(index as i32);
            if group < 0 {
                rows.push(row);
            } else {
                let name = if Some(index) == first {
                    default_name.clone()
                } else {
                    row.row_data(7).unwrap_or_default().text
                };
                rows.push(ModelRc::new(FlatRowModel([
                    name,
                    row.row_data(2).unwrap_or_default().text,
                ])));
            }
        }
        ui::GameRows {
            rows: ModelRc::new(VecModel::from(rows)),
            indices: ModelRc::new(VecModel::from(indices)),
            current,
        }
    });
    let weak = ui.as_weak();
    ui.on_instance(move |id, kind, op, value| {
        use ui::InstanceOp;
        let kind = ContentKind::from_index(kind);
        let action = match op {
            InstanceOp::Refresh => InstanceAction::Refresh(kind),
            InstanceOp::Toggle => InstanceAction::Toggle(kind, value.into()),
            InstanceOp::Delete => InstanceAction::Delete(kind, value.into()),
            InstanceOp::Update => InstanceAction::Update(value.into()),
            InstanceOp::Dependencies => InstanceAction::Dependencies(value.into()),
            InstanceOp::OpenFolder => {
                let idx = value.parse::<i32>().unwrap_or(0);
                InstanceAction::OpenFolder(InstanceFolder::from_index(idx))
            }
        };
        if let Err(e) = tx.send(UICommand::Instance(id.into(), action)) {
            error!("{e}");
            if let Some(ui) = weak.upgrade() {
                ui.set_instance_busy(false);
            }
        }
    });
}

pub(crate) fn ui_mods(
    ui: &ui::AppWindow,
    files: Vec<(String, bool)>,
) -> ModelRc<ModelRc<StandardListViewItem>> {
    let enabled = ui.get_enabled_text();
    let disabled = ui.get_disabled_text();
    let rows = files
        .into_iter()
        .map(|(file, active)| {
            [
                file.into(),
                if active {
                    enabled.clone()
                } else {
                    disabled.clone()
                },
                SharedString::from(if active { "1" } else { "0" }),
            ]
        })
        .collect();
    ModelRc::from(rc::Rc::new(FlatTableModel(rows)))
}

/// 获取ui用的download_game_list
pub fn ui_game_dl_list(game_list: &[MCDL]) -> ModelRc<ModelRc<StandardListViewItem>> {
    let rows = game_list
        .iter()
        .map(|game| {
            [
                SharedString::from(game.version.as_str()),
                SharedString::from(game.game_type.as_str()),
            ]
        })
        .collect();
    ModelRc::from(rc::Rc::new(FlatTableModel(rows)))
}

/// Forge 安装进度弹窗
pub fn forge_download_dialog(
    tx: UnboundedSender<UICommand>,
) -> Result<slint::Weak<ForgeDownloadDialog>, slint::PlatformError> {
    let ui = ForgeDownloadDialog::new()?;
    let ui_weak = ui.as_weak();

    let tx_clone = tx.clone();
    ui.on_hide_clicked(move || {
        if let Err(e) = tx_clone.send(UICommand::HideForgeDownloadDialog) {
            error!("{e}");
        }
    });

    let tx_clone = tx.clone();
    ui.on_cancel_clicked(move || {
        if let Err(e) = tx_clone.send(UICommand::CancelForgeDownload) {
            error!("{e}");
        }
    });

    let ui_weak_clone = ui_weak.clone();
    ui.on_drag_window(move || {
        if let Some(ui) = ui_weak_clone.upgrade() {
            ui::drag_window(&ui);
        }
    });

    ui.show()?;
    Ok(ui_weak)
}

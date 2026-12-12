//! Resources Page相关：第三方 Mod/整合包/光影的列表与版本模型

use slint::{ModelRc, SharedString, VecModel};
use std::rc::Rc;

use crate::ui;

/// 资源来源
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourceSource {
    Modrinth,
    ModrinthMirror,
    CurseForge,
}

impl ResourceSource {
    pub fn from_index(index: i32) -> Option<Self> {
        match index {
            0 => Some(ResourceSource::Modrinth),
            1 => Some(ResourceSource::ModrinthMirror),
            2 => Some(ResourceSource::CurseForge),
            _ => None,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            ResourceSource::Modrinth => 0,
            ResourceSource::ModrinthMirror => 1,
            ResourceSource::CurseForge => 2,
        }
    }
}

/// 资源类型
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourceKind {
    Mod,
    Modpack,
    Shader,
}

impl ResourceKind {
    pub fn from_index(index: i32) -> Option<Self> {
        match index {
            0 => Some(ResourceKind::Mod),
            1 => Some(ResourceKind::Modpack),
            2 => Some(ResourceKind::Shader),
            _ => None,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            ResourceKind::Mod => 0,
            ResourceKind::Modpack => 1,
            ResourceKind::Shader => 2,
        }
    }
}

/// 搜索结果
#[derive(Clone, PartialEq, Eq)]
pub struct ResourceProject {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub downloads: String,
}

/// 项目详情（右侧信息栏）
#[derive(Clone, PartialEq, Eq, Default)]
pub struct ResourceDetails {
    pub name: String,
    /// 简介（Modrinth 为 description，CurseForge 为 summary）
    pub summary: String,
    /// 完整介绍（已转为纯文本，CurseForge 无此字段时为空）
    pub description: String,
    pub categories: String,
    pub loaders: String,
    pub downloads: String,
    pub updated: String,
    pub license: String,
    pub url: String,
}

/// 可选版本
#[derive(Clone, PartialEq, Eq)]
pub struct ResourceVersion {
    pub id: String,
    pub name: String,
    pub game_versions: String,
    pub filename: String,
    pub size: String,
}

impl From<ResourceProject> for ui::ResourceProject {
    fn from(value: ResourceProject) -> Self {
        Self {
            id: value.id.into(),
            name: value.name.into(),
            description: value.description.into(),
            author: value.author.into(),
            downloads: value.downloads.into(),
        }
    }
}

impl From<ResourceDetails> for ui::ResourceDetails {
    fn from(value: ResourceDetails) -> Self {
        Self {
            name: value.name.into(),
            summary: value.summary.into(),
            description: value.description.into(),
            categories: value.categories.into(),
            loaders: value.loaders.into(),
            downloads: value.downloads.into(),
            updated: value.updated.into(),
            license: value.license.into(),
            url: value.url.into(),
        }
    }
}

impl From<ResourceVersion> for ui::ResourceVersion {
    fn from(value: ResourceVersion) -> Self {
        Self {
            id: value.id.into(),
            name: value.name.into(),
            game_versions: value.game_versions.into(),
            filename: value.filename.into(),
            size: value.size.into(),
        }
    }
}

/// 获取ui用的搜索结果列表
pub fn ui_resource_project_list(list: &[ResourceProject]) -> ModelRc<ui::ResourceProject> {
    ModelRc::from(Rc::new(VecModel::from(
        list.iter()
            .cloned()
            .map(Into::into)
            .collect::<Vec<ui::ResourceProject>>(),
    )))
}

/// 获取ui用的项目详情
pub fn ui_resource_details(details: &ResourceDetails) -> ui::ResourceDetails {
    details.clone().into()
}

/// 获取ui用的版本列表
pub fn ui_resource_version_list(list: &[ResourceVersion]) -> ModelRc<ui::ResourceVersion> {
    ModelRc::from(Rc::new(VecModel::from(
        list.iter()
            .cloned()
            .map(Into::into)
            .collect::<Vec<ui::ResourceVersion>>(),
    )))
}

/// 版本下拉框的显示文本
pub fn ui_resource_version_model(list: &[ResourceVersion]) -> ModelRc<SharedString> {
    ModelRc::from(Rc::new(VecModel::from(
        list.iter()
            .map(|v| SharedString::from(format!("{} · {}", v.name, v.game_versions)))
            .collect::<Vec<SharedString>>(),
    )))
}

/// 版本下拉框对应的版本 id
pub fn ui_resource_version_ids(list: &[ResourceVersion]) -> ModelRc<SharedString> {
    ModelRc::from(Rc::new(VecModel::from(
        list.iter()
            .map(|v| SharedString::from(v.id.clone()))
            .collect::<Vec<SharedString>>(),
    )))
}

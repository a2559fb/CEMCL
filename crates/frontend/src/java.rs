//! Java Page 相关

use slint::{ModelRc, StandardListViewItem, VecModel};
use std::rc;

use crate::ui::AppWindow;

/// 自动下载 Java 运行时的供应源
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JavaProvider {
    Adoptium,
    Zulu,
}

impl JavaProvider {
    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Zulu,
            _ => Self::Adoptium,
        }
    }
}

/// Java 安装信息，用于前端展示
#[derive(Clone)]
pub struct JavaInfo {
    pub version: String,
    pub path: String,
    /// 是否与当前选中的 MC 版本兼容
    pub compatible: bool,
}

/// Convert a list of JavaInfo to a Slint model for the Java table (Java Page)
pub fn ui_java_list(list: &Vec<JavaInfo>) -> ModelRc<ModelRc<StandardListViewItem>> {
    let mut rows: Vec<ModelRc<StandardListViewItem>> = Vec::new();
    for java in list {
        let version = StandardListViewItem::from(java.version.as_str());
        let path = StandardListViewItem::from(java.path.as_str());
        let model: rc::Rc<VecModel<StandardListViewItem>> =
            rc::Rc::new(VecModel::from(vec![version.into(), path.into()]));
        let row: ModelRc<StandardListViewItem> = ModelRc::from(model);
        rows.push(row);
    }
    ModelRc::from(rc::Rc::new(VecModel::from(rows)))
}

/// Build a formatted combo box model for JavaVersionSelector.
/// Compatible versions show just the version string (e.g. "26.0.1").
/// Incompatible versions show "version (not compatible)" (e.g. "1.8.0_500 (not compatible)").
/// The localized suffix is read here from AppWindow's `not-compatible-text` property,
/// so this must be called on the UI thread (e.g. inside `upgrade_in_event_loop`).
pub fn ui_java_combo_box_list(list: &Vec<JavaInfo>, ui: &AppWindow) -> Vec<String> {
    let not_compatible = ui.get_not_compatible_text();
    list.iter()
        .map(|j| {
            if j.compatible {
                j.version.clone()
            } else {
                format!("{} ({})", j.version, not_compatible)
            }
        })
        .collect()
}

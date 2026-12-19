//! Downloader Page相关

use slint::{Model, ModelRc, VecModel};
use std::rc::Rc;

use crate::ui;

/// 下载任务集状态
#[derive(Clone, PartialEq, Eq)]
pub enum TaskSetStatus {
    Pending,
    Downloading,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl From<ui::TaskSetStatus> for TaskSetStatus {
    fn from(value: ui::TaskSetStatus) -> Self {
        match value {
            ui::TaskSetStatus::Pending => TaskSetStatus::Pending,
            ui::TaskSetStatus::Downloading => TaskSetStatus::Downloading,
            ui::TaskSetStatus::Paused => TaskSetStatus::Paused,
            ui::TaskSetStatus::Completed => TaskSetStatus::Completed,
            ui::TaskSetStatus::Failed => TaskSetStatus::Failed,
            ui::TaskSetStatus::Cancelled => TaskSetStatus::Cancelled,
        }
    }
}

impl From<TaskSetStatus> for ui::TaskSetStatus {
    fn from(value: TaskSetStatus) -> Self {
        match value {
            TaskSetStatus::Pending => ui::TaskSetStatus::Pending,
            TaskSetStatus::Downloading => ui::TaskSetStatus::Downloading,
            TaskSetStatus::Paused => ui::TaskSetStatus::Paused,
            TaskSetStatus::Completed => ui::TaskSetStatus::Completed,
            TaskSetStatus::Failed => ui::TaskSetStatus::Failed,
            TaskSetStatus::Cancelled => ui::TaskSetStatus::Cancelled,
        }
    }
}

/// 下载任务集信息，用于Downloader Page展示
#[derive(Clone, PartialEq, Eq)]
pub struct TaskSetInfo {
    pub id: String,
    pub status: TaskSetStatus,
    /// (downloaded_bytes, total_bytes)
    pub progress: (u64, u64),
    /// (completed_tasks, total_tasks)
    pub progress_by_number: (u64, u64),
}

impl From<ui::TaskSetInfo> for TaskSetInfo {
    fn from(value: ui::TaskSetInfo) -> Self {
        Self {
            id: value.id.into(),
            status: value.status.into(),
            progress: (value.downloaded as u64, value.total as u64),
            progress_by_number: (value.downloaded_num as u64, value.total_num as u64),
        }
    }
}

impl From<TaskSetInfo> for ui::TaskSetInfo {
    fn from(value: TaskSetInfo) -> Self {
        Self {
            id: value.id.into(),
            status: value.status.into(),
            downloaded: value.progress.0 as f32,
            total: value.progress.1 as f32,
            downloaded_num: value.progress_by_number.0 as i32,
            total_num: value.progress_by_number.1 as i32,
        }
    }
}

/// 获取ui用的任务集列表
pub fn ui_task_set_list(list: Vec<TaskSetInfo>) -> ModelRc<ui::TaskSetInfo> {
    ModelRc::from(Rc::from(VecModel::from(
        list.into_iter()
            .map(Into::into)
            .collect::<Vec<ui::TaskSetInfo>>(),
    )))
}

/// 若任务集 id 顺序未变则就地更新 `VecModel` 的行数据，避免 500ms 进度刷新重建整组 UI 控件；
/// 否则返回需要替换的新模型。
pub fn update_task_set_list(
    current: &ModelRc<ui::TaskSetInfo>,
    list: Vec<TaskSetInfo>,
) -> Option<ModelRc<ui::TaskSetInfo>> {
    if let Some(vec_model) = current.as_any().downcast_ref::<VecModel<ui::TaskSetInfo>>()
        && vec_model.row_count() == list.len()
        && list.iter().enumerate().all(|(i, item)| {
            vec_model
                .row_data(i)
                .is_some_and(|row| row.id.as_str() == item.id.as_str())
        })
    {
        for (i, item) in list.into_iter().enumerate() {
            vec_model.set_row_data(i, item.into());
        }
        return None;
    }
    Some(ui_task_set_list(list))
}

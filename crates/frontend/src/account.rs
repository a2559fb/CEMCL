//! Account Page相关

use slint::{Model, ModelRc, VecModel};
use std::rc::Rc;

use crate::ui;

#[derive(Clone)]
pub enum AccountType {
    Legacy,
    MSA,
    AuthlibInjector,
    Other,
}

impl From<ui::AccountType> for AccountType {
    fn from(value: ui::AccountType) -> Self {
        match value {
            ui::AccountType::Legacy => AccountType::Legacy,
            ui::AccountType::MSA => AccountType::MSA,
            ui::AccountType::AuthlibInjector => AccountType::AuthlibInjector,
            ui::AccountType::Other => AccountType::Other,
        }
    }
}

impl From<AccountType> for ui::AccountType {
    fn from(value: AccountType) -> Self {
        match value {
            AccountType::Legacy => ui::AccountType::Legacy,
            AccountType::MSA => ui::AccountType::MSA,
            AccountType::AuthlibInjector => ui::AccountType::AuthlibInjector,
            AccountType::Other => ui::AccountType::Other,
        }
    }
}

/// 账号头像：皮肤头部正面的位图（RGBA8）
#[derive(Clone)]
pub struct Avatar {
    pub height: u32,
    pub rgba: Vec<u8>,
    pub width: u32,
}

impl Avatar {
    /// 最近邻缩放到边长 `size`（设备像素）
    ///
    /// 头像位图只有几个像素，直接交给 UI 缩放会糊掉，所以按显示尺寸放大后再交给 UI。
    fn to_image(&self, size: u32) -> slint::Image {
        if self.width == 0
            || self.height == 0
            || self.rgba.len() < (self.width * self.height * 4) as usize
        {
            return slint::Image::default();
        }

        let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(size, size);
        let pixels = buffer.make_mut_bytes();
        for y in 0..size {
            let src_y = (y as u64 * self.height as u64 / size as u64) as usize;
            for x in 0..size {
                let src_x = (x as u64 * self.width as u64 / size as u64) as usize;
                let src = (src_y * self.width as usize + src_x) * 4;
                let dst = ((y * size + x) * 4) as usize;
                pixels[dst..dst + 4].copy_from_slice(&self.rgba[src..src + 4]);
            }
        }

        slint::Image::from_rgba8(buffer)
    }
}

#[derive(Clone)]
pub struct Account {
    pub account_type: AccountType,
    pub auth_server: String,
    pub avatar: Option<Avatar>,
    pub token: String,
    pub user_name: String,
    pub uuid: String,
}

impl From<ui::AccountInner> for Account {
    fn from(value: ui::AccountInner) -> Self {
        Self {
            account_type: value.account_type.into(),
            auth_server: value.auth_server.into(),
            // 头像由 App 侧维护，UI 传来的账号不带头像
            avatar: None,
            token: value.token.into(),
            user_name: value.user_name.into(),
            uuid: value.uuid.into(),
        }
    }
}

/// 头像位图的目标边长（设备像素）
pub fn ui_avatar_size(icon_size: f32, scale_factor: f32) -> u32 {
    (icon_size * scale_factor).round().clamp(1.0, 512.0) as u32
}

pub fn ui_acc_list(list: &[Account], icon_size: u32) -> ModelRc<ui::AccountInner> {
    ModelRc::from(Rc::from(VecModel::from(
        list.iter()
            .map(|acc| ui_account(acc, icon_size))
            .collect::<Vec<ui::AccountInner>>(),
    )))
}

/// 就地更新指定 uuid 的账号头像，避免单个皮肤下载完成后重绘并重建整个账号列表
pub fn update_account_avatar(
    model: &ModelRc<ui::AccountInner>,
    uuid: &str,
    avatar: &Avatar,
    icon_size: u32,
) {
    let Some(vec_model) = model.as_any().downcast_ref::<VecModel<ui::AccountInner>>() else {
        return;
    };
    let mut image: Option<slint::Image> = None;
    for i in 0..vec_model.row_count() {
        if let Some(mut row) = vec_model.row_data(i)
            && row.uuid.as_str() == uuid
        {
            row.avatar = image
                .get_or_insert_with(|| avatar.to_image(icon_size))
                .clone();
            vec_model.set_row_data(i, row);
        }
    }
}

fn ui_account(account: &Account, icon_size: u32) -> ui::AccountInner {
    ui::AccountInner {
        account_type: account.account_type.clone().into(),
        auth_server: account.auth_server.clone().into(),
        avatar: account
            .avatar
            .as_ref()
            .map(|avatar| avatar.to_image(icon_size))
            .unwrap_or_default(),
        token: account.token.clone().into(),
        user_name: account.user_name.clone().into(),
        uuid: account.uuid.clone().into(),
    }
}

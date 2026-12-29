//! CEMCL 应用层：配置、账号、头像、Java、游戏、下载、启动与运行时

pub mod account;
mod avatar;
pub mod config;
pub mod credentials;
pub mod dialogs;
mod errors;
mod game;
pub mod java;
pub mod java_download;
mod launch;
pub mod memory;
pub mod mod_updates;
pub mod modpack;
pub mod mods;
pub mod resources;
pub mod runtime;
mod tasks;
mod ui;
pub mod updater;
pub mod version;

pub use errors::LauncherError;
pub use game::resolve_instance_folder;

//! 工程类型图标：内嵌 64×64 PNG，启动时解码一次。
//!
//! 每个类型图标一个品牌色，小到 16 逻辑像素（125% 缩放约 20 物理像素）
//! 仍能靠颜色和字形区分；分组行的两张文件夹图由 `scripts/make-folders.ps1` 生成，
//! 合上 / 翘起盖子的轮廓差异在 18 逻辑像素下也看得出来。

use cpui::Bitmap;

use crate::model::ProjectKind;

/// 各类工程的图标 + 分组行的两种文件夹状态，解码失败的那张为 `None`，界面退回文字标签。
pub struct KindIcons {
    android: Option<Bitmap>,
    flutter: Option<Bitmap>,
    dotnet: Option<Bitmap>,
    rust: Option<Bitmap>,
    unknown: Option<Bitmap>,
    folder_closed: Option<Bitmap>,
    folder_open: Option<Bitmap>,
}

impl KindIcons {
    pub fn load() -> Self {
        KindIcons {
            android: decode(include_bytes!("../assets/icons/android.png")),
            flutter: decode(include_bytes!("../assets/icons/flutter.png")),
            dotnet: decode(include_bytes!("../assets/icons/dotnet.png")),
            rust: decode(include_bytes!("../assets/icons/rust.png")),
            unknown: decode(include_bytes!("../assets/icons/unknown.png")),
            folder_closed: decode(include_bytes!("../assets/icons/folder-closed.png")),
            folder_open: decode(include_bytes!("../assets/icons/folder-open.png")),
        }
    }

    pub fn get(&self, kind: ProjectKind) -> Option<&Bitmap> {
        match kind {
            ProjectKind::Android => self.android.as_ref(),
            ProjectKind::Flutter => self.flutter.as_ref(),
            ProjectKind::DotNet => self.dotnet.as_ref(),
            ProjectKind::Rust => self.rust.as_ref(),
            ProjectKind::Unknown => self.unknown.as_ref(),
        }
    }

    /// 分组行的图标：这行只是个装着工程的文件夹，不是「未识别」。
    ///
    /// `open` 为真时盖子翘起来（子工程在下面列着），为假时合上（子工程折进去了）。
    pub fn folder(&self, open: bool) -> Option<&Bitmap> {
        if open {
            self.folder_open.as_ref()
        } else {
            self.folder_closed.as_ref()
        }
    }
}

fn decode(bytes: &[u8]) -> Option<Bitmap> {
    Bitmap::from_png(bytes).ok()
}

//! 工程类型图标：内嵌 64×64 PNG，启动时解码一次。
//!
//! 图标由 `scripts/make-kinds.ps1` 用 GDI+ 画出来，四个方块各自一个品牌色，
//! 小到 16 逻辑像素（125% 缩放约 20 物理像素）仍能靠颜色和字形区分。

use cpui::Bitmap;

use crate::model::ProjectKind;

/// 四类工程的图标，解码失败的那张为 `None`，界面退回文字标签。
pub struct KindIcons {
    android: Option<Bitmap>,
    flutter: Option<Bitmap>,
    dotnet: Option<Bitmap>,
    unknown: Option<Bitmap>,
    folder: Option<Bitmap>,
}

impl KindIcons {
    pub fn load() -> Self {
        KindIcons {
            android: decode(include_bytes!("../assets/icons/android.png")),
            flutter: decode(include_bytes!("../assets/icons/flutter.png")),
            dotnet: decode(include_bytes!("../assets/icons/dotnet.png")),
            unknown: decode(include_bytes!("../assets/icons/unknown.png")),
            folder: decode(include_bytes!("../assets/icons/folder.png")),
        }
    }

    pub fn get(&self, kind: ProjectKind) -> Option<&Bitmap> {
        match kind {
            ProjectKind::Android => self.android.as_ref(),
            ProjectKind::Flutter => self.flutter.as_ref(),
            ProjectKind::DotNet => self.dotnet.as_ref(),
            ProjectKind::Unknown => self.unknown.as_ref(),
        }
    }

    /// 容器行的图标：这行只是个装着工程的文件夹，不是「未识别」。
    pub fn folder(&self) -> Option<&Bitmap> {
        self.folder.as_ref()
    }
}

fn decode(bytes: &[u8]) -> Option<Bitmap> {
    Bitmap::from_png(bytes).ok()
}

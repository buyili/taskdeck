# AGENTS

TaskDeck 的协作约定。人改代码、AI 改代码都按这里来。

## 构建与打包

- 构建：`cargo build`（Debug）/ `cargo build --release`
- 图标产物：`pwsh -NoProfile -File scripts\make-icon.ps1`（源图 `assets/icon-source.png`，一次出 `icon.png` / `app.ico` / `icon-debug.png` / `app-debug.ico`）
- 出包：`pwsh -NoProfile -File scripts\pack.ps1`（`dist\` 下绿色 zip + setup.exe）
- 提交信息：conventional commits 前缀 + 中文，如 `fix: …`、`feat: …`、`docs: …`、`chore: 0.7.1：…`

## 新增一种工程类型

按顺序做完四步，缺一步界面上就会露馅。

1. **识别**：`src/detector.rs` 加特征文件判定；`src/model.rs` 的 `ProjectKind` 加变体，并补 `label()`、`is_known()`、`rank()`。
2. **图标**：
   - 从 <https://svgl.app/directory/language> 下载对应品牌的 SVG，存成 `assets/icons/<name>.svg`。
   - 转成 64×64 白底 PNG，覆盖 `assets/icons/<kind>.png`：Chrome headless 按 256×256 透明画布渲染 → Lanczos 缩到 56×56 → 叠在 64×64 白色圆角底上（半径 14），四周留 4px。
   - 别用 ImageMagick 内置的 SVG 渲染：复杂 logo 的镂空会被糊成一个黑饼（Rust 齿轮实测过）。
   - PNG 文件名固定不能改，`src/icons.rs` 里用 `include_bytes!` 写死了路径。
3. **界面槽位**：`src/icons.rs` 的 `KindIcons` 加字段、`load()` 里解码、`get()` 里 match 到新变体。漏写不会崩，该类型会悄悄退回文字标签。
4. **按钮与环境**（这种类型要能构建才做）：`src/env.rs` 补工具链检测、`src/model.rs` 补按钮组与产物目录、README「已实现」条目、CHANGELOG 未发布区。

图标规格：64×64 PNG、32 位 RGBA、四角透明、白底圆角半径 14。左栏按 18×18 逻辑像素显示、详情区标题 20×20，`ui.image().size()` 是强制两维，**输出必须是正方形**，否则会被拉歪。

<div align="center">
  <img src="apps/desktop/src-tauri/icons/icon.png" width="112" alt="未尽 Logo">
  <h1>未尽</h1>
  <p><strong>把值得的，再捡回来。</strong></p>
  <p>一个本地优先的桌面应用，重新推荐那些收藏过、想看却没看完，或看过但还没有真正沉淀的内容。</p>
  <p>
    <img src="https://img.shields.io/badge/platform-macOS-272420?style=flat-square" alt="macOS">
    <img src="https://img.shields.io/badge/Tauri-2-B34A3B?style=flat-square" alt="Tauri 2">
    <img src="https://img.shields.io/badge/license-MIT-56705F?style=flat-square" alt="MIT License">
  </p>
</div>

![未尽桌面客户端：收藏推荐与 AI 内容整理](docs/assets/weijin-overview.png)

> [!NOTE]
> 未尽目前是一个 macOS 优先的个人工具，仍处于早期阶段。平台接入保持只读、低速，并可能随第三方页面或接口变化而需要调整。

## 为什么是「未尽」

我们在 B 站、知乎、抖音和小红书收藏了很多当时觉得“以后一定会看”的内容。

但收藏通常只是把内容从信息流移进另一个更难被打开的角落。时间一长，我们甚至忘了当时为什么收藏它。真正的痛点不是缺少一个更大的收藏夹，而是：

- 有价值的旧内容不会在合适的时候重新出现；
- 没看、没看完和看过但没吸收的内容混在一起；
- 收藏越来越多，却很难判断下一条真正值得投入时间的是什么；
- 普通的“不感兴趣”过于粗暴，无法区分不喜欢主题、形式、作者，还是只不想看这一条。

未尽不是另一个“把所有东西收进来”的工具。它更关心收藏之后发生什么。

## 它怎么帮你

| 阶段 | 未尽做什么 |
|---|---|
| 同步 | 只读导入多个平台的收藏、稍后再看和可获得的观看进度 |
| 整理 | 使用可配置的 AI 服务生成短摘要、系统概览、关键要点、标签和观看价值 |
| 拾回 | 将旧收藏、近期兴趣与少量探索内容混成一批克制的推荐 |
| 学习 | 通过“已掌握 / 以后再看 / 已过时 / 不感兴趣”逐步调整后续推荐 |

## 当前能力

首次打开可以连接一个平台，也可以体验本地示例。示例不会送到 AI 服务，导入真实收藏后会自动移除。

### 多平台收藏

- **B 站**：稍后再看、收藏夹、近期观看进度；
- **知乎**：收藏夹中的回答与文章；
- **抖音**：收藏视频；
- **小红书**：收藏笔记。

登录会话保存在本机，应用重启后会复用仍然有效的状态。登录有效时，未尽会在打开应用后自动低速、串行同步，并在应用持续运行期间每 6 小时检查一次；不需要反复登录或手动点击同步。

同步前会先从本地缓存展示推荐。设置页会分别显示各平台最近的同步结果、最近一次完整同步时间和重试入口。遇到分页截断或页面读取不完整时，未尽保留已有收藏归属。

### 收藏库

在「收藏库」搜索标题、作者、标签和已有摘要，或按平台、收藏夹、处理状态与收藏时间筛选。搜索在本机完成，支持中文短词和中英混合词。收藏库可以查看已延后、已处理和来源暂不可用的内容，打开原链接会记录最近打开时间，推荐统计会继续按推荐入口单独归因。

### AI 内容整理

- 左栏生成适合快速判断的一到两句摘要和自动标签；
- 右栏提供内容概览、3–6 个关键要点，以及“为什么现在值得看”；
- B 站优先使用可获得的字幕或站内总结，其他情况根据标题、简介和标签生成内容线索；
- 生成结果带有来源一致性校验，发现内容与当前收藏不匹配时不会覆盖已有可信结果；
- 整理任务持久化、低速执行，退出再打开不会把已经完成的内容全部重做。

### 重新推荐

候选充足时，每批 12 条内容由以下部分组成：

- 8 条值得重新打开的旧收藏；
- 3 条最近收藏、兴趣仍然新鲜的内容；
- 1 条用于避免兴趣越来越窄的探索内容。

为了减少重复：

- 优先保证未操作的推荐 5 天内不重复；
- 打开过的内容 20 天内不再出现；
- 当天首次打开生成一批。同一天再次打开时接着看当前批次，手动点击“换一批”可随时刷新。
- 卡片至少一半进入可见区域才计为一次展示。同一批内打开过的内容有明确标记。打开、延期和标为已掌握分别记录。

如果 5 天严格冷却后的候选不足，未尽会先从 24 小时内未出现的内容中补足，必要时再选择最久未出现的核心合格内容，避免收藏仍然很多却出现空白推荐。这个回退只放宽“展示过”的限制，不会绕过已掌握、不感兴趣、延后中、不可用、观看超过 90% 或 20 天内打开过等条件。

### 可解释的反馈

“不感兴趣”可以进一步选择：

- 只是不想看这一条；
- 不喜欢这个主题；
- 不喜欢这种内容形式；
- 不喜欢这个作者。

负反馈会逐渐降低同类内容的排序。选择“以后再看”时可以延后 1、3 或 7 天，反馈提交后可以立即撤销。

### 书签与本地备份（macOS、Windows）

从 **设置 → 数据与备份** 导出 HTML 书签，可在浏览器的书签管理器中导入。书签按平台分组，保留标题和可验证的官方链接。

创建的 JSON 备份包含收藏、来源归属、处理状态、推荐记录、反馈和当前可信的 AI 整理结果。平台登录信息、AI API Key、封面链接和待执行的同步或 AI 任务不写入备份。备份为未加密文件，单份上限 64 MiB。

恢复前会核对版本、校验值、记录数和数据关联。你可以将备份恢复到当前空库，或在另一个位置生成独立 SQLite 数据库。独立数据库保留原来的使用库，可供检查或另行保存。恢复到当前空库后，AI 整理会暂停。

## 本地优先与隐私

- 收藏、推荐记录、反馈和 AI 整理结果保存在本地 SQLite；
- 平台登录信息与 AI API Key 保存在当前用户可读的本地秘密文件中，不进入 SQLite、前端状态或日志；
- macOS / Unix 下秘密目录权限为 `0700`，文件权限为 `0600`；
- 应用不会下载收藏对应的音视频；
- 只有在设置页明确同意后，才会把待整理的内容文本发送给你配置的 AI 服务；
- 不会启动对局域网开放的 Web 服务。

> [!IMPORTANT]
> 未尽目前不使用系统钥匙串，以避免个人工具频繁弹出权限确认。同一系统用户下，能够读取应用数据目录的其他程序理论上也能读取这些本地秘密，请只在可信设备上使用。

## 本地运行

### 环境要求

- macOS 13 或更新版本，使用 Xcode Command Line Tools。
- Windows 11 x64，使用 Visual Studio C++ Build Tools、Windows SDK 和 Microsoft Edge WebView2。
- Node.js 24、npm 和 Rust。持续集成使用 Rust 1.96.1。
- 见 [Tauri 2 系统依赖](https://v2.tauri.app/start/prerequisites/)。

### 启动开发版本

```bash
git clone https://github.com/BennJay44/weijin-app.git
cd weijin-app
npm install
npm run tauri -- dev
```

### 构建 macOS 应用

```bash
npm run tauri -- build
```

构建完成后可以在以下目录找到应用：

```text
apps/desktop/src-tauri/target/release/bundle/macos/未尽.app
```

### 构建 Windows x64 安装包

在 Windows x64 的 PowerShell 中运行：

```powershell
rustup target add x86_64-pc-windows-msvc
npm ci
npm run tauri -- build --target x86_64-pc-windows-msvc --bundles nsis -- --locked
```

安装包位于 `apps/desktop/src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/`。安装范围为当前用户。缺少 WebView2 时，安装程序需要联网下载运行时。该用户的数据保存在 `%APPDATA%\com.bennjay.bili-recall`。

GitHub Actions 的 Windows x64 任务检查安装、启动、SQLite、重装保留数据和卸载，并保存安装包与 SHA-256。Actions 的候选产物用于试用。用户在另一台设备上使用时，可以导入本地备份并重新登录平台。

### 配置 AI

打开应用的“设置 → AI 整理”，填写兼容 OpenAI 接口格式的：

- 服务地址；
- 模型名称；
- API Key；
- 内容发送授权。

启用后可以在同一页暂停、恢复、撤回授权或重试失败任务。撤回后停止新的内容发送，已有整理结果和本地密钥仍可保留。

## 技术架构

```text
React + TypeScript
        │
        ▼
Tauri Commands
        │
        ├── 平台只读同步
        ├── 推荐与反馈服务
        ├── 持久化低速 AI 队列
        └── SQLite + 本地秘密文件
```

- **界面**：React 19、TypeScript、Vite；
- **桌面壳层**：Tauri 2；
- **核心逻辑**：Rust；
- **存储**：SQLite migrations；
- **AI**：OpenAI-compatible HTTPS Provider；
- **原则**：桌面优先、本地优先、失败可恢复、结果可追溯。

主要目录：

```text
apps/desktop/src/                 React 界面与命令边界
apps/desktop/src-tauri/src/       Rust 领域、服务与平台适配
apps/desktop/src-tauri/migrations SQLite 数据迁移
docs/assets/                      公开演示素材
```

## 开发与验证

```bash
npm run lint
npm run typecheck
npm run test
npm run build

cargo fmt --check --manifest-path apps/desktop/src-tauri/Cargo.toml
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets --all-features -- -D warnings
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
```

## 接下来

- [ ] 用摘要、标签与 Embedding 提升旧收藏的语义召回；
- [x] 增加可搜索、可筛选的内容库；
- [x] 提供浏览器书签导出和本地备份恢复；
- [ ] 探索无字幕内容的可靠整理方案；
- [ ] 支持本地模型，进一步降低云端依赖；
- [ ] 完成 Windows x64 真机验收及公开发行；
- [ ] 完成 Linux 的构建和交互适配；
- [ ] 提供签名后的 macOS Release。

## 项目缘起

这个项目最初受到 [Karakeep](https://github.com/karakeep-app/karakeep) 的启发，和翻阅收藏夹的时候常常有“我居然很早就收藏过这么有用的视频”的惊叹和“为什么没有早点看”的惋惜。
Karakeep 解决的是“如何更好地保存和整理”，未尽想继续追问一步：

> 收藏以后，怎样让真正有价值的内容在合适的时候重新回来？

产品仍在快速迭代，欢迎通过 Issue 分享真实使用场景、平台适配问题和推荐体验。

## License

[MIT](LICENSE) © 2026 BennJay44

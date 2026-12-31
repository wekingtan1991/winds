# Winds 文档

本页是 Winds 全部文档的导航索引。首次了解项目从[什么是 Winds](start/README.md) 开始；参与开发见[开发指南](development/README.md)，模块职责见[架构](architecture/README.md)。

## 入门

- [什么是 Winds](start/README.md)：产品定位与范围
- [快速入门](start/quick-start.md)：安装与首次操作的路线，当前尚未发布
- [安装与更新](start/install.md)：安装、更新与系统要求的计划与当前状态
- [与 Windows Explorer 的对比](start/comparison.md)：计划覆盖范围与功能取舍

## 使用指南

- [使用指南](guide/README.md)：用户指南入口与覆盖的操作范围
- [文件浏览与导航](guide/file-browsing.md)：导航窗格、地址栏、面包屑与多标签页
- [文件操作](guide/file-operations.md)：新建、重命名、复制、删除与撤销
- [搜索与过滤](guide/search-filter.md)：搜索框、增量过滤与后端过滤边界
- [Quick Look 预览](guide/quick-look.md)：图片、文本与 Markdown 预览
- [文件视图与排列](guide/views.md)：图标、列表、详细信息、列视图与同屏多栏
- [选择](guide/selection.md)：单选、连选、隔选、全选、框选与反选
- [拖放](guide/drag-drop.md)：拖入、拖出、OLE 与资源管理器互拖
- [右键菜单与属性](guide/context-menu.md)：右键菜单、上下文工具栏与属性入口
- [属性与详细信息](guide/properties.md)：属性窗口与详细信息窗格
- [设置](guide/settings.md)：设置页入口与分类总览
  - [外观与主题](guide/settings/appearance.md)：深色主题、缩放与字体
  - [快捷键](guide/settings/shortcuts.md)：已记录键位与自定义范围
  - [动画](guide/settings/animation.md)：动效与性能口径
  - [数据与设置存储](guide/settings/data.md)：设置持久化与本地数据
  - [启动与后台](guide/settings/startup.md)：启动行为与后台能力范围
  - [权限](guide/settings/permissions.md)：普通权限边界与文件访问
  - [更新](guide/settings/updates.md)：更新与验签的计划
  - [导航选项](guide/settings/navigation.md)：导航相关设置项范围
  - [视图选项](guide/settings/views.md)：默认视图、排序与列选项
  - [预览选项](guide/settings/preview.md)：Quick Look 与预览窗格
- [常见问题](guide/troubleshooting.md)：使用问题与排查入口

## 开发指南

- [开发指南](development/README.md)：环境要求、常用命令、验证方式与开发流程
- [构建](development/build.md)：Cargo workspace、profile 与构建命令
- [开发环境](development/environment.md)：工具链、版本与环境坑
- [文档规范](development/docs-style.md)：受众分层、页面结构、行文、格式与检查方式
- [测试分层](development/testing.md)：L0–L4 检查分层与提交前清单
- [阶段收口真机走查清单](development/stage-walkthrough.md)：按阶段裁剪的勾选清单与结果留痕格式
- [编码规范](coding-standards.md)：Rust / Node 编码规范、架构与路径红线、性能与提交纪律
- [GPUI 开发](development/gpui.md)：界面层结构、接入前提与验证
  - [窗口探针](development/gpui/probe.md)：JSON steps 驱动与帧计时探针
  - [测试控制](development/gpui/test-controls.md)：测试实例隔离与探针控制
  - [第三方代码与补丁](development/gpui/vendor.md)：vendor 与上游补丁策略
  - [界面验证](development/gpui/verification.md)：界面样式与视觉验证方式
- [多语言](development/i18n.md)：文案源语言、文件位置与翻译规则
- [性能测量](development/performance.md)：判据、红线纪律与性能工具
  - [帧跟踪](development/performance/frame-trace.md)：帧计时口径、trace 字段与命令
  - [验证场景](development/performance/scenarios.md)：功能基线 22 个场景登记表与漂移核对
  - [规模与压力](development/performance/stress.md)：夹具规模与压力约束
  - [测量环境与对照](development/performance/vm.md)：跨环境对比原则
- [发布](development/release.md)：发布分层、流程与当前占位
- [安全](development/security.md)：日志隐私、权限边界与依赖安全
- [签名](development/signing.md)：代码签名与更新包验签的当前状态与待定事项
- [官网](development/website.md)：官网范围，当前未规划

## 架构

- [架构](architecture/README.md)：目录职责、分层边界与数据流
- [仓库骨架](architecture/repository-skeleton.md)：目标目录形态与分层纪律
- [技术栈](architecture/tech-stack.md)：语言、界面栈、脚本工具与依赖约束
- [winds-core](architecture/core.md)：核心层职责与主题划分
  - [分页与文件列表](architecture/core/listing.md)：单页上限、枚举、过滤与排序
  - [目录监视](architecture/core/watch.md)：后端归属、去抖合并、溢出降级与刷新联动
  - [文件操作](architecture/core/operations.md)：文件操作与安全约束
  - [撤销语义](architecture/core/undo.md)：Transaction 与 Undo Scope
  - [路径与标识](architecture/core/paths.md)：逻辑标识与路径边界
  - [数据契约](architecture/core/contract.md)：当前已定义的类型与常量
- [界面逻辑](architecture/view-logic.md)：纯逻辑层的职责边界
- [用例与端口](architecture/app.md)：用例编排与端口 trait
- [前端与界面](architecture/frontend.md)：GPUI 界面层模块划分
- [宿主](architecture/host.md)：窗口、平台适配与生命周期
- [平台边界](architecture/platform.md)：普通权限、平台调用与安全边界
- [非目标](architecture/out-of-scope.md)：明确不做或暂缓的能力

## 设计

- [设计原则](design/README.md)：深色主题、视觉 tokens、界面与交互基线
- [窗口与主题](design/window.md)：窗口外观、单窗格三区、地址栏与列表反馈设计
- [文件视图](design/views.md)：视图类型、列布局、响应式与排序选区规则
- [文件操作界面](design/file-operations-ui.md)：重命名状态机、删除确认、冲突、进度与撤销提示设计
- [右键菜单设计](design/context-menu.md)：自绘菜单内容模型、弹层边界与键盘隔离
- [快捷键](design/hotkey.md)：已记录键位与键盘交互边界
- [错误与跳过汇总](design/error-summary.md)：分级提醒、状态栏汇总项、详情面板、重试与不可撤销明示

## 规划与决策

- [功能基线](specs/feature-baseline.md)：功能全景、22 个场景基线与明确非目标
- [产品规格](specs/README.md)：产品规格入口
- [ADR 索引](adr/README.md)：Winds 的架构与立项决策索引及维护规约

## 协作

- [Issue tracker 约定](agents/issue-tracker.md)：Linear 与 GitHub 的分工、手动 triage、建票与评论约定
- [Linear 建库清单](agents/linear-setup.md)：照此建立工作区、标签、状态、Project 与 GitHub 侧设置
- [Triage 标签](agents/triage-labels.md)：五个 triage 角色到项目标签的映射
- [领域文档](agents/domain.md)：工程 skill 读取词汇表与 ADR 的规则

## 其他

- [术语表](../GLOSSARY.md)：术语真相源，代码、文档与测试名统一用词
- [路线图](roadmap.md)：阶段序列、阶段纪律与状态出处
- [已知问题与撞灯留痕](known-issues.md)：反面证据与已知问题的留痕

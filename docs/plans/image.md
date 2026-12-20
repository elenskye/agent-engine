# 图片引擎（站主的简报）

> 站主 2026-12-20 给的开发简报，原样收在这里。排进 1.7.0，分期和开工时核对过、和下文不一样的地方见 `1.7.0.md`（以那份为准）。

状态：已定稿（2026-12-20）。存放 agent-engine 图片能力的讨论结论，作为简报发给 Claude Code。开发优先级排在 PPT 引擎之后。开工前照 agent-engine CLAUDE.md 规则确认开发程度，在 ROADMAP.md 拟定 Phase 计划，先出设计稿与工具清单草案再写实现。

## 一句话

在 agent-engine 中新增轻量级纯本机引擎 engines/image/，零外部 API 依赖、不做 AI 生图和系统截屏，专注提供图片格式清洗与预处理、局部高清裁剪、SVG 栅格化，以及复用本机 Vision 的离线 OCR 与统一 image_find；为 Pith 知识库图片、外部 Agent 看大图，以及 word / excel / ppt 插图链路提供底层兜底。

## 一、定位与边界

- 定位：体量小、低维护、零外部付费 API 的纯本机确定性基础包，遵循 Agent Only、不调模型、不放界面、不起常驻进程、不改原文件（只交回新文件字节并标明 revises）。
- 跨引擎协同：作为 word、excel、ppt 引擎插图前的统一格式清洗器（解决 HEIC、TIFF、SVG 等格式无法直接插入 Office 文档的问题），并复用 engine-pdf 同一套 macOS Vision OCR 能力。
- 明确排除：
- 不做 AI 生图 / 改图 API 封装（专业生图直接由 Gemini、Midjourney 等平台处理，引擎不引入生图费用与合规标识复杂度）。
- 不做系统截屏 / 窗口抓取（避免引入 macOS 屏幕录制与辅助功能权限）。
- 不做 Mermaid / draw.io 等图表渲染（不引入浏览器内核或桌面端依赖）。
- 与 WonderLab 独立（WonderLab 走网页与交互组件路线，原生渲染 SVG，不依赖本引擎；仅在需要将静态 SVG 导出为 PNG 时可顺手复用 image_render_svg）。

## 二、核心能力范围

### 做

- 读信息与预处理（image_info、image_prep）
- 读取图片宽高、色彩模式、格式、EXIF 方向与元数据。
- 支持将 HEIC、TIFF、WebP、BMP 等转换为视觉模型和 Office 通用的 PNG / JPEG。
- 按 EXIF 自动转正（修正手机竖拍图方向）；按目标像素上限（长边或总像素）及体积上限缩放压缩。
- 元数据保留：转格式和缩放时默认保留并搬运 C2PA 及国标 AIGC 元数据，不悄悄清除。
- 局部高清裁剪（image_crop）
- 按像素坐标或比例裁出原分辨率局部区域，专门解决长截图、扫描件、密集图表整图缩完后小字看不清的问题。
- SVG 栅格化（image_render_svg）
- 使用纯 Rust（如 resvg）将静态 SVG 确定性渲染为高清 PNG，供 Word / PPT 插图或纯位图视觉模型使用；明确字体加载策略与静态子集边界。
- 本机离线 OCR 与统一查找（image_ocr、image_find）
- macOS 下复用 engine-pdf 同一套本机 Vision OCR，对散装图片（书页照片、白板、资料截图等）提取文字及位置框。
- 实现全引擎统一的 image_find（按 core 归一化规则查找，返回原样文字、上下文与位置框）。
- 非 macOS 环境保证可编译，调用本机 OCR 时明确返回 unsupported。

### 不做

- 不封装任何云端 AI 生图、改图或风格迁移接口。
- 不做系统截屏、窗口录制或 UI 自动化。
- 不做 Mermaid、PlantUML、draw.io 或 HTML 渲染。
- 不做图表转数据表（chart-to-table）或语义图像理解。

## 三、参考分期（1–2 期即可收完，具体由 Claude Code 开工前确认）

- Phase 1：设计与基础处理——设计稿与工具清单草案（tools/image_*.json），实现 image_info、image_prep（格式转换、EXIF 转正、缩放、C2PA / AIGC 元数据保留）、image_crop、image_render_svg。
- Phase 2：本机 OCR、统一查找与验收——抽取或复用 engine-pdf 的 macOS Vision OCR 路径，实现 image_ocr 与 image_find；补齐真实样本核对与全量检查。

## 四、验收标准

- HEIC（含竖拍 EXIF 旋转）、TIFF、WebP 及大图经 image_prep 处理后方向正确、尺寸符合上限，且原有 C2PA / AIGC 元数据完整保留。
- 密集文字长截图经 image_crop 裁出局部后保持原分辨率、区域准确。
- 静态 SVG 经 image_render_svg 渲染为 PNG 后清晰无乱码，可直接被 word / ppt 引擎插入。
- 手机拍的书页、白板和截图经 image_ocr 与 image_find 可准确提字并定位坐标框。
- agent-engine 全量检查 ./scripts/check.sh 通过；非 macOS 编译通过，本机 OCR 明确返回 unsupported。

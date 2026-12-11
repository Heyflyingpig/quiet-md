# 画板功能对齐 Excalidraw：对照矩阵

状态：**2026-12-03 审计**（任务 board-parity，分支 `feat/board-parity`）。之后每完成一块，就更新下面各表的「状态」列和第五节「进度」。

## 一、范围和方法

- **上游**：Excalidraw @ `3a317b55`（和移植钉的是同一个提交，比 0.18.0 发布版新，包含便签、套索、肘形箭头的固定线段、多边形线条等）。对照的是 `packages/excalidraw` 下的 actions、components（`App*.ts(x)`、`Actions.tsx`、`LayerUI.tsx`、各对话框和侧栏）、`packages/element` 的元素逻辑、`actions/shortcuts.ts` 和 `HelpDialog.tsx` 的快捷键表、`getContextMenuItems` 的右键菜单，以及 `data/*` 的读写和剪贴板。
- **我们**：core 在 `crates/core/src/board/`，界面在 `src/board/`（文件对照见 [whiteboard-excalidraw.md](whiteboard-excalidraw.md)）。
- **判定**：只看用户能用到的功能和行为。
  - **已有**：行为和上游一致或等价。
  - **部分**：主体有，缺表里写明的子行为。
  - **缺**：没有。
  - **行为不一致**：有，但规则或结果和上游不同（包括以前有意做的偏离，这次一并对齐，除非另有说明）。
- **外观不在对齐范围**：画布外的界面（工具栏、面板、菜单、对话框、侧栏）只对齐「有哪些功能、怎么分组、什么行为、什么快捷键」，外观一律用 `src/design/` 的组件和 Theme 语义 token。画布上的渲染风格、选区框和手柄的画法、渲染管线不动（第四节 D 表单独记外观和焦点状态）。
- 四张表由四路只读审计逐文件读代码得出，没有靠运行来判断；实现时会在对应块里实际验证。

## 二、总览

| 表 | 已有 | 部分 | 缺 | 行为不一致 |
|---|---|---|---|---|
| A. 工具与画布交互 | 43 | 15 | 32 | 7 |
| B. 动作、属性、快捷键、菜单 | 103 | 14 | 45 | 16 |
| C. 数据、互通、导出、历史、库、搜索、链接 | 27 | 12 | 23 | 12 |
| 合计 | 173 | 41 | 100 | 35 |

D 表（外围界面）另计：外观大部分已经在 09ce3edb 换成设计系统，剩下几处手写；键盘焦点基本没接；整块界面（库、搜索、命令面板、导出、链接、统计、欢迎屏、偏好子菜单、提示行、解锁 / 类型转换弹层、拖放遮罩、禅模式和查看模式）随对应功能一起做。

结论：core 的算法移植基本齐全（选择、变换、绑定、肘形箭头、吸附、历史、文字排版、裁剪、画框、流程图），缺口集中在三类：

1. **界面没接上 core 已有的东西**：多边形切换、自由画笔压感、元素链接、箭头端点文字、`zoomToFitSelectionInViewport`、复制选中的线条点、列表编号续接等。
2. **整块功能没做**：网格不画、提示、链接、W 包裹、Tab 类型转换、激光笔、油漆桶、吸管、网页嵌入、自动形状、禅模式 / 查看模式、偏好设置、统计面板、导出对话框、画布搜索、命令面板、库、表格粘贴成图表、滚动条和「回到内容」。
3. **互通有损**：我们插入的图片只存 `.assets` 路径，复制到 excalidraw.com 或导出 `.excalidraw` 后图片是空的；嵌入画板不存画布背景和网格；`lockedMultiSelections` 不读写；SVG 图片不显示。（P4 已补齐）

## 三、不做（依赖网络服务）

| 上游功能 | 位置 | 原因 |
|---|---|---|
| 协作房间（实时协作、跟随、协作者光标、`goToCollaborator`） | `excalidraw-app/collab/*`、`actionNavigate.tsx`、`live-collaboration/*` | 需要上游的协作服务器 |
| 在线分享链接（`ShareableLinkDialog`、`#json=` 链接上传） | `excalidraw-app/share/*`、`data/index.ts` 的上传部分 | 需要 excalidraw.com 的存储服务 |
| excalidraw+ 云（导出到 excalidraw+、登录、云端保存） | `excalidraw-app/components/ExportToExcalidrawPlus.tsx` 等 | 付费云服务 |
| AI：文字生成图表（TTD）、图表转代码（magic frame / Diagram to code） | `components/TTDDialog/*`、`DiagramToCodePlugin`、`MagicButton.tsx` | 需要上游的 AI 接口 |
| 公共素材库浏览和发布（libraries.excalidraw.com） | `LibraryMenuBrowseButton.tsx`、`PublishLibrary.tsx` | 网站服务；本地库照做 |
| 网页嵌入的在线内容加载 | `element/src/embeddable.ts` | 嵌入工具本身照做（链接校验、元素、占位卡片），网页内容是否加载见第六节「待决定」 |

## 四、对照矩阵

## A. 工具与画布交互：Excalidraw（3a317b5）对照 Rust 移植

范围：工具状态机、画布指针/键盘交互、视图导航、吸附/网格/绑定、画布上的光标、提示和模式。上游路径省略 `packages/` 前缀；我们的路径相对于仓库根目录。
状态说明：**已有**＝行为基本一致；**部分**＝主体有，缺少文中写明的子行为；**缺**＝没有实现；**行为不一致**＝实现了，但规则和上游不同。

### 1. 选择工具

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 单击选中（含组、锁定元素跳过） | `excalidraw/components/App.selectionTool.ts` `handleSelectionOnPointerDown`，`App.selection.ts` | `src/board/tools/selection.rs` `down`/`up`/`select_only` | 已有 | 命中、组选择、点到组内元素后清除旧选择，都按上游实现 |
| Shift 单击加选/减选 | `App.selectionTool.ts` `handleSelectionOnPointerUp` | `src/board/tools/selection.rs` `up` | 已有 | 已处理画框内子元素替换画框的情况 |
| ⌘/Ctrl 单击深选组内元素 | `App.selectionTool.ts` | `src/board/tools/selection.rs` `down`（`select_only(.., true)`） | 已有 | |
| 框选（contain 模式、⌘ 深选并禁止拖动） | `App.selectionTool.ts` `handleBoxSelectionOnPointerMove` | `src/board/tools/selection.rs` `box_select` | 已有 | `boxSelectionMode` 固定为 contain，上游也没有界面开关 |
| 框选结果只有一条线时自动进入线性编辑器 | 同上 | 同上 | 部分 | 有自动进入；框选结果只有一个带链接或嵌入元素时，上游会把 `showHyperlinkPopup` 设为 info，我们缺 |
| 拖动中按 Alt 转为套索 / 套索工具 | `excalidraw/lasso/index.ts`，`App.tsx` lasso 分支 | `src/board/tools/lasso.rs`，`crates/core/src/board/lasso.rs` | 已有 | ⌥⌘ 在元素上强制开套索也已实现 |
| 套索轨迹外观 | `excalidraw/lasso/index.ts`（`AnimatedTrail`） | `src/board/overlay.rs` | 部分 | 只画虚线路径；上游轨迹有动画、尾部渐细，松手后淡出 |
| Alt+单击在叠放元素间循环选择 | `App.selectionTool.ts` `getSelectionCycleTarget`/`canCycleSelection` | — | 缺 | 上游 alt 单击已选元素时选中其下方的元素（组内编辑时在组内循环），提示文字为 `hints.cycleSelection`；我们的 alt 单击没有效果 |
| Alt 拖动复制 | `App.duplicate.ts` `duplicateDraggedSelection` | `src/board/tools/selection.rs` `duplicate_dragged` | 部分 | 复制和原件复位已有。缺两点：①复制出的列表文字不会自动递增序号（`advanceListMarkers`/`commitDraggedDuplicates`，⌘D 已有）；②放下后不会进入复制件的文字编辑 |
| 编辑中的文字可以 Alt 拖动复制 | `App.duplicate.ts` `handOverTextEditorPress`/`hitEditedElement` | — | 缺 | 上游在编辑框内 alt 按下会结束编辑，把这次按压交给画布去拖动复制，并编辑复制件；我们点在编辑框内只会移动光标 |
| 拖动移动（Shift 锁定轴、进出画框、高亮目标画框） | `App.selectionTool.ts` `handleSelectionDragOnPointerMove`，`element/src/dragElements.ts` | `src/board/tools/selection.rs` `drag`，`crates/core/src/board/drag.rs` | 已有 | |
| 缩放（Shift 等比、Alt 以中心、图片与便签默认等比） | `App.selectionTool.ts` `maybeHandleResize`，`element/src/resizeElements.ts` | `src/board/tools/selection.rs`，`crates/core/src/board/resize.rs` | 已有 | 已实现 Alt 先超过拖动阈值才开始的处理 |
| 旋转（Shift 15° 吸附，画框不可旋转） | 同上 | 同上 | 已有 | |
| 双击进入组 / 线性编辑器 / 肘形箭头释放线段 / 裁剪 | `App.tsx` `handleCanvasDoubleClick` | `src/board/tools/selection.rs` `double_click` | 行为不一致 | 上游只在首选选择工具下处理双击，我们在 Selection、Lasso、Text 三个工具下都处理；文字工具下双击会走选择工具的逻辑 |
| 键盘方向键微移（1/5 px、网格步长） | `App.tsx` `onKeyDown` isArrowKey 分支 | `src/board/keys.rs` `nudge` | 部分 | 步长和移动范围一致。缺：方向键松开后对选中箭头执行 `bindOrUnbindBindingElements`（`onKeyUp`）。另外每按一次就是一个撤销步骤（`Immediately`），上游一直按住只算一个撤销步骤 |
| 线性编辑器（点拖动、中点加点、Shift 多选点、框选点、删点） | `element/src/linearElementEditor.ts` | `crates/core/src/board/linear.rs`，`src/board/tools/selection.rs` | 已有 | |
| 箭头标签拖动（沿箭头滑动） | `App.arrowText.ts` `maybeDragLabel`/`isBoundTextGrabbable` | `src/board/tools/selection.rs` `bound_text_grabbable` | 已有 | |
| 焦点（focus point）拖动 | `element/src/binding.ts` `handleFocusPoint*` | `src/board/tools/selection.rs` | 部分 | 交互已有；`src/board/overlay.rs` 不画焦点指示圆和连接线（上游 `renderFocusPointIndicator`） |
| 从工具栏拖出元素到画布（便签） | `App.toolDrag.ts` `DRAGGABLE_TOOLS` | — | 缺 | 上游可以把便签按钮直接拖到画布：显示半透明预览，放下后进入编辑 |

### 2. 视图导航（平移、缩放）

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 抓手工具（H，再按切回） | `App.pan.ts`，`components/Tools.tsx`（`toggle`） | `src/board/canvas.rs` `down`，`src/board/keys.rs` | 已有 | |
| 按住空格拖动平移 | `App.pan.ts` `setSpaceHeld` | `src/board/canvas.rs`（`me.space`） | 已有 | |
| 中键拖动平移 | `App.pan.ts` `start` | `src/board/canvas.rs` `down` | 已有 | |
| 右键拖动平移（超过 5px 算平移，否则松开时弹出菜单） | `App.pan.ts` `SECONDARY_BUTTON_PAN_THRESHOLD`/`consumesContextMenuEvent` | `src/board/canvas.rs` `right_down` | 缺 | 我们右键按下立即弹出菜单，拖动不会平移 |
| 触控板双指平移 / 普通滚轮平移 | `App.wheel.ts` `handle` | `src/board/canvas.rs` `wheel` | 已有 | |
| ⌘/Ctrl+滚轮缩放（上游曲线） | `App.wheel.ts` `zoomBy` | `src/board/canvas.rs` `wheel` | 已有 | |
| Shift+滚轮横向平移、⌘+Shift+滚轮纵向平移 | `App.wheel.ts` | `src/board/canvas.rs` `wheel` | 行为不一致 | 我们按着 ⌘ 时一律缩放，⌘+Shift 不会纵向平移；Shift 只在 dx==0 时把 dy 当作横向，上游取 `deltaY \|\| deltaX`；只有水平分量的 ⌘ 滚轮在上游是平移，我们这里什么都不做 |
| 按住中键滚动滚轮时缩放 | `App.wheel.ts`（`WHEEL_BUTTON_MASK`） | — | 缺 | 平移进行中我们的捕获层仍然接收滚轮并平移；上游此时忽略滚轮，只有中键按住才缩放 |
| 输入设备设为鼠标后滚轮直接缩放 | `App.wheel.ts`（`resolveInputDevice`），`appState.inputDevice` | — | 缺 | 默认 auto 视作触控板，行为与我们相同；缺切换到鼠标模式的设置 |
| 触控板捏合缩放 | `App.wheel.ts`（ctrl+wheel） | `src/board/canvas.rs` `pinch`（GPUI PinchEvent） | 已有 | |
| 触摸屏双指平移/缩放、长按菜单 | `excalidraw/gesture.ts`，`App.tsx` touch 分支 | — | 缺 | GPUI 不提供触摸事件；桌面端可以接受 |
| PageUp/PageDown 等翻页键滚动画布 | `App.tsx` `maybeHandlePageScrollKeyDown` | — | 缺 | |
| 画布滚动条（显示与拖动） | `renderer/interactiveScene.ts` `renderScrollbars`，`App.tsx` `handleDraggingScrollBar` | — | 缺 | |
| 「回到内容」按钮 | `components/LayerUI.tsx`（`scrollBackToContent`） | — | 缺 | 内容全部离开视口时，上游会显示这个按钮 |
| 视口约束、回弹与动画 | `App.viewport.ts`（`scrollConstraints`、`snapBack`、`animate`） | `crates/core/src/board/viewport.rs` | 部分 | 只有基础缩放/适配；缺 scrollConstraints、回弹和平滑缩放动画。宿主不设约束时影响不大 |

### 3. 形状、箭头、线、自由绘制

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 矩形/菱形/椭圆（Shift 正方形、Alt 以中心、网格、加入画框） | `App.tsx` `createGenericElementOnPointerDown`/`maybeDragNewGenericElement` | `src/board/tools/shape.rs` | 已有 | 单击（尺寸过小）不留下元素，与上游一致 |
| 新建形状时起点吸附（悬停时显示吸附线） | `App.tsx` `getSnapLinesAtPointer`/`originSnapOffset`，`excalidraw/snapping.ts` | `src/board/canvas.rs` `hover`（没有调用） | 缺 | 核心已有 `get_snap_lines_at_pointer`，但悬停时没有调用，起点不会吸附到其它元素 |
| 箭头：尖角/曲线/肘形 | `App.tsx` `handleLinearElementOnPointerDown` | `src/board/tools/linear.rs` | 已有 | |
| 箭头工具下再按 A 循环切换箭头类型 | `App.tsx` `onKeyDown`（`nextArrowType`） | `src/board/keys.rs` `key_down` | 缺 | 上游按 sharp→round→elbow 循环，并显示光标提示（`cursorHints.onArrowTypeCycled`）；我们再按 A 只会重新选中箭头工具 |
| 多点点击模式（Enter/Esc 结束、点最后一点结束、闭环） | `App.tsx` multiElement 分支，`actions/actionFinalize.tsx` | `src/board/tools/linear.rs` | 已有 | |
| 绑定到形状（悬停高亮、中点吸附、Alt 绑在内部、⌘ 临时关闭） | `element/src/binding.ts`，`App.tsx` | `src/board/tools/linear.rs`，`src/board/canvas.rs` `on_modifiers_changed` | 已有 | |
| 关系型（cardinality）箭头头部 | `element/src/arrowheads.ts`，`element/src/shape.ts` | `crates/core/src/board/shape.rs`，`src/board/chrome/properties.rs` | 已有 | 六种 cardinality 都有 |
| 箭头标签（双击箭头、文字工具点击） | `App.text.ts`，`App.textTool.ts` | `src/board/tools/selection.rs` `double_click`，`src/board/tools/text.rs` | 已有 | |
| 箭头端点文字（文字工具点在空闲端点上） | `App.arrowText.ts` `getBindableEndpointAtPosition`/`bindText`/`maybeDragNewText`，`element/src/arrowEndpointText.ts` | `crates/core/src/board/arrow_text.rs`（只有核心） | 缺 | 核心算法已经移植，应用层的手势（目标判断、创建、拖动）没有接上 |
| 线条：闭合成多边形（画到起点自动闭合） | `element/src/linearElementEditor.ts`，`actionFinalize.tsx` | `crates/core/src/board/linear.rs`，`src/board/tools/linear.rs` | 已有 | |
| 线条：多边形切换（togglePolygon） | `actions/actionLinearEditor.tsx` `actionTogglePolygon` | — | 缺 | 缺属性面板按钮和动作；关闭多边形时还要把背景设为 transparent。核心已有 `toggle_line_polygon_state` |
| 自由绘制（模拟压感、加入画框、点成点） | `App.tsx` `handleFreeDrawElementOnPointerDown` | `src/board/tools/freedraw.rs` | 已有 | |
| 自由绘制：真实笔压 | 同上（`event.pressure`、`pressures`、`DEFAULT_STROKE_STREAMLINE_PRECISE`） | `src/board/tools/freedraw.rs` | 缺 | 总是 `simulatePressure`；没有读取笔或 Force Touch 的压力 |
| 自动形状工具（手绘后识别成形状，Shift+X） | `App.drawshape.ts`，`excalidraw/drawShapeTrail.ts`，`element/src/convertToShape.ts` | — | 缺 | |
| 转换元素类型（Tab 弹窗、形状互换） | `components/ConvertElementTypePopup.tsx`，`actions/actionToggleShapeSwitch.tsx`，`App.tsx` Tab 分支 | — | 缺 | 矩形、菱形、椭圆可以互换；线、尖角箭头、曲线箭头、肘形箭头可以互换（含 `convertLineToElbow`），Tab/Shift+Tab 循环 |
| 流程图快捷创建（⌘+方向键）与 Alt+方向键导航 | `App.flowchart.ts`，`element/src/flowchart.ts` | `src/board/tools/flowchart.rs` | 部分 | 创建、提交、取消和导航都已实现；缺 `revealIfHidden`：新节点或导航目标在视口外时，视图不会自动滚过去 |

### 4. 文本

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 文字工具单击创建、拖宽成固定宽度（自动换行） | `App.textTool.ts`，`element/src/textWrapping.ts` | `src/board/tools/text.rs` `down`/`drag` | 已有 | |
| 文字工具点到空容器中心时添加标签 | `App.textTool.ts`（`pending`：按下时只做准备，松开时才提交；拖动超过阈值改为自由文本） | `src/board/tools/text.rs` `down` | 行为不一致 | 我们按下就立即开始编辑标签，不能拖出自由文本；上游等到松开才决定，避免先绑定并撑大容器 |
| 文字工具悬停提示（文字虚线框、容器描边、箭头锚点） | `renderer/interactiveScene.ts` `renderTextToolHover`，`App.textTool.ts` `updateHover` | `src/board/tools/text.rs` `hover_cursor`（只改光标） | 缺 | 只切换 IBeam 或手形光标，画布上不画任何提示 |
| 查找可放文字的容器 | `App.text.ts` `getTextBindableContainerAtPosition` | `src/board/tools/selection.rs` `text_container_at` | 行为不一致 | 上游跳过画框，穿过透明容器继续查找（遇到不透明元素或箭头才停），在中心吸附范围内取面积最小的容器；我们取第一个包围盒命中的元素，它不是容器就返回 None |
| 双击或 Enter 编辑文本、编辑容器内文字 | `App.tsx` `handleCanvasDoubleClick`，`App.text.ts` `startTextEditing` | `src/board/tools/selection.rs` `double_click`，`src/board/keys.rs` `enter` | 已有 | |
| 单击已选中的单个文本直接编辑 | `App.tsx` pointer up | `src/board/tools/selection.rs` `up` | 已有 | |
| 编辑器：Esc/⌘Enter 提交、点击外部提交、Tab/⇧Tab 缩进 | `wysiwyg/textWysiwyg.tsx` | `src/board/text_editor.rs` | 已有 | |
| 编辑器：⌘[ / ⌘] 缩进、⌘± / ⌘0 以光标为中心缩放、⌘⇧< > 字号 | `wysiwyg/textWysiwyg.tsx` `onkeydown` | `src/board/keys.rs`（绑定在 `Board && !TextField`） | 缺 | 编辑文字时这些快捷键不起作用 |
| 编辑器：旋转文本 | `wysiwyg/textWysiwyg.tsx`（CSS rotate） | `src/board/text_editor.rs` | 部分 | GPUI 无法旋转输入框，旋转文本只能正着编辑 |
| 自动调整宽度（autoResize）及其画布手柄 | `excalidraw/textAutoResizeHandle.ts`，`App.text.ts` `handleTextAutoResizeHandlePointerDown`，`interactiveScene.ts` `renderResetAutoResizeHandle` | `crates/core/src/board/actions/text.rs`（右键菜单动作） | 部分 | 右键菜单动作已有；缺选中固定宽度文本时右侧的「恢复自动宽度」手柄（绘制、命中、悬停光标） |
| 文本容器、形状内绑定文字、便签字号自适应 | `element/src/textElement.ts`，`element/src/stickyNote.ts` | `crates/core/src/board/text.rs`，`crates/core/src/board/sticky.rs` | 已有 | |
| W 键切换包裹（绑定、放入容器、拆出、包进或移出画框，可往返） | `App.wrap.ts` `AppWrap.toggle`，`actions/actionToggleWrap.ts` | `src/board/run.rs` `bound_text`，`src/board/chrome/context_menu.rs` | 部分 | 右键菜单有分开的绑定、放入容器、创建画框；缺 W 快捷键、一次 toggle 中「拆出容器后删除容器」以及「再按一次恢复原容器」 |

### 5. 其它工具

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 图片工具：选择文件后插入到视口中心并按网格排列 | `App.tsx` `onImageToolbarButtonClick`/`insertImages` | `src/board/tools/image.rs` | 部分 | 流程一致。差异：没有上游插入前按 `maxWidthOrHeight` 缩小图片、按 `maxFileSizeBytes` 拒绝的处理；选择框不限制图片扩展名 |
| 拖放文件或图片到画布 | `App.tsx` `handleAppOnDrop` | `src/board/tools/image.rs` `drop_files` | 部分 | 支持图片和 .excalidraw；不支持拖入文本或 URL（上游会生成文本或 embeddable），不支持素材库项 |
| 粘贴图片 | `App.clipboard.ts` | `src/board/run.rs` `paste` | 已有 | |
| 图片裁剪编辑器（双击或 Enter、手柄裁剪、拖动裁剪区域、双击手柄取消该侧裁剪） | `App.selectionTool.ts` `maybeHandleCrop`，`actions/actionCropEditor.tsx` | `src/board/tools/crop.rs`，`crates/core/src/board/crop.rs` | 已有 | |
| 橡皮擦（轨迹、待擦元素变淡、Alt 恢复、单击擦除） | `excalidraw/eraser/index.ts`，`App.tsx` `handleEraser`/`eraseElements` | `src/board/tools/eraser.rs`，`crates/core/src/board/eraser.rs` | 已有 | |
| 橡皮擦轨迹外观与光标 | `eraser/index.ts`（AnimatedTrail），`App.cursor.ts` `applyEraser` | `src/board/overlay.rs`，`src/board/canvas.rs` `hover` | 部分 | 轨迹是不会淡出的 5px 直线；光标是十字，上游是圆形橡皮预览 |
| 笔的橡皮端临时切换到橡皮擦 | `App.tsx`（`POINTER_BUTTON.ERASER`） | — | 缺 | 依赖手写笔事件，GPUI 暂不支持 |
| 激光笔（K） | `excalidraw/laserTrails.ts`，`excalidraw/animatedTrail.ts`，`App.tsx` laser 分支 | — | 缺 | 渐隐轨迹和专用光标都没有 |
| 画框工具（创建时收入其中的元素、改名、裁切显示） | `App.tsx` `createFrameElementOnPointerDown`，`element/src/frame.ts` | `src/board/tools/shape.rs`，`src/board/frame_name.rs` | 已有 | magic frame 不需要 |
| 网页嵌入（embeddable）工具与交互 | `App.tsx` embeddable/iframe 分支，`components/ElementCanvasButtons.tsx` | `crates/core/src/board/display.rs`（只做数据和渲染） | 缺 | 没有工具、粘贴或拖入 URL 生成、双击激活和链接验证 |
| 便签（单击默认尺寸、拖动正方形、创建后编辑） | `App.tsx`，`element/src/stickyNote.ts` | `src/board/tools/shape.rs` `up` | 已有 | |
| 油漆桶（B，点击填充背景、再按 B 循环颜色、Alt 吸管） | `App.bucketFill.ts` | — | 缺 | 包括专用光标 `createBucketFillCursorDataURL` |
| 吸管（I、Shift+S、Shift+G） | `App.tsx` `openEyeDropper`，`components/EyeDropper.tsx` | — | 缺 | |

### 6. 工具切换与快捷键

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 工具字母和数字快捷键 | `components/Tools.tsx` `TOOLS`/`findShapeByKey` | `src/board/action.rs` `Tool::shortcut`，`src/board/keys.rs` `key_down` | 部分 | 缺 X（自由绘制的别名）、Shift+X（自动形状）、K（激光）、B（油漆桶）；CapsLock 大写字母时 `findShapeByKey` 不区分大小写，我们是否也不区分没有核实 |
| 工具锁定（Q 键或按钮，绘制后保持工具） | `App.tsx` `toggleLock` | `src/board/run.rs` `ToggleToolLock`，`src/board/tools/mod.rs` `tool_done` | 行为不一致 | 上游解锁时切回首选选择工具，我们解锁后仍留在当前工具 |
| 抓手和橡皮擦再按一次切回上一个工具 | `Tools.tsx`（`toggle`） | `src/board/keys.rs` | 已有 | |
| Esc 逐层退出（流程图、裁剪、菜单、线编辑、选择、工具） | `App.tsx` `onKeyDown` | `src/board/keys.rs` `escape` | 已有 | 最后一层会关闭画板（文档集成） |

### 7. 吸附、网格、绑定

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 对象吸附（点、间距，拖动、缩放、新建时），Alt+S 开关，⌘ 临时反转 | `excalidraw/snapping.ts` | `crates/core/src/board/snapping.rs`，`src/board/tools/*.rs`，`src/board/overlay.rs` | 已有 | 悬停时的起点吸附见第 3 节 |
| 中点吸附开关 | `actions/actionToggleMidpointSnapping.tsx` | `src/board/run.rs`，`src/board/chrome/context_menu.rs` | 已有 | |
| 网格吸附（⌘' 开关、⌘ 临时关闭、方向键按网格步长移动） | `App.tsx` `getEffectiveGridSize` | `src/board/canvas.rs` `grid`，`crates/core/src/board/linear.rs` | 已有 | |
| 网格渲染（细线加每 gridStep 一条粗线） | `renderer/staticScene.ts` `strokeGrid` | — | 缺 | `src/board/render.rs`、`src/board/render_vello.rs` 和 `crates/core/src/board/display.rs` 都不画网格，打开网格模式后画布上看不到网格 |
| 箭头绑定开关、⌘ 临时关闭 | `actions/actionToggleArrowBinding.tsx`，`App.tsx` `onKeyDown`/`onKeyUp` | `src/board/run.rs`，`src/board/canvas.rs` | 已有 | |
| 移动元素后肘形箭头重新布线、重新绑定 | `App.tsx` pointer up，`element/src/binding.ts` | `src/board/tools/selection.rs` `up` | 已有 | 方向键移动后不会重新绑定，见第 1 节 |

### 8. 画布上的链接、锁定、光标、提示和模式

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 元素链接图标（画在元素右上角、点击打开、悬停预览） | `element/src/renderElement.ts` link icon，`App.tsx` `getElementLinkAtPosition`/`handleElementLinkClick`，`components/hyperlink/` | — | 缺 | `link` 字段在读写时保留，但画布上没有图标、点击和弹窗 |
| 链接编辑（⌘K）和链接到元素 | `actions/actionLink.tsx`，`actions/actionElementLink.ts` | — | 缺 | |
| 锁定元素不能被选中或拖动 | `App.selectionTool.ts` | `src/board/tools/selection.rs` | 已有 | |
| 单击锁定元素后显示解锁按钮 | `App.tsx` pointer up（设置 `activeLockedId`），`components/UnlockPopup.tsx` | `src/board/tools/selection.rs`（只做清除） | 缺 | 单击锁定元素不会设置 `active_locked_id`，也没有画布上的解锁浮钮 |
| 光标：工具十字、抓手 grab/grabbing、文字 IBeam、缩放手柄方向 | `App.cursor.ts`，`element/src/resizeTest.ts` | `src/board/canvas.rs` `cursor`/`hover`，`src/board/tools/selection.rs` `hover` | 部分 | 基础映射一致；其它差异见下面两行 |
| 光标：悬停元素或选区时显示 move | `App.tsx` `handleCanvasPointerMove`（`CURSOR_TYPE.MOVE`） | `src/board/tools/selection.rs` `hover` | 行为不一致 | 我们一律显示箭头。上游显示 move，已绑定的肘形箭头除外 |
| 光标：旋转手柄 | `element/src/resizeTest.ts`（rotation → grab） | `src/board/tools/selection.rs` `hover` | 行为不一致 | 我们显示 PointingHand，上游显示 grab |
| 提示栏（HintViewer） | `components/HintViewer.tsx` | — | 缺 | 一条都没有。上游根据工具和状态显示：arrowTool、linearElementMulti、lockAngle、resize、rotate、text_selected、lineEditor_*、eraserRevert、canvasPanning、createFlowchart、cycleSelection、deepBoxSelect、enterCropEditor 等，并有 `actionToggleShowHints` 开关 |
| 光标旁提示（CursorHint） | `components/CursorHint.tsx`，`App.tsx` `cursorHints` | — | 缺 | 例如切换箭头类型、按快捷键选中线或箭头工具时，光标旁短暂显示的提示 |
| 只读模式（Alt+R） | `actions/actionToggleViewMode.tsx`，`App.pan.ts`（只读时任意键拖动都平移） | — | 缺 | |
| 禅模式（Alt+Z） | `actions/actionToggleZenMode.tsx` | — | 缺 | |
| 暗色模式画布 | `renderer/staticScene.ts`（`applyDarkModeFilter`），`interactiveScene.ts` `getThemedColor` | `src/board/render.rs` `color`，`src/board/overlay.rs` `themed` | 已有 | 跟随应用主题；画板内没有切换开关（设计如此） |

## B：动作、元素属性、快捷键、右键菜单、主菜单（对照 Excalidraw @ 3a317b5）

范围：上游 `packages/excalidraw/actions/*`、`components/Actions.tsx` + `components/shapeActionPredicates.ts`、`components/ColorPicker/*`、`actions/shortcuts.ts` + 各 action 的 `keyTest` + `components/App.tsx` `onKeyDown`、`components/HelpDialog.tsx`、`App.tsx` `getContextMenuItems`、`components/main-menu/DefaultItems.tsx` + `LayerUI.tsx` `DefaultMainMenu`（以及 `excalidraw-app/components/AppMainMenu.tsx`）。
我们：`crates/core/src/board/actions.rs` + `crates/core/src/board/actions/*`、`src/board/action.rs`（`BoardAction`）、`src/board/run.rs`、`src/board/keys.rs`、`src/board/chrome/{properties,color_picker,colors,context_menu,menu,help,controls}.rs`。
只读审计，未编译、未运行；结论来自读代码。

状态：已有 / 部分 / 缺 / 行为不一致。网络相关的单独列在文末「不做（网络）」。

---

### 1. 动作（上游每个 `name:`）

#### 1.1 编辑、剪贴板、历史

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| undo | `actions/actionHistory.tsx` | `src/board/run.rs` `history()`；`keys.rs` ⌘Z；`chrome/controls.rs` | 已有 | 拖动中、文本编辑中、多点线条绘制中不撤销 |
| redo | `actions/actionHistory.tsx` | 同上；⇧⌘Z / ⌘Y | 已有 | |
| copy | `actions/actionClipboard.tsx` | `run.rs` `copy()` | 已有 | `excalidraw/clipboard` JSON |
| paste | `actions/actionClipboard.tsx` + `App.clipboard.ts` | `run.rs` `paste()` | 已有 | 不支持表格转图表、Mermaid；未识别的 SVG 按文本粘贴（见设计文档） |
| cut | `actions/actionClipboard.tsx` | `run.rs` Cut = copy + `action_delete_selected` | 已有 | |
| copyAsSvg | `actions/actionClipboard.tsx` | `run.rs` `copy_picture(false)` | 已有 | 我们额外嵌入场景 |
| copyAsPng | `actions/actionClipboard.tsx` | `run.rs` `copy_picture(true)` | 部分 | 动作和右键菜单都有，但 **⇧⌥C 没有绑定**（`keys.rs` 里没有），右键菜单却显示了这个快捷键 |
| copyText | `actions/actionClipboard.tsx` | `run.rs` CopyText | 已有 | |
| copyStyles | `actions/actionStyles.ts` | `core actions/styles.rs` `action_copy_styles`；`run.rs` | 行为不一致 | 没有「已复制样式」toast（上游 `toast.copyStyles`）；复制的样式存在每个 `BoardView` 里，上游是模块级全局，可跨画板粘贴 |
| pasteStyles | `actions/actionStyles.ts` | `core actions/styles.rs` `action_paste_styles` | 已有 | 便签墨色同步、圆角类型回退都照搬了 |
| selectAll | `actions/actionSelectAll.ts` | `core actions/select.rs` | 已有 | |
| deselect | `actions/actionDeselect.ts` | `core actions/select.rs`；`keys.rs` `escape()` | 已有 | 什么都没选、在选择工具时按 Esc 会额外关闭画板（有意为之） |
| deleteSelectedElements | `actions/actionDeleteSelected.tsx` | `core actions/delete.rs`；`keys.rs` `delete()` | 行为不一致 | 编辑线条时删除选中的点：上游删除后选中前一个点（`[i-1]` 或 `[0]`），我们是 `selected_points_indices: None`（`keys.rs` `delete()`） |
| duplicateSelection | `actions/actionDuplicateSelection.tsx` | `core actions/duplicate.rs`；`run.rs` | 行为不一致 | ① 编辑线条时 ⌘D 上游复制选中的点（`LinearElementEditor.duplicateSelectedPoints`），我们的 core 直接返回无变化，app 也没补上（`core linear.rs:503` 有 `duplicate_selected_points` 但没人调用）；② 上游复制后执行 `app.duplicate.advanceListMarkers`，我们 `src/board` 里没有调用 `list_marker::advance_duplicated_list_markers`；③ 上游拖动中不执行，我们没检查 |
| finalize | `actions/actionFinalize.tsx` | `keys.rs` `escape()` / `enter()`、`tools/linear.rs` `finalize` | 已有 | 分散在 app 里实现 |

#### 1.2 排列、分组、对齐、翻转、锁定

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| group / ungroup | `actions/actionGroup.tsx` | `core actions/group.rs` | 已有 | ⌘G / ⇧⌘G、面板、右键菜单都有 |
| sendBackward / bringForward / sendToBack / bringToFront | `actions/actionZindex.tsx` | `core actions/zindex.rs` | 已有 | 快捷键按平台区分，和上游一致 |
| alignTop/Bottom/Left/Right | `actions/actionAlign.tsx` | `core actions/align.rs` | 已有 | ⇧⌘方向键 |
| alignVerticallyCentered / alignHorizontallyCentered | `actions/actionAlign.tsx` | `core actions/align.rs` | 已有 | 只在面板上（上游也没有快捷键） |
| distributeHorizontally / distributeVertically | `actions/actionDistribute.tsx` | `core actions/align.rs` | 部分 | **⌥H / ⌥V 没有绑定**，面板提示却显示了这两个快捷键（`properties.rs:629-630`） |
| flipHorizontal / flipVertical | `actions/actionFlip.ts` | `core actions/flip.rs` | 已有 | ⇧H / ⇧V |
| toggleElementLock | `actions/actionElementLock.ts` | `core actions/lock.rs` | 已有 | 包括多选临时组和 `activeLockedId` |
| unlockAllElements | `actions/actionElementLock.ts` | `core actions/lock.rs` | 已有 | 画布右键菜单 |
| selectAllElementsInFrame | `actions/actionFrame.ts` | `core actions/frame.rs` | 已有 | |
| removeAllElementsFromFrame | `actions/actionFrame.ts` | `core actions/frame.rs` | 已有 | |
| wrapSelectionInFrame | `actions/actionFrame.ts` | `core actions/frame.rs` | 行为不一致 | core 能解除画框，但右键菜单标签固定为「用选中的元素创建画框」；上游在 `getFrameToUnwrap` 命中时显示 `labels.removeFrame`（「移除画框」） |
| updateFrameRendering | `actions/actionFrame.ts` | `core actions/frame.rs` `action_update_frame_rendering` | 已有 | 上游也没有 UI，只给宿主 API 用 |
| toggleWrap（W：绑定文本、包进容器、解除容器、包进画框、解除画框的统一切换） | `actions/actionToggleWrap.ts` + `components/App.wrap.ts` | 缺；零件在 `src/board/run.rs` `bound_text()`、`core actions/frame.rs` `get_frame_to_unwrap` / `unwrap_frame` / `wrap_in_frame` | 缺 | 缺 W 键、优先级判断（文本+容器→绑定；文本→容器；带标签容器→解除容器并把箭头改绑到文本；画框→解除；其它→包进画框），以及「刚解除的容器再按一次能还原」（`rewrap`） |

#### 1.3 文本与绑定文本

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| unbindText / bindText / wrapTextInContainer | `actions/actionBoundText.tsx` | `run.rs` `bound_text()`、`core text.rs` | 已有 | 右键菜单 |
| autoResize | `actions/actionTextAutoResize.ts` | `core actions/text.rs` | 已有 | 右键菜单 |
| changeFontSize | `actions/actionProperties.tsx` | `core actions/properties.rs` | 行为不一致 | 动作本身一致；面板显示的值用的是 `t.font_size`（`properties.rs:485`），上游用 `getBaseFontSize`：便签字号被自动缩小时，上游仍然高亮原档位，我们什么都不高亮 |
| increaseFontSize / decreaseFontSize | `actions/actionProperties.tsx` | `run.rs` `font_step`；⇧⌘> / ⇧⌘< | 已有 | |
| changeFontFamily | `actions/actionProperties.tsx` | `core`；`properties.rs` `font_picker` | 部分 | 搜索、悬停预览、方向键都有；不能拖动字体到常用位 |
| changeTextAlign / changeVerticalAlign | `actions/actionProperties.tsx` | `core`；面板 | 已有 | |

#### 1.4 样式属性

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| changeStrokeColor / changeBackgroundColor | `actions/actionProperties.tsx`、`actions/colorTargets.ts` | `core actions/properties.rs` | 已有 | 便签墨色、线条闭合成多边形都照搬了 |
| changeBucketFillBackgroundColor | `actions/actionProperties.tsx` | 缺 | 缺 | 依赖油漆桶工具（没移植） |
| changeFillStyle | 同上 | core + 面板 | 已有 | ⌥ 点斜线切换为之字形也有 |
| changeStrokeWidth | 同上 | core + 面板 | 已有 | 按 key 存，自由画笔用自己的宽度 |
| changeSloppiness | 同上 | core + 面板 | 已有 | |
| changeFreedrawMode（压感：恒定 / 可变） | 同上 | `core actions/properties.rs` `action_change_freedraw_mode` | 部分 | 只有 core；没有 `BoardAction`，也没有面板控件 |
| changeStrokeStyle | 同上 | core + 面板 | 已有 | |
| changeOpacity | 同上 | core + 面板滑块 | 已有 | 每次拖动记一步撤销 |
| changeRoundness | 同上 | core + 面板 | 行为不一致 | 面板显示的值没有处理旧版圆角（上游 `hasLegacyRoundness` 时显示为混合值）；「边角」一栏里缺 `togglePolygon` 按钮 |
| changeArrowhead | 同上 | core + 面板 | 部分 | 动作一致（肘形箭头会重新计算路径）；选择器的字母键没实现，基数类的 x / c / v 也没显示（见 §2） |
| changeArrowType | 同上 | core + 面板 | 已有 | 转为肘形箭头时重新锚定绑定，和上游一致 |
| changeArrowProperties | 同上 | — | 已有（不需要） | 只是紧凑布局里的容器，perform 返回 false |

#### 1.5 线条

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| toggleLinearEditor | `actions/actionLinearEditor.tsx` | `run.rs`；面板；右键菜单；Enter / ⌘Enter | 行为不一致 | 上游的 predicate 要求 `!isEditing`，所以编辑时菜单项隐藏；我们编辑中也显示（`context_menu.rs` `(single_linear && !editing_line) \|\| editing_line`） |
| togglePolygon | `actions/actionLinearEditor.tsx`（入口：`actionProperties.tsx` 的「边角」栏、命令面板） | `core linear.rs` `can_toggle_polygon` / `toggle_polygon` | 部分 | 只有 core；缺 `BoardAction` 和「边角」栏里的切换按钮（选中的都是多边形时才显示，用来「断开多边形」） |
| toggleShapeSwitch（Tab / ⇧Tab 切换元素类型弹窗） | `actions/actionToggleShapeSwitch.tsx`、`components/ConvertElementTypePopup.tsx` | 缺 | 缺 | 矩形↔菱形↔椭圆、线条↔箭头类型互换 |

#### 1.6 视图与画布

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| changeViewBackgroundColor | `actions/actionCanvas.tsx` | core + 主菜单 | 已有 | |
| clearCanvas | `actions/actionCanvas.tsx` | core；主菜单 + 确认框；⌘⌫ | 已有 | |
| zoomIn / zoomOut / resetZoom | `actions/actionCanvas.tsx` | `src/board/mod.rs` `zoom_in` 等；`controls.rs` | 已有 | ⌘= ⌘- ⌘0、⇧= ⇧- ⇧0 |
| zoomToFit | `actions/actionCanvas.tsx` | `mod.rs` `zoom_to_fit` | 已有 | ⇧1 |
| zoomToFitSelectionInViewport（⇧2，最多缩放到 100%） | `actions/actionCanvas.tsx` | core 有 `action_zoom_to_fit_selection_in_viewport`，但没人调用 | 行为不一致 | **⇧2 实际调用的是 `action_zoom_to_fit_selection`**（Contain，会放大超过 100%），见 `run.rs:31-32` |
| zoomToFitSelection（⇧3） | `actions/actionCanvas.tsx` | core 有 | 缺 | 没有绑定 ⇧3 |
| toggleTheme | `actions/actionCanvas.tsx` | — | 缺 | 有意省略，跟随应用主题 |
| gridMode | `actions/actionToggleGridMode.tsx` | `run.rs` ToggleGrid | 已有 | 打开时关闭对象吸附，和上游一致 |
| objectsSnapMode | `actions/actionToggleObjectsSnapMode.tsx` | `run.rs` ToggleSnap | 已有 | |
| arrowBinding | `actions/actionToggleArrowBinding.tsx` | `run.rs` | 已有 | 画布右键菜单 |
| midpointSnapping | `actions/actionToggleMidpointSnapping.tsx` | `run.rs` | 已有 | 画布右键菜单 |
| showHints | `actions/actionToggleShowHints.tsx` | 缺 | 缺 | 没有关闭提示的开关（上游在偏好设置里） |
| zenMode | `actions/actionToggleZenMode.tsx` | 缺 | 缺 | 有意省略 |
| viewMode | `actions/actionToggleViewMode.tsx` | 缺 | 缺 | 有意省略 |
| minimap | `actions/actionToggleMinimap.tsx` | 缺 | 缺 | 有意省略 |
| stats（元素属性面板：x / y / 宽 / 高 / 角度 / 字号） | `actions/actionToggleStats.tsx`、`components/Stats/*` | 缺 | 缺 | |
| searchMenu | `actions/actionToggleSearchMenu.ts` | 缺 | 缺 | 画布内搜索 |
| toolLock（Q） | `App.tsx` `toggleLock` | `run.rs` ToggleToolLock；`keys.rs` Q；工具栏 | 行为不一致 | 上游解锁时会切回首选的选择工具（`preferredSelectionTool`），我们只翻转 `locked`。`run.rs:131` 的注释说法和代码对不上 |
| toggleShortcuts / help | `actions/actionMenu.tsx` | `run.rs` ShowHelp；`?` | 已有 | |

#### 1.7 导出、文件、库、链接

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| loadScene（⌘O） | `actions/actionExport.tsx` | 应用层打开文档 | 部分 | 画板里没有入口，独立 `.excalidraw` 文件按文档打开 |
| saveToActiveFile / saveFileToDisk（⌘S / ⇧⌘S） | `actions/actionExport.tsx` | 应用自动保存 | 部分 | 画板里没有「另存为 .excalidraw」 |
| changeProjectName / changeExportScale / changeExportBackground / changeExportEmbedScene / exportWithDarkMode | `actions/actionExport.tsx` | 有 | 有 | P5：图片导出对话框（⇧⌘E，`src/board/chrome/export.rs`），选项在一次运行里记住 |
| addToLibrary | `actions/actionAddToLibrary.ts` | 缺 | 缺 | 本地库面板没移植（浏览在线库属于网络功能） |
| hyperlink（⌘K、链接弹窗、元素上的链接图标） | `actions/actionLink.tsx`、`components/hyperlink/*` | `core actions/text.rs` `action_set_link` | 部分 | 只有 core；缺快捷键、面板按钮、右键菜单项、编辑弹窗和图标 |
| copyElementLink / linkToElement / elementLinkSelector | `actions/actionElementLink.ts` | 缺 | 缺 | 上游生成 `?element=` 的网址；我们得改成应用内的深链接 |

---

### 2. 元素属性面板（`SelectedShapeActions`）

各栏显示条件逐项对照 `getShapeActionPredicates`（`components/shapeActionPredicates.ts`）和 `src/board/chrome/properties.rs` `show()`。

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 显示条件（`showSelectedShapeActions`） | `element/src/showSelectedShapeActions.ts` | `core selection.rs` `show_selected_shape_actions` | 已有 | |
| 描边颜色：共同类型是图片或画框时隐藏 | `canChangeStrokeColor` | `show()` `stroke_color` | 已有 | 便签显示为「文字颜色」 |
| 背景颜色：按颜色目标判断（便签标签 → 便签） | `canChangeBackgroundColor` | `show()` | 已有 | |
| 填充：背景透明时隐藏 | `predicates.fill` | `show()` | 已有 | 没有油漆桶分支 |
| 描边宽度 / 边框样式 / 线条风格 / 边角 / 箭头类型 / 端点 | `forToolOrSelection(...)` | `show()` | 已有 | 显示条件一致 |
| 自由画笔压感（`freedrawMode`） | `predicates.freedrawMode`、`actionChangeFreedrawMode` | 缺 | 缺 | 缺「恒定 / 可变」两个选项 |
| 字体：常用 3 个 + 完整列表 | `actionChangeFontFamily`、`FontPicker/*` | `properties.rs` `font_picker` | 部分 | 不能拖到常用位 |
| 字号：小 / 中 / 大 / 特大 | `actionChangeFontSize` | 面板 | 行为不一致 | 用 `font_size` 而不是 `getBaseFontSize` 判断当前档位（见 1.3） |
| 文本对齐 / 垂直对齐（显示条件） | `suppportsHorizontalAlign` / `shouldAllowVerticalAlign` | 面板 | 已有 | |
| 端点选择器：常用 4 个、更多选项、基数 6 个 | `actionProperties.tsx` `getArrowheadOptions`、`components/IconPicker.tsx` | `properties.rs` `arrowhead_picker` | 部分 | 只显示字母不响应按键（`IconPicker` 的 q w e r a s d f z x c v、方向键、Tab、Enter / Esc 都没有）；基数类的 x / c / v 字母没显示 |
| 不透明度（步长 10） | `actionChangeOpacity` + `Range` | `properties.rs` `opacity` | 已有 | |
| 图层（自由画笔工具时隐藏） | `predicates.layers` | `show()` | 已有 | |
| 对齐 + 分布（容器加标签算一个；3 个以上才显示分布） | `predicates.align` / `distribute` | `show()` | 已有 | 分布快捷键没绑定（见 §3） |
| 操作栏：复制、删除、编组、取消编组 | `predicates.showExtraActions` | 面板 | 已有 | 上游新建元素过程中（`newElement`）也隐藏操作栏，我们只判断了文本编辑 |
| 操作栏：链接 | `predicates.link` | 缺 | 缺 | |
| 操作栏：裁剪、编辑线条 | `predicates.cropEditor` / `lineEditor` | 面板 | 已有 | |
| 边角栏里的多边形切换 | `renderAction("togglePolygon")` | 缺 | 缺 | |
| 油漆桶工具的专属面板 | `SelectedShapeActions` 的 bucketfill 分支 | 缺 | 缺 | 工具没移植 |

#### 2.1 颜色选择器

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 常用 5 色 + 当前色触发器 | `ColorPicker/TopPicks.tsx` | `chrome/color_picker.rs` | 已有 | 描边、背景、便签、画布背景各有一套 |
| 自定义常用色（拖放、重置） | `ColorPicker/colorTopPicksDnD.ts` | 缺 | 缺 | |
| 5×3 色板（当前色阶） | `PickerColorList.tsx` | 已有 | 已有 | |
| 色阶（同一色相的 5 档） | `ShadeList.tsx` | 已有 | 已有 | |
| 场景里最常用的自定义颜色 | `CustomColorList.tsx`、`getMostUsedCustomColors` | `most_used_custom` | 已有 | |
| 快捷键：q…b 选色、⇧1–5 选色阶、1–5 选自定义色 | `keyboardNavHandlers.ts` | `color_picker::hotkey` | 已有 | |
| 方向键 / Tab 在色块间移动 | `keyboardNavHandlers.ts` | 缺 | 缺 | |
| 十六进制输入 | `ColorInput.tsx` | 已有 | 部分 | 输错时只把边框标红，不显示错误文字 |
| 吸管（I、按住 ⌥、⇧S、⇧G，输入框旁的按钮） | `ColorInput.tsx`、`components/EyeDropper.tsx`、`App.tsx` `openEyeDropper` | 缺 | 缺 | |
| 快捷键打开选择器：S 描边、G 背景、⇧F 字体 | `App.tsx` `onKeyDown` | `keys.rs` `key_down` | 已有 | |

---

### 3. 快捷键

#### 3.1 逐行对照（`shortcuts.ts`、各 action 的 `keyTest`、`App.tsx` `onKeyDown`）

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| H 抓手（再按切回） | `Tools.tsx` TOOLS | `keys.rs` `key_down` | 已有 | |
| V / 1 选择 | 同上 | 同上 | 行为不一致 | 上游会切到首选的选择工具（可能是套索），我们固定切到选择 |
| R/2、D/3、O/4、L/6、T/8、N、F、E/0（再按切回）、9 图片 | 同上 | 同上 | 已有 | |
| A/5 箭头；箭头工具下再按 A 依次切换锐角 → 曲线 → 肘形 | `App.tsx` `onKeyDown` | 同上 | 部分 | 不会循环切换箭头类型 |
| P/7 自由画笔，**X** 也行 | `Tools.tsx` `letterKey: [P, X]` | 同上 | 部分 | X 没绑定 |
| ⇧X 自动识别形状、K 激光笔、B 油漆桶 | `Tools.tsx` | — | 缺 | 工具没移植 |
| Q 工具锁定 | `App.tsx` | `keys.rs` | 行为不一致 | 解锁时不会切回选择工具（见 1.6） |
| Tab / ⇧Tab 切换元素类型 | `App.tsx` `onKeyDown` | — | 缺 | |
| Esc：结束裁剪、多点线条、线条编辑，取消选择 | `actionFinalize`、`actionDeselect`、`App.tsx` | `keys.rs` `escape` | 已有 | 多出一步：什么都没有时关闭画板 |
| Enter：开始裁剪、编辑文本或标签、编辑线条、重命名画框 | `App.tsx` `onKeyDown` | `keys.rs` `enter` | 已有 | |
| ⌘Enter：编辑箭头的点 | 同上 | 同上 | 已有 | |
| ⌘Z / ⇧⌘Z / ⌘Y | `actionHistory.tsx` | `keys.rs` | 已有 | |
| ⌘A / ⌘C / ⌘X / ⌘V / ⇧⌘V | `actionSelectAll.ts`、剪贴板 | `keys.rs` | 已有 | |
| Delete / Backspace | `actionDeleteSelected.tsx` | `keys.rs` | 已有 | |
| ⌘⌫ 重置画布（带确认） | `App.tsx` | `keys.rs` `key_down` | 已有 | |
| ⌘D 复制一份 | `actionDuplicateSelection.tsx` | `keys.rs` | 行为不一致 | 编辑线条时不会复制点（见 1.1） |
| ⌥⌘C / ⌥⌘V 拷贝 / 粘贴样式 | `actionStyles.ts` | `keys.rs` | 已有 | |
| ⇧⌥C 复制为 PNG | `actionClipboard.tsx` | — | 缺 | 右键菜单里显示了，但没有绑定 |
| ⌘G / ⇧⌘G | `actionGroup.tsx` | `keys.rs` | 已有 | |
| ⌘[ / ⌘] / ⌥⌘[ / ⌥⌘]（其它平台 ⇧） | `actionZindex.tsx` | `keys.rs` | 已有 | |
| ⇧⌘方向键对齐 | `actionAlign.tsx` | `keys.rs` | 已有 | |
| ⌥H / ⌥V 等距分布 | `actionDistribute.tsx` | — | 缺 | 面板提示里有，但没有绑定 |
| ⇧H / ⇧V 翻转 | `actionFlip.ts` | `keys.rs` | 已有 | |
| ⇧⌘L 锁定元素 | `actionElementLock.ts` | `keys.rs` | 已有 | |
| ⌘' 网格 | `actionToggleGridMode.tsx` | `keys.rs` | 已有 | |
| ⌥S 对象吸附 | `actionToggleObjectsSnapMode.tsx` | `keys.rs` | 已有 | |
| ⌘= ⌘+ ⇧= / ⌘- ⇧- / ⌘0 ⇧0 | `actionCanvas.tsx` | `keys.rs` | 已有 | |
| ⇧1 适应全部 | `actionCanvas.tsx` | `keys.rs` | 已有 | |
| ⇧2 适应选区（最多 100%） | `actionCanvas.tsx` | `keys.rs` → `run.rs` | 行为不一致 | 调用的是 ⇧3 的逻辑 |
| ⇧3 适应选区（可放大） | `actionCanvas.tsx` | — | 缺 | |
| PgUp / PgDn 上下翻页，⇧PgUp / ⇧PgDn 左右翻页 | `App.tsx` `maybeHandlePageScrollKeyDown` | — | 缺 | |
| ⇧⌘> / ⇧⌘< 字号 | `actionProperties.tsx` | `keys.rs` | 已有 | |
| S / G / ⇧F 打开描边 / 背景 / 字体选择器 | `App.tsx` | `keys.rs` | 已有 | |
| I、⇧S、⇧G 吸管 | `App.tsx` `openEyeDropper` | — | 缺 | |
| W 包裹 / 解除 | `actionToggleWrap.ts` | — | 缺 | |
| ⌘K 链接 | `actionLink.tsx` | — | 缺 | |
| 方向键微移（⇧ 移 5，开网格时按格） | `App.tsx` | `keys.rs` `nudge` | 已有 | |
| ⌘方向键建流程图、⌥方向键在流程图里移动 | `App.tsx` `flowchart.handleKeyEvent` | `keys.rs` | 已有 | |
| 空格 + 拖动平移 | `App.tsx` | `canvas.rs` | 已有 | |
| 按住 ⌘ / Ctrl 时不吸附箭头 | `App.tsx` `onKeyDown` / `onKeyUp` | `canvas.rs` `on_modifiers_changed` | 已有 | |
| ⌥ 拖动复制 | `App.duplicate.ts` | `tools/selection.rs` | 已有 | |
| ? 帮助 | `actionMenu.tsx` | `keys.rs` | 已有 | |
| ⇧⌘E 导出图片、⌘S / ⇧⌘S 保存、⌘O 打开 | `App.tsx`、`actionExport.tsx` | — | 缺 | 交给应用层处理 |
| ⌘F 搜索、⌘/ 或 ⇧⌘P 命令面板、⌘P 提示 | `actionToggleSearchMenu.ts`、`App.tsx` | — | 缺 | |
| ⌥Z 禅模式、⌥R 只读模式、⌥/ 统计、⇧⌥D 主题 | 各 toggle 动作 | — | 缺 | 有意省略 |

#### 3.2 帮助对话框（`HelpDialog.tsx` 对照 `chrome/help.rs`）

- **工具组缺的行**：激光笔 K、油漆桶 B、吸管（I / ⇧S / ⇧G）、链接 ⌘K、切换元素类型 Tab / ⇧Tab。其余行一致。
- **视图组缺的行**：上下翻页 PgUp / PgDn、左右翻页 ⇧PgUp / PgDn、禅模式 ⌥Z、只读模式 ⌥R、主题 ⇧⌥D、统计 ⌥/、搜索 ⌘F、命令面板。我们多了一行「退出画板 Esc」。
- **编辑器组缺的行**：复制为 PNG ⇧⌥C、包裹 / 解除 W、显示描边 S、显示背景 G、显示字体 ⇧F。
- 顶部的外链（文档、博客、GitHub、YouTube）没做，列在「不做（网络）」里。

---

### 4. 右键菜单（`App.tsx` `getContextMenuItems` 对照 `chrome/context_menu.rs`）

#### 4.1 画布菜单（按上游顺序）

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 粘贴 | `getContextMenuItems` canvas | `context_menu.rs` | 已有 | |
| — 复制为 PNG / SVG / 文本 | 同上 | 同上 | 已有 | PNG 那一项显示了 ⇧⌥C，但没有绑定 |
| — 全选、全部解锁（有锁定元素时才显示） | 同上 | 同上 | 已有 | |
| — 网格、对象吸附、箭头绑定、中点吸附（勾选项） | 同上 | 同上 | 已有 | |
| 禅模式、只读模式、小地图、统计 | 同上 | — | 缺 | 有意省略 |
| 只读模式下的菜单 | 同上 | — | 缺 | 没有只读模式 |

#### 4.2 元素菜单（按上游顺序）

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 剪切、拷贝、粘贴 | `getContextMenuItems` element | `context_menu.rs` | 已有 | |
| 选择画框里的全部元素、移出画框、包进画框 | 同上 | 同上 | 行为不一致 | 「包进画框」的标签不会变成「移除画框」 |
| 裁剪图片 | 同上 | 同上 | 已有 | |
| 复制为 PNG / SVG / 文本 | 同上 | 同上 | 已有 | |
| 拷贝 / 粘贴样式 | 同上 | 同上 | 已有 | |
| 编组、文本自动缩放、解除文本绑定、绑定文本、包进容器、取消编组 | 同上 | 同上 | 已有 | 顺序一致 |
| 添加到库 | 同上 | — | 缺 | |
| 图层 4 项（仅桌面端） | 同上 | 同上 | 已有 | |
| 水平 / 垂直翻转 | 同上 | 同上 | 已有 | |
| 编辑线条 / 编辑箭头 | 同上 | 同上 | 行为不一致 | 编辑中也会显示（上游隐藏） |
| 链接、复制元素链接 | 同上 | — | 缺 | |
| 复制一份、锁定 / 解锁 | 同上 | 同上 | 已有 | |
| 删除 | 同上 | 同上 | 已有 | |
| 分隔线合并 | `ContextMenu.tsx` | 同上 | 已有 | |

---

### 5. 主菜单（`DefaultMainMenu` / `AppMainMenu` 对照 `chrome/menu.rs`）

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 打开（LoadScene） | `main-menu/DefaultItems.tsx` | — | 缺 | 交给应用层 |
| 保存（SaveToActiveFile） | 同上 | — | 缺 | 应用自动保存 |
| 导出（Export）、导出图片（SaveAsImage） | 同上 | — | 缺 | 没有导出对话框 |
| 命令面板 | 同上（`AppMainMenu`） | — | 缺 | |
| 搜索 | 同上 | — | 缺 | |
| 帮助 | 同上 | `menu.rs` | 已有 | |
| 重置画布 | 同上 | `menu.rs` + `help.rs` `clear_canvas` | 已有 | 空画布时也显示，和上游一致（上游只看 `isActionEnabled`） |
| 偏好设置子菜单：框选模式（包含 / 相交）、输入设备（触控板 / 鼠标）、工具锁定、对象吸附、网格、禅模式、只读模式、小地图、元素属性（统计）、箭头绑定、中点吸附、显示提示 | `DefaultItems.tsx` `Preferences`（`AppMainMenu` 用到） | — | 缺 | 其中网格、吸附、箭头绑定、中点吸附可以从右键菜单切换，工具锁定在工具栏上；框选模式、输入设备、显示提示完全没有入口（设计文档：`boxSelectionMode` 保持默认值） |
| 主题（亮 / 暗 / 跟随系统） | `DefaultItems.tsx` `ToggleTheme` | — | 缺 | 有意省略，跟随应用 |
| 画布背景 | `DefaultItems.tsx` `ChangeCanvasBackground` | `menu.rs` | 已有 | |
| 语言 | `AppMainMenu` `LanguageList` | — | 缺 | 跟随应用 |

---

## C. 数据、互通、导出、历史、素材库、搜索、链接与数据类面板

审计对象：上游 Excalidraw `3a317b5`（下文省略 `packages/`），对照本仓库 9fb68633。只读审计，未编译、未运行。

状态说明：**已有**：行为与上游一致或等价。**部分**：只做了一部分。**缺**：没有实现。**行为不一致**：已经实现，但结果与上游不同（含有意的偏离）。

---

### 1. `.excalidraw` 读写与字段往返

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 元素公共字段（id…locked、`index`、`frameId`、`boundElements`、`link`、`locked`、`customData`、`created`） | `element/src/types.ts` `_ExcalidrawElementBase` | `crates/core/src/board/types.rs` `Element`；`restore.rs` `restore_base`；`json.rs` `element()` | 已有 | 本版上游 `types.ts` 里的全部字段都有建模。没有建模的键放进 `extra`，写回时排在末尾 |
| 各类型专有字段：elbow 的 `fixedSegments` / `startIsSpecial` / `endIsSpecial`，line 的 `polygon`，image 的 `crop` / `scale` / `status` / `fileId`，text 的 `labelPosition` / `baseFontSize` / `autoResize` / `lineHeight`，freedraw 的 `strokeOptions`，stickynote 的 `baseHeight`，frame 的 `name` | `types.ts`、`data/restore.ts` `restoreElement` | `restore.rs` `type_keys` / `restore_element`；`json.rs` | 已有 | iframe 的 `customData.generationData` 走 `custom_data`，保留不变。本版上游没有 embeddable 的 `validated` 字段（已用 grep 确认），所以不涉及 |
| 旧字段修复（`strokeSharpness`、`boundElementIds`、v1 绑定、`font`、`draw` 类型、`rawText`） | `data/restore.ts` | `restore.rs` `STRIPPED_KEYS`、`migrate_legacy_bindings` | 已有 | |
| 绑定、容器、frame、sticky、fractional index 修复，`bumpElementVersions` | `data/restore.ts` `restoreElements` | `restore.rs` | 已有 | 有 `crates/core/tests/board_model.rs` 的 `restore_*` 系列测试 |
| 导出的 appState：`viewBackgroundColor`、`gridSize`、`gridStep`、`gridModeEnabled` | `excalidraw/appState.ts` `APP_STATE_STORAGE_CONF` 中 export:true 的字段 | `restore.rs` `ExportedAppState`、`app_state.rs` `for_export` / `apply_exported` | 已有 | P4 补上 `lockedMultiSelections`：`ExportedAppState`、`for_export` / `apply_exported`、`restore_app_state`、`json.rs` 都读写它 |
| 独立 `.excalidraw` 里的图片 | `data/json.ts` `serializeAsJSON`（`files` 带 `dataURL`） | `whiteboard.rs` `with_inline_files` / `file_json_in` | 已有 | P4：另存为、Markdown 导出旁的 `.excalidraw`、复制到剪贴板时从 `.assets` 读出图片内联成 `dataURL`（复制时保留 `path`）；库里的独立画板照旧只存路径 |
| 嵌入文档的画板保存 appState | 上游没有“嵌入”这个概念，appState 跟着文件走 | `whiteboard.rs` `from_scene` / `scene_json` | 已有 | P4：和默认值不同时，`<whiteboard>` 的 JSON 在 `files` 后面加 `"appState"`（背景、网格、锁定组），all-blocks.xml 有第二个画板做规范写法 |
| appState 变更触发保存 | `onChange` 每次都触发 | `src/board/mod.rs` `scene_version`（只算元素和文件数）→ `BoardEvent::Changed` | 已有 | P4：`scene_version` 也算背景、网格和锁定组，只改它们也立刻发出 `Changed` |
| 已删除元素 | `actionSaveToActiveFile` 写的是包含已删除元素的全集 | `whiteboard.rs` `Board::new` 过滤掉 `is_deleted` | 行为不一致 | 有意为之，影响很小，只关系到协作 reconcile。文档里已写明 |
| 键顺序与数字格式 | `JSON.stringify(data,null,2)` | `json.rs` `write`、`js_number` | 已有 | 已知元素键按 `types.ts` 的声明顺序。`serde_json` 没开 `preserve_order`，所以 `extra` 和 `customData` 内层键会被按字母重排。数据不变，但和 excalidraw.com 做文本 diff 会有差异 |
| `isValidExcalidrawData`，`loadFromBlob`（JSON、PNG `tEXt`、SVG payload） | `data/json.ts`、`data/blob.ts`、`data/image.ts`、`data/encode.ts` | `restore.rs` `load_from_blob` / `parse_file_contents`；`encode.rs` | 已有 | 加密的 `compressData`（分享链接）没有移植，那是网络功能 |
| 测试覆盖 | `tests/data/restore.test.ts` 等 | `crates/core/tests/board_model.rs` `excalidraw_file_round_trip`、`every_element_kind_round_trips`；`fixtures/board/all-elements.excalidraw` | 部分 | fixture 没有 elbow 箭头（`fixedSegments`）、embeddable / iframe / magicframe，appState 里也没有 `lockedMultiSelections`。elbow 只在单测里用 `new_arrow_element` 构造过。建议加一份从 excalidraw.com 真实导出的 fixture |

### 2. 剪贴板互通

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 复制为 `excalidraw/clipboard` JSON（选区、标签、frame 子元素、files） | `clipboard.ts` `serializeAsClipboardJSON` / `copyToClipboard`、`actions/actionClipboard.tsx` | `crates/core/src/board/clipboard.rs`；`src/board/run.rs` `copy` | 部分 | JSON 本身一致。但 **files 里只有 `path`、没有 `dataURL`**：粘到 excalidraw.com 图片是坏的；粘到另一个 Quiet.md 文档库，相对路径也对不上。应在复制时内联成 data URL（可以设大小上限） |
| 剪切 | `actionCut` | `run.rs` `Cut` | 已有 | |
| 粘贴 excalidraw / clipboard / `excalidraw-api/clipboard`（skeleton） | `clipboard.ts` `parseClipboard`、`App.clipboard.ts` | `clipboard.rs` `parse_clipboard` / `route_paste`；`transform.rs` | 已有 | |
| 粘贴纯文本（按行拆成多个文本，⇧⌘V 粘成一个） | `App.clipboard.ts` `addTextFromPaste` | `clipboard.rs` `text_elements_from_paste` | 已有 | |
| 粘贴 HTML 混合内容 | `clipboard.ts` `parseHTMLTree`、`App.clipboard.ts` mixedContent | `clipboard.rs` `parse_html_mixed_content`；`run.rs` `paste` 的 `MixedContent` 分支 | 部分 | `imageUrl` 解析出来后被丢掉，只粘文字。上游会 fetch 图片 URL 再插入（要联网，可选） |
| 粘贴图片文件，以及含 scene 的 PNG | `App.clipboard.ts` `insertClipboardContent` | `run.rs` `paste` 的 `ImageFiles`、`embedded_scene` | 已有 | |
| 粘贴 SVG 源码 | 上游作为 SVG 图片插入 | `run.rs` 的 `SvgText`：有 scene 就还原，否则当文本粘 | 行为不一致 | 渲染器已能显示 SVG 图片（P4），粘贴 SVG 源码当图片插入留作后续 |
| 表格粘贴成图表（柱状图、折线图、雷达图，`PasteChartDialog`） | `charts/*.ts`（约 1.5k 行）、`components/PasteChartDialog.tsx`、`App.clipboard.ts:147` | 无 | 缺 | `clipboard.rs` 头注释写明没有移植 |
| Mermaid 粘贴 | `mermaid.ts`、`App.clipboard.ts:211`，依赖 npm 包 `@excalidraw/mermaid-to-excalidraw` | 无 | 缺 | 依赖不在仓库里，要在 Rust 里重写 Mermaid 解析和布局（flowchart、sequence、class） |
| 粘贴 URL 生成 embeddable | `App.clipboard.ts:243` | 无 | 缺 | 见“不做（网络）” |
| 拖入文件：图片、`.excalidraw`、含 scene 的 PNG/SVG | `App.tsx` `handleAppOnDrop`、`loadFileToCanvas` | `clipboard.rs` `route_drop`；`src/board/tools/image.rs` `drop_files` | 行为不一致 | 上游拖入场景文件会**替换**整个画布，我们是插入到落点。有意为之 |
| 拖入 `.excalidrawlib` | `handleAppOnDrop` → `library.updateLibrary` | 无，只有 `restore.rs` `is_valid_library` | 缺 | 见 §5 |
| 把 excalidraw 剪贴板 JSON 粘到文档正文，生成画板块 | 无，是我们自己的需求 | 无，`src/editor` 里 grep 不到 | 缺 | 设计文档“遗留工作”里列着 |
| ⇧⌥C 复制为 PNG | `actionCopyAsPng` keyTest | 右键菜单显示了快捷键（`chrome/context_menu.rs` `pictures`），但 `src/board/keys.rs` 没有绑定 | 行为不一致 | 菜单写着能用，实际不响应 |

### 3. 导出

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| SVG 导出核心（bounds、padding、背景、frame clip、字体内联、`<a>` 链接、图片 symbol） | `scene/export.ts` `exportToSvg`、`renderer/staticSvgScene.ts` | `crates/core/src/board/export_svg.rs` | 已有 | 字体用 TTF 子集，不是 woff2 |
| 复制为 SVG / PNG（有选区导出选区，否则整板） | `actionCopyAsSvg` / `actionCopyAsPng`、`data/index.ts` `exportCanvas` | `run.rs` `copy_picture` / `write_picture` / `rasterize` | 行为不一致 | 我们把 scene 也嵌进去了（上游剪贴板不嵌），属于增强。PNG 固定 2×。背景总会画上，不读 `exportBackground` |
| 导出对话框 `ImageExportDialog`（预览、背景开关、深色、嵌入 scene、比例 1/2/3、文件名、仅导出选区） | `components/ImageExportDialog.tsx`、`actions/actionExport.tsx` | 无，`app_state.rs` 头注释写明删掉了 `export*` 字段 | 缺 | |
| PNG 导出到文件 | `exportCanvas("png")`、`exportToCanvas` | 导出对话框的 PNG（`export.rs` `save_image`），可嵌入场景 | 已有 | P5 |
| SVG 导出到文件（可选嵌入 scene） | `exportCanvas("svg")`、`exportEmbedScene` | 部分：Markdown 导出会生成 `board-N.svg` 和 `.excalidraw`（`markdown.rs:345`） | 部分 | 文件里的 `<metadata>` 是空的，没有“嵌入 scene”选项 |
| 导出背景开关（透明） | `appState.exportBackground` | `SvgExportOpts.paint_background` 有这个参数，但 UI 不传 | 部分 | |
| 深色模式导出 | `exportWithDarkMode` → `theme: DARK` + 滤镜 | 无。导出的 SVG 和 PNG 一律是浅色 | 缺 | `color.rs` `apply_dark_mode_filter` 已经有了，导出时套上即可 |
| 导出比例 | `exportScale`、`getExportSize` | 只有剪贴板 PNG 的固定 2× | 部分 | |
| padding | `exportPadding`（`DEFAULT_EXPORT_PADDING`） | `SvgExportOpts.padding`（默认 10） | 已有 | 没有 UI，上游也没有 |
| 只导出一个 frame（选中单个 frame 时：按 frame 裁剪、去掉 padding、不画名字和外框） | `scene/export.ts:178-205` `exportingFrame` | 无，`export_svg.rs` 没有对应参数 | 缺 | 对“导出某个画框”很常用 |
| 仅导出选中 | `exportSelectionOnly` | 剪贴板复制时按选区；没有文件导出 | 部分 | |
| 保存为 `.excalidraw` / 另存为 | `actionSaveToActiveFile`、`actionSaveFileToDisk`、`data/json.ts` `saveAsJSON`、`JSONExportDialog.tsx` | 另存为（⇧⌘S、主菜单、命令面板）走系统保存面板；独立画板和嵌入画板的「下载为」都有 PNG / SVG 和 Excalidraw | 已有 | P5 |
| 打开 / 载入场景（替换当前画布） | `actionLoadScene`、`loadFromJSON` | 无，只有拖入插入 | 缺 | 对嵌入画板意义不大。文档库可以直接收 `.excalidraw` 文件（`store.rs` `a_board_written_outside_is_taken_in`） |
| HTML / PDF / 打印里的画板 | 无，是我们自己的功能 | `src/html.rs:248` `svg_in` | 已有 | |

### 4. 撤销 / 重做

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| Store、Snapshot、Delta（元素和 appState 的增量、squash、inverse、applyTo、applyLatestChanges） | `element/src/delta.ts`、`element/src/store.ts` | `crates/core/src/board/history.rs` | 已有 | 偏差（按 id 排序应用、深比较、null 等同于缺省）在文件头写明了。`crates/core/tests/board_history.rs` 有 57 个测试 |
| `CaptureUpdateAction` 的 IMMEDIATELY、EVENTUALLY、NEVER | `store.ts`，各 action 的 `captureUpdate` | `history.rs` `CaptureUpdateAction`；`src/board/run.rs` 每个 action 都标了；手势中途是 `commit(None)`，相当于 EVENTUALLY | 已有 | 例如网格开关在两边都是 EVENTUALLY。平移和缩放不经过 store，和上游一样不记录 |
| 选区、编辑组、线编辑器、裁剪、锁定进入历史（ObservedAppState） | `store.ts` `getObservedAppState` | `history.rs` `ObservedAppState`，含 `name` 和 `viewBackgroundColor` | 已有 | |
| redo 栈只在元素变化时清空 | `history.ts` `record` | `history.rs` `History::record` | 已有 | |
| 跳过没有可见效果的条目 | `history.ts` `perform` | `History::perform` | 已有 | |
| 手势进行中禁止撤销 | `actionHistory.tsx` | `run.rs` `history()`（gesture、text、multi 时返回） | 已有 | |
| 外部改动（另一个程序或 agent 改了文件）以 NEVER 进入 | `updateScene({captureUpdate: NEVER})` | `src/board/mod.rs` `reload` | 已有 | |
| 撤销 / 重做按钮及可用状态 | `HistoryButtons`、`onHistoryChangedEmitter` | `can_undo` / `can_redo`，按钮在左下角 | 已有 | |
| 历史的生命周期 | 整个会话内一直保留 | 只在 `BoardView` 里，关闭画板就丢。文档层面一次会话合成一步（`Core::set_board`） | 行为不一致 | 关掉再打开画板就不能撤销画板内的单步操作了，只能用文档撤销整次会话。可以考虑把 `History` 按 block id 缓存在 `Editor` 里 |

### 5. 素材库（Library）

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 素材库数据模型和持久化（`LibraryItem{id,status,elements,created,name}`、合并、去重） | `data/library.ts`（1001 行） | 无 | 缺 | |
| `.excalidrawlib` v1/v2 读写（`serializeLibraryAsJSON`、`loadLibraryFromBlob`） | `data/json.ts`、`data/blob.ts` | `restore.rs` 只有 `is_valid_library` | 缺 | |
| 侧栏面板（分区、多选、删除、导出选中、发布） | `components/LibraryMenu*.tsx`、`LibraryUnit.tsx`、`DefaultSidebar.tsx` | 无，`src/board/chrome/mod.rs` 头注释写明不做 | 缺 | |
| 添加到素材库（右键菜单） | `actions/actionAddToLibrary.ts` | 无 | 缺 | |
| 从素材库拖到画布或点击插入 | `App.tsx` `onDrop`（`MIME_TYPES.excalidrawlib`）→ `addElementsFromPasteOrLibrary` | 插入逻辑已有：`clipboard.rs` `add_elements_from_paste_or_library` | 部分 | 只有核心插入逻辑，没有数据源 |
| 浏览公共素材库、发布素材 | `LibraryMenuBrowseButton.tsx`、`PublishLibrary.tsx` | 无 | 不做（网络） | |

### 6. 搜索、链接、命令面板、统计、embeddable、图片

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 画布内搜索（⌘F、匹配高亮、上下跳转、滚动到元素、frame 名） | `components/SearchMenu.tsx`（887 行）、`actions/actionToggleSearchMenu.ts` | 无 | 缺 | 全局搜索已经能搜到画板文字：`whiteboard.rs` `plain_text`，用于文档库搜索。但打开画板后不会定位到命中的元素 |
| 元素超链接：数据 | `types.ts` `link`、`element/src/utils` `normalizeLink` | `types.rs` `link`；`utils.rs` `normalize_link` | 已有 | 往返保留 |
| 超链接：SVG 导出里的 `<a>` | `staticSvgScene.ts` | `export_svg.rs:174` | 已有 | |
| 超链接：画布上的链接图标、悬停弹窗、点击打开、⌘K 编辑 | `components/hyperlink/Hyperlink.tsx` / `helpers.ts`、`actions/actionLink.tsx`、`renderer/staticScene.ts` 的链接图标 | 无，`display.rs` 头注释写明不画链接图标 | 缺 | 从 excalidraw.com 导入的带链接元素，在我们这里完全看不出有链接 |
| 元素链接（`?element=id`）：复制、跳转、`ElementLinkDialog` | `element/src/elementLink.ts`、`actions/actionElementLink.ts`、`components/ElementLinkDialog.tsx` | 无 | 缺 | 可以对接我们的文档链接和 mention：链到“某文档 › 某画板 › 某元素” |
| 命令面板 | `components/CommandPalette/CommandPalette.tsx`（1046 行） | 无 | 缺 | 应用已有 ⌘K 一类全局入口，看是否把画板动作注册进去 |
| 统计和属性数值面板（x/y/w/h/角度/字号拖拽输入、多选、场景计数、网格步长） | `components/Stats/*`、`actions/actionToggleStats.tsx` | 无 | 缺 | `gridStep` 和 `gridSize` 也只能经由这里修改，我们没有任何 UI 能改它们 |
| embeddable / iframe 元素数据 | `types.ts` | `types.rs` `Kind::Embeddable` / `Iframe` | 已有 | 往返保留 |
| embeddable 静态占位（边框 + 标签或 URL）与激活 | `element/src/embeddable.ts`、`renderElement` 的占位 | `display.rs` 只画了外形，头注释写明没有占位标签 | 部分 | 内容加载属于网络功能，但离线的占位标签和 URL 应该画出来 |
| 图片 file id（SHA-1）、`files` 映射、`.assets` 存储 | `data/blob.ts` `generateIdFromFile`、`App.tsx` `insertImages` | `image.rs` `generate_id_from_file`；`src/board/tools/image.rs` `insert_images` | 已有 | |
| 图片缓存 | `element/src/image.ts` `ImageCache` | `src/board/render.rs` `image_of` / `Sources` | 已有 | |
| 外部来的 dataURL 转存到 `.assets` | 上游没有这个概念 | `tools/image.rs` `store_inline_files` | 已有 | P4：粘贴、插入场景、打开文件时把 dataURL 写进 `.assets` 换成路径 |
| SVG 图片显示 | 上游 `<img>` 能直接渲染 SVG | `render.rs` `load_picture` → `editor/image.rs` `svg_pixels`（resvg） | 已有 | P4 |
| 大图压缩（超过 4 MiB 时缩到 1440） | `App.tsx` `insertImages` → `resizeImageFile` | `consts.rs` `MAX_IMAGE_*` 定义了，但没有用到 | 行为不一致 | 原图直接存入 `.assets`，本地可以接受。但内联复制到剪贴板时需要限制大小 |

### 7. 深色、禅、只读、网格这些 appState

| 功能 | 上游位置 | 我们的位置 | 状态 | 说明 |
|---|---|---|---|---|
| 深色主题渲染 | `appState.theme`、`applyDarkModeFilter` | 跟随应用主题：`render.rs` `color`、`crate::theme::dark()` | 行为不一致 | 有意为之：不单独存 theme，也没有 ⇧⌥D 切换和 `DarkModeToggle` |
| 深色导出 | `exportWithDarkMode` | 无 | 缺 | 见 §3 |
| 禅模式（⌥Z） | `actions/actionToggleZenMode.tsx` | 无 | 缺 | 只是隐藏 chrome，工作量很小 |
| 只读 / 查看模式（⌥R） | `actions/actionToggleViewMode.tsx`、`viewModeEnabled` | 无 | 缺 | 文档的“阅读模式”（`docmenu` `Read`）没有传到画板 |
| 网格开关和存储 | `actionToggleGridMode.tsx`、`gridModeEnabled`（export:true） | `run.rs` `ToggleGrid`；独立文件会存 | 部分 | 嵌入画板不存（见 §1）。没有修改 `gridStep` 和 `gridSize` 的 UI |
| 对象吸附、箭头绑定、中点吸附 | 这些字段 browser:true、export:false | `run.rs` | 已有 | 和上游一样不写进文件。上游存 localStorage，我们关闭画板就重置 |

---

## D. 画板外围界面（chrome）审计

只读审计，基于 9fb68633（已含 09ce3edb「rebuild the board's chrome from the design system」、e515253c，以及焦点基础 9fb68633）。上游参照 Excalidraw @ `3a317b5`（`packages/excalidraw/components/*`，`excalidraw-app/components/AppMainMenu.tsx`）。设计参照 `src/design/`、docs/design/DESIGN_SYSTEM.md、COMPONENTS.md、FOCUS.md。

### 0. 结论先说

- **外观大体已迁到设计系统。** 09ce3edb 之后，工具栏、角落按钮、属性面板、颜色 / 字体 / 端点选择器、主菜单、右键菜单、帮助和清除确认都已经由 `design::Toolbar / Toggle / Button / ButtonGroup / Popover / MenuItem / Dialog / Card / Kbd / Field / Swatch / Slider` 拼成。`chrome/style.rs` 只剩画布自己的标记（`primary()` / `selection()` 两个上游紫色、`UI_FONT`、`PADDING`），chrome 里已经没有 `hex(...)`、island 和自定义阴影。仍是手写或上游外观的只剩几处：帧名输入框（上游紫边、圆角 4）、字体搜索行（手拼的 CommandInput）、透明色的棋盘格、两处 17px 宽的分隔线容器、帮助页的行、font_hint 的进度条。
- **键盘焦点基本没接。** chrome 里没有一处用 `Popover::keyboard`、`DialogFocus` / `Dialog::keys`，也没有用 `focus::trap`。`Toggle` 和 `Swatch` 本身不进 Tab 顺序（design 里只有 `Button` 调了 `focus::control`），所以工具栏、属性面板里的选项、色块用键盘都够不到。Esc 现在靠 `board/keys.rs::escape` 清 `Pop`，不是焦点机制。
- **功能面缺口集中在整块界面上**：库、搜索、命令面板、导出对话框、链接、统计、欢迎屏、偏好子菜单、激光笔、提示行、解锁 / 类型转换弹层、拖放遮罩、禅模式和查看模式，以及大部分 toast。
- **Nucleo 用量**：ICONS.md / THIRD_PARTY.md 记的是 **87 / 100**，我按 ICONS.md 两张表重新数了一遍，也是 87 个不同的图标（`assets/icons` 73 个 + `assets/editor-icons` 独有的 14 个），**还剩 13 个名额**。09ce3edb 的提交说明写的是「89 of 100」，和文档对不上，以文档和重数结果为准。`assets/icons/excalidraw/` 里的 96 个上游图标不占 Nucleo 名额。
- **文档已经过时**：whiteboard-excalidraw.md 第 8、128、143 行还写着「toolbars, panels, menus use upstream CSS values」「values in chrome/style.rs」，要改。`board/mod.rs` 的 `FIT_OFFSETS` 还按上游工具栏高度 44 算（注释写「ours at 8 + 44」），实际是 `TOOLBAR_H` = 40、`TOP_PADDING` = 0。

### 1. 对照表

图例：功能状态 = 已有 / 部分 / 缺；设计系统状态 = 已用设计组件 / 部分 / 仍是 Excalidraw 外观 / 无；焦点接入 = 已接 / 部分 / 缺 / 不适用。

| 界面 | 上游组件 | 我们的文件 | 功能状态 | 设计系统状态 | 焦点接入 | 说明 |
|---|---|---|---|---|---|---|
| 顶部工具栏 | `Toolbar.tsx`、`Tools.tsx`、`ToolIcon.scss` | `chrome/toolbar.rs` | 部分 | 已用设计组件 | 缺 | `design::Toolbar` + `Toggle`（选中时 pressed）+ `ButtonGroupSeparator`。工具、顺序、字母角标和「矩形 — R 或 2」提示都对齐上游。角标是手写的 10pt 绝对定位（`keybinding()`），design 里没有对应组件，可以保留。**焦点缺口**：`Toggle` 没调 `focus::control`，整排工具 Tab 不到。上游是同一个 name 的 radio，方向键能切工具。应该在 design 里给 Toggle 加 `focus::control`，再做一个单选的 `ToggleGroup`（roving tabindex，←→ 移动，↩ / 空格选中）。上游 `SelectionToolPopover` / `FreedrawToolPopover`（`ToolPopover.tsx`）只在紧凑或手机布局出现，桌面不需要 |
| 更多工具下拉 | `Toolbar.tsx` 的 `ExtraToolsDropdown`、`dropdownMenu/*` | `chrome/toolbar.rs` 的 `extra_tools`，`chrome/menu.rs` 的 `dropdown` / `dropdown_item` | 部分 | 已用设计组件 | 缺 | `Popover::menu` + `MenuItem`（勾选、快捷键），挂在工具栏下方 4px，右边对齐。只有 图片 / 画框 / 套索，缺 嵌入网页、激光笔（K）、`autoshape`、油漆桶，以及 Mermaid / 魔法框（属于 AI，不做）。**焦点**：给 Popover 加 `.keyboard(\|_, cx\| set_pop(None))`；触发按钮应换成 `Button::ghost(..).has_popup().selected(open)`，或者等 Toggle 进 Tab 顺序后，用键盘打开时焦点落到第一行 |
| 工具锁定按钮 | `LockButton.tsx` | `chrome/toolbar.rs` 的 `render` | 已有 | 已用设计组件 | 缺 | `Toggle`，图标是 `lock` / `lock-open`（Nucleo，已在册）。提示是「… — Q」。和工具一样 Tab 不到 |
| 激光笔按钮 | `LaserPointerButton.tsx`（协作时）、更多工具里的 laser 项 | 无 | 缺 | 无 | 缺 | 激光笔工具本身也没有（见 whiteboard-excalidraw.md 第 155 行）。工具做出来后放进更多工具下拉，菜单项带快捷键 K。图标先在 Nucleo 里找激光笔或指针加光斑一类的，找不到就继续用 `assets/icons/excalidraw/` 里上游的 laser 图标（不占名额）。独立的激光笔按钮只在协作时出现，不做 |
| 笔模式按钮 | `PenModeButton.tsx` | 无 | 缺 | 无 | 不适用 | 只在检测到触控笔时出现。桌面版 GPUI 拿不到 pen 事件，建议明确列为「不做」 |
| 提示行 | `HintViewer.tsx` | 无（e515253c 删掉了） | 缺 | 无 | 不适用 | 上游有 `showHints` 偏好，可以关掉。e515253c 是维护者明确改的布局（工具栏贴着 header），**要重新加回来得由用户决定**。如果加回来，用 `text-xs` 的 `muted-foreground` 一行文字挂在工具栏下方（不要再套一层 Toolbar 外框），并接到偏好子菜单的「显示提示」开关上 |
| 左侧属性面板 | `Actions.tsx` 的 `SelectedShapeActions`、`shapeActionPredicates.ts`、`RadioSelection`、`ButtonIconSelect`、`Range.tsx` | `chrome/properties.rs` | 部分 | 部分 | 部分 | 分区和判断条件逐项对齐上游，选项用 outline `Toggle`，组合在 `ButtonGroup` 里（图标是上游的示意图），操作用 outline `Button`（sm），不透明度用 `design::Slider`，外框是 `Popover::fit` 加共用滚动条。**缺的功能**：自由画的压感模式（`changeFreedrawMode`）、链接按钮（`hyperlink`）、油漆桶背景色。**手写残留**：`legend()` 是手写的 xs 号 muted 文字（design 里的 `Label::muted` 是 14 号，可以给 Label 加一个 xs 档）；`GAP = 12` 和 `TOP` 里的 16 是现写的数，应改用 `geo().popover_gap`；字体和颜色两处的 `div().w(17).h(16)` 是为放 `ButtonGroupSeparator` 拼的。**焦点**：`act()` 用的是 Button，已在 Tab 顺序里；`opt()` 用的是 Toggle、Slider 和 Swatch，都不在。Slider 没有 ← → / Home / End（Radix Slider 有） |
| 属性面板：紧凑 / 手机模式 | `Actions.tsx` 的 `CompactShapeActions`、`MobileShapeActions`、`MobileToolbar.tsx`、`MobileMenu.tsx` | 无 | 缺 | 无 | 不适用 | 上游窗口变窄时，把属性收成 4 个弹出按钮（描边样式、箭头、文字、其他）。我们是桌面应用，画板占笔记区，窄窗口确实存在。**要不要做得由用户定**。做的话用 `Toolbar` 竖排 ghost `Button` 加 `Popover`（`hang`）。手机端另算（docs/design/mobile*.md） |
| 属性弹层外框 | `PropertiesPopover.tsx`（Radix Popover：`onKeyDown`、`onFocusOutside`） | `chrome/properties.rs` 的 `beside`，`chrome/mod.rs` 的 `panel` | 已有 | 已用设计组件 | 缺 | 外框是 `design::Popover`，放在面板右侧 4px。`properties::beside` 自己算位置，可以换成 `design::menu::beside(bounds, SIDE_OFFSET, false)`。上游在弹层里 Tab 和方向键可用、焦点移出就关；我们点外面会关（`on_mouse_down_out`），但打开后焦点不会进弹层，也不会回到触发器 |
| 颜色选择器 | `ColorPicker/*`（`TopPicks`、`Picker`、`PickerColorList`、`ShadeList`、`CustomColorList`、`ColorInput`、`HotkeyLabel`、`keyboardNavHandlers.ts`） | `chrome/color_picker.rs`、`chrome/colors.rs` | 部分 | 部分 | 缺 | 已有：5 个常用色、触发器、5×3 调色板、明暗、常用自定义色、十六进制输入、快捷键（q…b、⇧1–5、1–5）。用到的组件是 `Swatch`、`Field::sized(Sm).invalid()`、`Popover::padded()`。**缺**：吸管（`EyeDropper.tsx`，快捷键 i，上游用浏览器 API；我们可以做「在画布上取色」：读渲染结果的像素）、常用色拖放（`TopPicksDnD`）、方向键和 Tab 导航（`colorPickerKeyNavHandler`）、十六进制无效时的错误文字（现在只变红边）。**手写残留**：透明色的棋盘格（8pt 格子，用 `alpha(foreground, .08)` 画），可以做成 `Swatch::none()` 放进 design（editor-icons 里已有 `swatch-none.svg`）；快捷键角标的黑白透明字画在颜色上，属于合理例外。色块尺寸 20 / 28 是写死的（Swatch 默认 22）。**焦点**：Swatch 不可聚焦；十六进制输入框能 Tab 到；弹层打开时焦点不进来 |
| 字体选择器 | `FontPicker/*`（`FontPickerList`、`FontPickerTrigger`、`keyboardNavHandlers.ts`、`fontTopPicksDnD.ts`），`QuickSearch.tsx`、`ScrollableList.tsx` | `chrome/properties.rs` 的 `font_picker`、`font_list_key` | 部分 | 部分 | 部分 | 已有：3 个常用字体、触发器、搜索、「画布中的」和「可用字体」两组、悬停预览、↑ ↓ ↩ Esc、旧字体标 `Badge::destructive`。**缺**：常用字体拖放。**手写**：搜索行是照 shadcn CommandInput 手拼的（`h 36 / px 12 / border_b`），「未找到字体」的空状态也是手写的。应该在 design 里加 `Command`（`CommandInput` / `CommandList` / `CommandGroup` / `CommandItem` / `CommandEmpty`），把这里改成用它；命令面板和搜索侧栏也会用到。列表没有用 `Popover::fit`，字体多了会溢出（目前 7 个，没问题）。**焦点**：搜索框自动聚焦，方向键在列表里走，关上后 `refocus` 回到画板。这属于 FOCUS.md 说的「边打字边选」的菜单，不该用 `Popover::keyboard`；但触发器是 Toggle，Tab 不到 |
| 端点图标选择器 | `IconPicker.tsx` | `chrome/properties.rs` 的 `arrowhead_picker` | 部分 | 已用设计组件 | 缺 | 4 列 ghost `Toggle` 网格，「更多选项」用 ghost `Button` 加 `icon_end`，基数一组用 `MenuLabel`（放在非菜单的 Popover 里不太合适，改用 `legend()` 或者 `Label`）。**缺**：上游选项上的字母键（q w e r / a s d f z）只画了角标，按了不生效（文件头写着「no letter keys」），也没有方向键导航。「更多选项」的展开状态存在 thread_local `MORE` 里。上游这里用的是 Collapsible；design 里没有 Collapsible，用 ghost Button 凑合也可以 |
| 主菜单 | `main-menu/MainMenu.tsx`、`DefaultItems.tsx`、`dropdownMenu/*`（`DropdownMenuSub`），excalidraw-app 的 `AppMainMenu.tsx` | `chrome/menu.rs` | 部分 | 已用设计组件 | 部分 | 触发器是 `Button::ghost(..).has_popup().selected(open)`，在 Tab 顺序里；菜单是 `Popover::menu` + `MenuItem` + `MenuLabel` + 内嵌的画布背景选择器。现在只有 帮助、重置画布、画布背景。**缺**：打开（LoadScene，带覆盖确认）、保存到文件 / 另存为（`.excalidraw`）、导出图片（打开 ImageExportDialog）、命令面板、搜索、**偏好设置子菜单**（excalidraw-app 有：工具锁、对象吸附、网格、禅模式、查看模式、小地图、元素属性、箭头绑定、中点吸附、显示提示、框选模式、输入设备）。偏好子菜单用 `MenuItem::submenu(true).opens(..)`、`Popover::submenu().keyboard(..)` 和 `MenuItem::switch(on)`，图标用现成的 `settings-gear`（Nucleo Gear3，不新增）。主题切换和社交链接不做（主题跟着应用走）。**焦点**：菜单没加 `.keyboard(..)`，用键盘打开后焦点不进菜单，方向键也不能用 |
| 右键菜单 | `ContextMenu.tsx`，`App.getContextMenuItems` | `chrome/context_menu.rs` | 部分 | 已用设计组件 | 缺 | 外观：`Popover::menu` + `MenuItem`（快捷键、删除标红、开关项打勾），分隔线会折叠，顺序和上游一致。**缺的项**：「添加到库」、「链接…」（`actionLink`）、「复制元素链接」、画布菜单里的 禅模式 / 查看模式 / 小地图 / 统计。`snap_to_window_with_margin(px(8.))` 改用 `design::menu::EDGE`。**焦点**：加 `.keyboard(\|_, cx\| …close_context_menu)`。注意：这个菜单是鼠标打开的，画板又不是 `Editor` / `TextField` 上下文，所以打开时菜单会拿走焦点，关上后要确认 `focus::restore` 能把焦点还给画板的 `FocusHandle`，否则 V / R 这些快捷键会失灵 |
| 帮助对话框 | `HelpDialog.tsx`、`Dialog.tsx`、`Modal.tsx` | `chrome/help.rs` 的 `render` | 已有 | 部分 | 缺 | 用 `Dialog::new().closable()`、`scrim()`、`Card`、`Separator`、`Kbd`、`scroll::bar`；分三组，宽窗口两栏。上游头部的文档 / 博客 / GitHub / YouTube 链接是有意省掉的。**手写**：每一行是手排的（`min_h 36`、`px 12`、`py 6`），可以用 `design::Item::new(label).child(keys)`；`modal()` 自己写了一套 scrim、deferred 和阻止冒泡，最好收进 design（比如 `Dialog::modal()` 或者 `scrim().dialog(..)`）。宽度 960 是写死的。**焦点**：没用 `DialogFocus`，也没调 `.keys(..)`：打开后焦点还在画板上，Tab 会跑出对话框，Esc 是靠画板的 escape 关掉的。应该在 BoardView（或 ChromeView）里放一个 `DialogFocus`，每帧 `sync(help_open \|\| clear_open)`，再接 `.keys(&focus, esc, None)`（写法参照 `docinfo.rs:135`、`app.rs:2354`） |
| 确认对话框：清除画布 | `ConfirmDialog.tsx`、`ActiveConfirmDialog.tsx`，`actionClearCanvas` | `chrome/help.rs` 的 `clear_canvas` | 已有 | 已用设计组件 | 缺 | `Dialog::alert` + outline 的「取消」+ destructive 的「确定」；点外面不关（ad71d0c8）。**焦点**：缺 `.keys(..)` 和焦点圈定。按 ad71d0c8 的约定（Radix AlertDialog：危险操作的确认框里焦点在「取消」上，↩ 等于取消），「取消」要 `.autofocus()`，Esc 等于取消 |
| 确认对话框：覆盖场景 | `OverwriteConfirm/*` | `export.rs` `render_confirm` | 有 | `Dialog::alert` | 有 | P5：取消 / destructive「从文件加载」，次要操作「另存为…」「导出图片…」用 ghost Button |
| 命令面板 | `CommandPalette/*`（`defaultCommandPaletteItems.ts`） | 无 | 缺 | 无 | 缺 | 全局快捷键 ⌘/（上游还有 ⌘⇧P）。用 `Dialog` 加上面提议的 `Command`：顶部是输入框，下面按组列出所有 BoardAction 和工具，右侧用 `KbdGroup` 显示快捷键，↑ ↓ ↩，Esc 关闭。焦点用 `DialogFocus`，再由输入框接管键盘。应用级的搜索 `src/search.rs`（Dialog + 输入 + 列表）可以参考。图标可以考虑 Nucleo 的 Command（⌘ 符号），会占 1 个名额，不加也行，菜单项不一定要图标 |
| 库侧栏 | `LibraryMenu*.tsx`、`LibraryUnit.tsx`、`Sidebar/*`、`DefaultSidebar.tsx`、`PublishLibrary.tsx` | 无 | 缺 | 无 | 缺 | 本地功能：添加到库（右键菜单）、网格浏览、拖到画布或点击插入、多选后删除 / 导出、导入和导出 `.excalidrawlib`、可固定在侧边。**不做**：浏览 libraries.excalidraw.com、发布库（都要联网）。design 里缺 **Sheet / Sidebar**（右侧停靠的面板：头部带标题、Tab、关闭按钮）。可以先用 `Card` 外观（`shadow::frame()`）加 `Segmented`（当 Tab）加 ghost `Button` 拼出来，以后再抽成 design 组件。库里每个单元是带悬停和勾选的方块（勾选用 `Checkbox`）。图标：Nucleo 里找 Book / BookOpen 一类（新增 1 个）。侧栏触发按钮放在右上角，用 `Button::ghost` 加图标，挂在单项的 `Toolbar` 里（和主菜单按钮一样） |
| 搜索侧栏 | `SearchMenu.tsx` | 无 | 缺 | 无 | 缺 | 快捷键 ⌘F，在画布文字和画框名里搜，↑ ↓ / ↩ 跳到下一个匹配并定位，画布上高亮匹配（overlay.rs 头注释写了没有 search highlights）。和库侧栏共用 Sheet，加一个 `Field`（带 search 图标，Nucleo Magnifier，已在册）、结果列表（`MenuItem`，带说明行）和计数。焦点：打开时输入框自动聚焦；Esc 先清空，再按一次关闭 |
| 图片导出对话框 | `ImageExportDialog.tsx` | `chrome/export.rs` | 有 | `Dialog` 宽版、`Field`、`Switch`、`Segmented`、`Button` | 有 | P5：左边预览，右边文件名、仅导出所选、背景、深色、嵌入场景、1× / 2× / 3×、PNG / SVG / 复制；只选中一个画框时只导出这个画框 |
| JSON 导出对话框 | `JSONExportDialog.tsx` | 主菜单「另存为…」直接走系统保存面板 | 有 | — | 有 | P5：照建议不做对话框 |
| 元素链接对话框 | `ElementLinkDialog.tsx` | 无 | 缺 | 无 | 缺 | 用法：选中一个元素作为链接目标，然后「确定」。用一个不阻挡画布的 `Popover::padded()` 放在画布上方中间，里面是 `Field`（显示链接）+ outline「取消」/ primary「确定」。焦点：Esc 取消 |
| 超链接弹出层 | `hyperlink/Hyperlink.tsx` | 无（文件头写着 Pen pressure toggles, link buttons, link dialogs and element link icons are absent） | 缺 | 无 | 缺 | 选中带链接的元素后，在它上方浮一个小框：查看态显示链接文字、编辑按钮、移除按钮；编辑态是一个输入框。用 `Popover`（浮动工具条的样子：`Toolbar`），里面是 `Field::sized(Sm)` 和 ghost `Button`（图标 `link` 用 editor-icons 里的 Nucleo Link，已计数；「移除链接」需要 Nucleo 的 LinkSlash 一类，新增 1 个）。元素角上的链接小图标是画布标记，不属于 chrome。快捷键 ⌘K。焦点：编辑时输入框聚焦，↩ 保存，Esc 取消 |
| 缩放控件 | `footer/Footer.tsx`、`Actions.tsx` 的 `ZoomActions` | `chrome/controls.rs` | 已有 | 已用设计组件 | 已接 | `Toolbar` + ghost Button（sm）：减号、百分比（56 宽，点了重置）、加号，提示在上方。Button 自带 `focus::control`，能 Tab 到。上游的小地图开关不做（小地图也没有） |
| 撤销 / 重做控件 | `Actions.tsx` 的 `UndoRedoActions` | `chrome/controls.rs` | 已有 | 已用设计组件 | 已接 | 不能用时 `disabled`，禁用的按钮会退出 Tab 顺序（照 design 的规则） |
| 帮助按钮 | `HelpButton.tsx` | `chrome/controls.rs` | 已有 | 已用设计组件 | 已接 | `has_popup().selected(open)`。对话框接上焦点后，关闭时焦点要回到这个按钮（`Scope` 会还给来处） |
| 禅模式 / 查看模式退出按钮 | `Actions.tsx` 的 `ExitZenModeButton`、`Footer.tsx`，查看模式 | 无 | 缺 | 无 | 缺 | 两种模式本身都没有（文件头写着 Omit … zen/view mode）。做的话，退出按钮用 `Button::outline` 带文字，放在底部中间 |
| Toast | `Toast.tsx`（`appState.toast`） | 借用 Workspace 的 `design::Toast`，经 `BoardEvent::Toast`（`editor/board.rs:99`） | 部分 | 已用设计组件 | 已接 | 通道已经是 design 的 Sonner 式 toast，Esc 和焦点 design 都处理好了。但目前只有一条消息（「中文手写字体还没下载好…」）。上游的提示还有：已复制样式、已复制为 PNG / SVG、已添加到库、粘贴或文件出错（`errorMessage` 和 `ErrorDialog`）、导出完成等，要逐个补上 `cx.emit(BoardEvent::Toast(..))`。错误类建议加 `ToastTone::Error`（现在 `BoardEvent::Toast` 只能发 Info） |
| 欢迎屏 | `welcome-screen/*`（`WelcomeScreen.Center`、`Hints`） | 无 | 缺 | 无 | 缺 | 画布为空时显示：中间是 logo 和几个入口（打开、帮助、协作），周围是手绘箭头指向菜单、工具栏和帮助的提示。用我们的风格做：中间一列 `muted-foreground` 文字加 `Kbd`，入口用 ghost `Button` 带文字，不用手绘箭头和 logo。协作入口不做。焦点：入口是 Button，自动在 Tab 顺序里 |
| 统计面板 | `Stats/*`（`DragInput`、`Collapsible`、`Dimension`、`Angle`、`FontSize`、`Position`、`CanvasGrid`） | 无 | 缺 | 无 | 缺 | 快捷键 ⌥/，右键菜单里有「统计」项，显示在右上角。内容：场景元素数、画布尺寸；选中时显示 X / Y / 宽 / 高 / 角度 / 字号，可以拖动改数值或直接输入。design 里缺**数字输入**（拖动改值的 DragInput / NumberField）和 **Collapsible**。外框用 `Popover::padded()` 或者 `Card`；数字框可以先用 `Field::sized(Sm)` 加一个拖动区域拼。图标可以不用 |
| 解锁弹出层 | `UnlockPopup.tsx` | 无（core 的 `active_locked_id` 已有，`tools/selection.rs:172`） | 部分 | 无 | 缺 | 点一下锁定的元素，它上方浮出一个「解锁」按钮。用 `Button::outline(..).sized(Sm).icon("lock-open")`（已在册）浮在元素上方，或者用单项 `Toolbar`。焦点：它是 Button，自然能 Tab 到 |
| 转换元素类型弹层 | `ConvertElementTypePopup.tsx`（选中后按 Tab 打开） | 无 | 缺 | 无 | 缺 | 选中形状、线或文字容器后按 Tab，在属性面板的位置弹出同类可换的类型（矩形 / 菱形 / 椭圆；直线 / 曲线 / 拐角线 …），再按 Tab 或 ⇧Tab 循环切换。注意：现在画板里的 Tab 没有绑定，焦点机制的根节点会把它当作 Tab 走焦点；接这个功能时 Board 的 key context 要先接住 Tab。外观：`Toolbar` 里放 `Toggle`（工具栏同一套图标），挂在属性面板的位置 |
| 元素旁的画布按钮 | `ElementCanvasButtons.tsx` | 无 | 不适用 | 无 | 不适用 | 核对上游 App.tsx 第 2553–2620 行：只给魔法框（AI 转代码）和生成的 iframe（复制源码、全屏）用，**不是**拐角箭头或裁剪按钮。拐角箭头、裁剪在属性面板的「操作」组和右键菜单里（我们已有）。AI 不做，所以这一项不适用 |
| 拖放文件遮罩 | `FileDropOverlay.tsx` | `board/canvas.rs:144`（只有 `on_drop`） | 部分 | 无 | 不适用 | 拖文件进来能插入图片，但拖着的时候没有遮罩和提示（上游显示「放下以插入」，按住 ⇧ 是另一个提示，`.excalidrawlib` 文件进库）。用 `scrim()` 的颜色铺满画布，中间一个 `Card` 写提示文字；需要 GPUI 的 `on_drag_move::<ExternalPaths>` 来判断「正拖着文件」 |
| 画框名编辑 | `App.tsx` 的 `renderFrameNames`（画框名换成 `<input>`） | `board/frame_name.rs` | 已有 | 仍是 Excalidraw 外观 | 不适用 | 输入框是圆角 4、1px `style::primary()`（#6965db 上游紫）、底色用画布颜色。它画在画布上，位置要和名字重合，可以保留上游的尺寸；颜色建议改成 `design::color::ring()` 的边加 `focus::ring` 那样的 3pt 光晕，和应用里其他输入框一致。焦点：TextField 自己处理，↩ / Esc / 点别处结束 |
| 文字编辑框 | `wysiwyg/textWysiwyg.tsx` | `board/text_editor.rs` | 已有 | 不适用 | 不适用 | 是画布内容，没有 chrome 外观（透明、字体和元素一致）。只说一点：`key_context("BoardText")` 接住了 Tab 用来缩进，和上游一致 |
| 中文字体下载提示 | 无（我们自己的） | `board/font_hint.rs` | 已有 | 部分 | 已接 | 用 `chrome::bar`（Toolbar）、`Button::link`「重试」。进度条是手写的（6pt 高、`muted` 底、`primary` 填充，照 Slider 的轨道画的）。design 里缺 `Progress`（shadcn 有）；也可以改成 design Toast：Info 类型 + 描述 + 操作，下载失败换成 Error 类型并带「重试」操作，更统一，不过这样就不是固定在底部的条了 |
| 提示气泡 | `Tooltip.tsx`（`title`） | `chrome/tip.rs` | 已有 | 已用设计组件 | 不适用 | 用的是 `ui::TipExt`（shadcn 样式），文字照上游写成「标签 — 快捷键」 |

### 2. src/design 现有组件（可用的零件）

按文件列，完整 API 见 COMPONENTS.md 第二节。

| 组件 | 一句话用途 |
|---|---|
| `color` / `chip` / `geo()` / `shadow` / `R` / `radius` / `text` / `menu_w` | Token：语义色、选项色、尺寸、五档阴影、圆角、行高、菜单宽度（SM 224 / MD 256 / LG 288） |
| `icon(name, size, color)` | 取图标：先找外壳图标集，没有再找编辑器图标集 |
| `Button`（Primary / Outline / Secondary / Ghost / Destructive / Link；Lg / Default / Sm / Tool / Xs） | 按钮和图标按钮：`selected`、`has_popup`、`disabled`、`autofocus`、`on_wash`；**自带 `focus::control`**，会进 Tab 顺序 |
| `Toggle`（Default / Sm / Lg，`outline`、`pressed`） | 开 / 关按钮（工具、选项）。**不进 Tab 顺序** |
| `ButtonGroup` / `ButtonGroupSeparator` | 几个按钮连成一组（共用边框）、组内分隔线 |
| `Toolbar`（`overlay(s)`）+ `toolbar_layout` / `TOOLBAR_H` / `w::*` | 浮动工具条外框（Popover 的底和边，高 40），下拉挂在条上 |
| `Popover`（`menu`、`padded`、`fit`、`scroll`、`inset`、`submenu`、`keyboard(close)`） | 菜单和弹层外框；`keyboard` 提供 Radix DropdownMenu 的键盘行为 |
| `MenuItem`（icon、description、shortcut、checked、switch、submenu、opens、selected、open、destructive、disabled） | 菜单行 |
| `MenuLabel` / `MenuSeparator` | 菜单里的分组标题和分隔线 |
| `menu::hang` / `beside` / `beside_in` / `room` / `SIDE_OFFSET` / `EDGE` / `sub_hover` / `sub_move` / `submenu_area` | 菜单定位、放不下时翻转、子菜单的指针缓冲区 |
| `Dialog`（`alert`、`title`、`description`、`footer`、`closable`、`keys`）+ `DialogFocus` + `scrim()` | 对话框和确认框，焦点圈定，遮罩 |
| `focus::{root, control, ring, Scope, trap, autofocus, restore, on_button, keyboard_click, skip}` | 键盘焦点：Tab 顺序、焦点环、接住焦点再还回去 |
| `Field`（`select`、`select_value`、Default / Sm、`focused` / `invalid` / `disabled`）、`Textarea`、`Label`（`muted`） | 输入框外框、下拉触发器、多行输入、标签 |
| `Checkbox` / `Radio` / `Switch`（`keyed`） | 复选框、单选、开关（只负责画，点击由外层接） |
| `Segmented` / `Segment`（可带图标） | 分段控件，相当于 shadcn 的 TabsList |
| `Swatch`（`sized`、`selected`） | 色块 |
| `Slider`（`mixed`、`disabled`，`SLIDER_THUMB`） | 滑块，只负责画；拖动由调用方处理，**没有键盘** |
| `Badge`（primary / outline / destructive / chip / colored / closable）、`Kbd`、`KbdGroup` | 标签、按键帽、组合键 |
| `Card` / `Item` / `Separator` | 卡片、卡片里的行（标题、说明、右侧控件）、分隔线 |
| `Toast` + `toast::{show, dismiss_where, toaster}` | Sonner 式通知 |
| `ScrollBar` / `scroll::{bar, make_room, handle}` / `Fade` | 共用滚动条 |
| `block_handle()` | 编辑器的块手柄（画板用不上） |
| （不在 design 里）`ui::TipExt` / `TipSide` | 提示气泡 |

### 3. 画板需要、design 里还没有的

另一个会话正在改 `src/design/`，所以**下面能用现有组件拼的，先在画板里拼出来**。要动 design 的地方，单独开小提交并和那边协调。

1. **Toggle 和 Swatch 进 Tab 顺序**，再加单选的 **ToggleGroup**（roving focus，←→ / ↑↓ 移动，↩ / 空格选中）。这必须改 design，是改动最小、价值最大的一项：工具栏、属性面板的所有选项、色块都靠它。
2. **Slider 的键盘**（← → 按步长，Home / End），最好顺便把拖动也收进组件（现在 `properties::opacity` 用 canvas 量位置）。
3. **Command**（Input / List / Group / Item / Empty）：字体选择器、命令面板、搜索侧栏都要。可以先用 `Popover` + `Field` + `MenuItem` + `MenuLabel` 拼，键盘沿用 font_list_key 的写法。
4. **Sheet / Sidebar**（右侧停靠面板：标题、Tab、关闭、可固定）：库和搜索要用。可以先用 `Card` 外观 + `Segmented` + ghost `Button` 拼。
5. **Collapsible**：统计面板的分区，端点选择器的「更多选项」。可以先用 ghost Button + chevron 拼（现在就是这么做的）。
6. **NumberField / DragInput**：统计面板。可以先用 `Field::sized(Sm)` 加左侧拖动区拼。
7. **Progress**：font_hint 的进度条，导出、加载库时也能用。很小，可以直接加进 design。
8. **Spinner**（editor-icons 里已有 `spinner.svg`）、**Empty**（「未找到字体」、空库）：可选。
9. **Dialog 的通用遮罩外壳**：help.rs 的 `modal()`（deferred + scrim + 拦截按下和滚动 + 点外面关不关）可以收成 `Dialog::modal(outside)` 一类，其他对话框都用得上。
10. **Swatch 的「无颜色」**（棋盘格或 `swatch-none`），现在是 color_picker.rs 里手画的。

### 4. 图标（Nucleo）

- 现状：**已用 87 / 100**（ICONS.md 第 21、143 行，THIRD_PARTY.md 第 824 行；我按两张表重数过，一致），**剩 13 个**。09ce3edb 说明里的「89」是错的。增删图标时要同时改 THIRD_PARTY.md 的数量和清单（见 CLAUDE.md）。
- 可以直接复用、不新增的：`settings-gear`（偏好设置）、`export`（导出图片）、`lock` / `lock-open`（解锁弹层）、`search`（搜索）、`eye`（查看模式）、`expand`（禅模式）、`view-grid`（网格）、`keyboard`（快捷键）、`copy`、`bin`、`x`、`info`、`circle-question`、editor-icons 里的 `link`（Nucleo Link）、`image`、`type`。
- 预计要新增的（候选名，**本机没有 nucleo-ui-outline-18 包，没有逐个核实**，实施时到 1.5.0 包里确认）：Book / BookOpen（库）、LinkSlash（移除链接）、Eyedropper（吸管）、Magnet（对象吸附，偏好菜单项要不要图标可以再定）、Command（命令面板，可选）、Download（保存到磁盘）、FolderOpen 类（打开）。如果 `folder-open.svg` 是项目自己画的，可以复用（THIRD_PARTY 第 826 行写的是项目绘制）。激光笔、嵌入、ArrowsRepeat 类（转换类型）在 Nucleo 里找不到合适的，就用 `assets/icons/excalidraw/` 里上游的图标（不占名额）。估计新增 5–7 个，名额够用。


## 五、实施分块和进度

四路审计各自的建议合并成下面 12 块，每块在独立 worktree 里做，按块提交进 `feat/board-parity`。core 逻辑逐文件对照上游移植，文件头写明出处和偏差；新增的结构性操作加进 `fuzz_tests.rs` 的 `step`。

| 块 | 内容 | 主要上游文件 | 进度 |
|---|---|---|---|
| P1 快捷键和细节 | ⇧2 / ⇧3 改正；补绑 ⇧⌥C、⌥H / ⌥V、X、PgUp / PgDn；箭头工具下再按 A 循环类型；Q 解锁回到选择；⌘D 复制线条点、续接列表编号、拖动中不执行；删点后选前一点；方向键移动后重新绑定、按住只算一步；滚轮规则（⌘⇧ 纵向、中键、平移中忽略）和右键拖动平移；光标（move、grab、橡皮擦）；字号用基准字号判断；边角混合值；编辑中隐藏「编辑线条」；「移除画框」标签；多边形切换、压感栏；端点选择器字母键；帮助对话框补齐 | `App.tsx` onKeyDown / toggleLock、`App.wheel.ts`、`App.pan.ts`、`App.cursor.ts`、`actionCanvas.tsx`、`actionDuplicateSelection.tsx`、`actionDeleteSelected.tsx`、`actionProperties.tsx`、`actionLinearEditor.tsx`、`IconPicker.tsx`、`HelpDialog.tsx` | 已完成（f9dd52ea） |
| P2 画布辅助 | 网格渲染；新建形状起点吸附；滚动条和「回到内容」；提示行和光标旁提示（含显示提示开关）；锁定元素的解锁浮钮；欢迎屏 | `staticScene.ts` strokeGrid、`scene/scrollbars.ts`、`HintViewer.tsx`、`CursorHint.tsx`、`UnlockPopup.tsx`、`welcome-screen/*` | 已完成（24c355b2） |
| P3 文字工具 | `TextToolTarget`（端点、文本、容器、自由）；容器标签松开才提交；悬停提示；最内层居中优先；箭头端点文字；恢复自动宽度手柄；编辑框内快捷键；Alt 单击循环选择、Alt 拖动复制的细节；工具栏拖出便签；图片插入尺寸上限和拖入文本 | `App.textTool.ts`、`App.text.ts`、`App.arrowText.ts`、`textAutoResizeHandle.ts`、`textWysiwyg.tsx`、`App.selectionTool.ts`、`App.duplicate.ts`、`App.toolDrag.ts` | 已完成（a78aa61a） |
| P4 互通 | `lockedMultiSelections`；嵌入画板存画布背景和网格（DocxXML 规范写法进 all-blocks.xml）；只改 appState 也触发保存；复制和导出时把图片内联成 dataURL、粘贴进来的 dataURL 转存 `.assets`；SVG 图片显示；excalidraw.com 真实导出的 fixture 和往返测试；画板 JSON 粘进正文生成画板块；撤销历史在同一次运行里跨开关保留 | `appState.ts`、`data/json.ts`、`data/restore.ts`、`clipboard.ts`、`App.clipboard.ts` | 已完成 |
| P5 导出和文件 | 图片导出对话框（PNG / SVG、比例、背景、深色、嵌入场景、只导出选区、单个画框）；保存为 / 打开 `.excalidraw`（覆盖确认）；复制为 PNG / SVG 的 toast | `ImageExportDialog.tsx`、`scene/export.ts`、`data/index.ts`、`actionExport.tsx`、`OverwriteConfirm/*` | 已完成 |
| P6 链接 | 元素链接图标、悬停弹层、点击打开、⌘K 编辑、链接到元素、复制元素链接（换成应用内链接） | `hyperlink/*`、`actionLink.tsx`、`elementLink.ts`、`actionElementLink.ts`、`ElementLinkDialog.tsx` | 已完成（9c9ee2a9） |
| P7 W 包裹和类型转换 | W 包进 / 拆出容器（core + fuzz）；Tab 类型转换弹层（形状族、线条族含转肘形） | `App.wrap.ts`、`actionToggleWrap.ts`、`ConvertElementTypePopup.tsx`、`actionToggleShapeSwitch.tsx` | 已完成（877246c0） |
| P8 新工具 | 激光笔（K）；油漆桶；吸管（I / ⌥ / ⇧S / ⇧G）；网页嵌入（工具、链接校验、占位卡片）；自动形状（⇧X，`convertToShape`）；真实笔压 | `laserTrails.ts`、`animatedTrail.ts`、`App.bucketFill.ts`、`EyeDropper.tsx`、`embeddable.ts`、`convertToShape.ts`、`App.drawshape.ts` | 已完成（83995576、e962f7f8） |
| P9 模式和面板 | 禅模式（⌥Z）、查看模式（⌥R）；主菜单「偏好设置」子菜单（工具锁、吸附、网格、箭头绑定、中点吸附、显示提示、框选模式）；统计面板（⌥/，可编辑位置、尺寸、角度、字号、网格步长） | `actionToggleZenMode.tsx`、`actionToggleViewMode.tsx`、`main-menu/DefaultItems.tsx`、`Stats/*` | 已完成（c68d8ac4） |
| P10 搜索、命令面板、库 | 画布搜索（⌘F，高亮和上下跳转）；命令面板（⌘/ 和 ⌘⇧P）；本地库（侧栏、添加到库、拖到画布、`.excalidrawlib` 导入导出） | `SearchMenu.tsx`、`CommandPalette/*`、`data/library.ts`、`LibraryMenu*.tsx`、`actionAddToLibrary.ts` | 已完成（d479c097、d7deeadf） |
| P11 外围界面焦点和收尾 | 工具栏和属性面板的键盘焦点（Toggle、Swatch、Slider）；菜单 `Popover::keyboard`；帮助、清除确认等对话框接 Dialog 焦点圈定；颜色选择器方向键和 Tab、十六进制提示、常用色拖放；画框名输入框、字体搜索行等剩下的手写部分换设计组件；toast 补齐 | `ColorPicker/*`、`TopPicksDnD/*` | 已完成（50801abf） |
| P12 粘贴成图表和 Mermaid | 表格（TSV）粘贴成图表；Mermaid 流程图粘贴成元素 | `charts/*`、`PasteChartDialog.tsx`、`mermaid.ts` | 已完成（bd585cf8） |

## 六、用户的决定（2026-12-03）

审计时发现、需要用户拍板的六件事，用户已定：

1. **工具栏下的提示行**（上游 `HintViewer`，e515253c 删过）：做出来，但**默认关闭**（和上游默认打开不同），主菜单「偏好设置 › 显示提示」可以打开。
2. **深色模式**：画板不单独切换主题，跟随应用外观；⇧⌥D 和菜单项切换的是应用外观。
3. **网页嵌入**：嵌入元素画成占位卡片（标题和网址），点击用系统浏览器打开，不在画板里加载网页。
4. **本地库**：存在应用级目录，跨文档库共享（最接近上游「每个浏览器一份」），不进文档库目录，不动 `store::FORMAT`。
5. **窄窗口的紧凑属性面板**（上游 compact / mobile 布局）：先不做，以后和移动端一起做。
6. **笔模式**（只认手写笔）：不做。

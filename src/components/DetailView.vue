<script setup lang="ts">
import { computed, ref } from 'vue';
import MessageFlow from './MessageFlow.vue';
import {
  activeSession,
  addQuickCommand,
  clearSessionReceive,
  closeConnection,
  cycleNewline,
  exportSessionLog,
  filterHexInput,
  isSessionBusy,
  loopSessionId,
  loopTargetName,
  newlineLabel,
  openConnection,
  quickCommands,
  removeQuickCommand,
  removeSession,
  requestLoopFor,
  sendData,
  sendQuickCommand,
  sendSettings,
  showMessageMeta,
  sidebarCollapsed,
  toggleSendHex,
} from '../stores/appStore';

// 单屏大视图：接收流 + 工具带 + 发送区（高度可拖拽）+ 右侧拓展命令纵栏。
// 旧"选项"折叠面板已移除：自动换行/自动发送并入工具带，快捷命令常驻右栏。
const connected = computed(() => activeSession.value?.status === 'connected');

// 自动发送状态：只有“当前锁定会话就是本会话”且全局开关亮起才算开。
// 目标由 store 锁定，切换当前会话不会把发送目标静默带走（开关保持原会话）。
const isLooping = computed(
  () => !!activeSession.value && loopSessionId.value === activeSession.value.id && sendSettings.value.loopSend
);

// 标题右侧状态点即连接开关（与连接列表卡片同款交互）：绿=已连接点击关闭，红=未连接点击打开
const toggleConnectionState = () => {
  const session = activeSession.value;
  if (!session || isSessionBusy(session.id)) return;
  if (session.status === 'connected') void closeConnection(session);
  else void openConnection(session);
};

// 拓展命令编辑模式：切换后按钮变成可编辑的名称/内容输入行
const cmdEditing = ref(false);
// 拓展命令栏宽度（竖向虚线分隔线可左右拖拽调整，120~280px）
const cmdStripWidth = ref(150);

const onDividerDown = (e: PointerEvent) => {
  e.preventDefault();
  const startX = e.clientX;
  const startWidth = cmdStripWidth.value;
  const onMove = (ev: PointerEvent) => {
    // 向左拖加宽、向右拖收窄
    cmdStripWidth.value = Math.min(280, Math.max(120, startWidth - (ev.clientX - startX)));
  };
  const onUp = () => {
    window.removeEventListener('pointermove', onMove);
    window.removeEventListener('pointerup', onUp);
  };
  window.addEventListener('pointermove', onMove);
  window.addEventListener('pointerup', onUp);
};
// 右侧拓展命令栏显示开关（默认关闭，需点工具带"拓展命令"按钮开启）
const cmdStripVisible = ref(false);

// 发送框高度（可拖动上边界调整；拖高发送框时接收框自动收缩，二者互斥共享空间）
// 默认 72px：优先把纵向空间留给接收区，需要时再向上拖高
const sendHeight = ref(72);

const onResizeHandleDown = (e: PointerEvent) => {
  e.preventDefault();
  const startY = e.clientY;
  const startHeight = sendHeight.value;
  const onMove = (ev: PointerEvent) => {
    // 向上拖 = 增高；限制在 72~340px
    sendHeight.value = Math.min(340, Math.max(72, startHeight - (ev.clientY - startY)));
  };
  const onUp = () => {
    window.removeEventListener('pointermove', onMove);
    window.removeEventListener('pointerup', onUp);
  };
  window.addEventListener('pointermove', onMove);
  window.addEventListener('pointerup', onUp);
};
</script>

<template>
  <section class="content-card detail-view">
    <div v-if="!activeSession" class="empty-box large">请选择或新建一个连接会话。</div>

    <template v-else>
      <!-- 头部：会话名 + 连接状态点（点击开关连接）；未连接时右侧出现删除会话 X -->
      <div class="detail-header">
        <div class="detail-title">
          <h2>{{ activeSession.name }}</h2>
        </div>
        <div class="button-group">
          <button
            class="status-dot"
            :class="activeSession.status"
            :disabled="isSessionBusy(activeSession.id)"
            :aria-label="
              isSessionBusy(activeSession.id)
                ? '连接状态切换中'
                : activeSession.status === 'connected'
                  ? '关闭连接：' + activeSession.name
                  : '打开连接：' + activeSession.name
            "
            :title="
              isSessionBusy(activeSession.id)
                ? '连接状态切换中…'
                : activeSession.status === 'connected'
                  ? '点击关闭连接'
                  : '点击打开连接'
            "
            @click="toggleConnectionState"
          ></button>
          <button
            v-if="activeSession.status === 'closed'"
            class="x-session"
            title="删除当前会话"
            @click="removeSession(activeSession)"
          >
            <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round">
              <line x1="18" y1="6" x2="6" y2="18"></line>
              <line x1="6" y1="6" x2="18" y2="18"></line>
            </svg>
          </button>
        </div>
      </div>

      <!-- 收发合一面板：左（接收区+工具带+发送栏）+ 右（拓展命令纵栏） -->
      <div class="work-panel">
        <div class="work-main">
          <MessageFlow
            :session-id="activeSession.id"
            :messages="activeSession.messages"
            :auto-scroll="activeSession.autoScroll ?? false"
            @follow="activeSession.autoScroll = true"
          />

          <!-- 工具带：顶部虚线即拖拽热区（按住上下拖调整发送框高度，与接收框互斥）；
               顺序：自动滚动 / 自动换行 / 自动发送 / 标签 /（侧栏收起时）RX TX / TX HEX / RX HEX / 导出 / 清空 -->
          <div class="panel-toolbar">
            <div class="toolbar-drag" title="上下拖动调整发送框高度" @pointerdown="onResizeHandleDown"></div>
            <button
              class="tb-toggle"
              :class="{ on: activeSession.autoScroll ?? false }"
              title="新消息到达时自动滚动到底部（每个会话独立；向上翻看时自动暂停）"
              @click="activeSession.autoScroll = !(activeSession.autoScroll ?? false)"
            >
              自动滚动
            </button>
            <button
              class="tb-toggle newline-cycle"
              :class="{ on: sendSettings.newline !== 'none' }"
              title="点击循环切换发送时附加的换行符"
              @click="cycleNewline()"
            >
              自动换行: {{ newlineLabel }}
            </button>
            <!-- 自动发送开关：requestLoopFor 锁定本会话；开启后旁边显示可键入的间隔输入（仅本会话循环时显示） -->
            <button
              class="tb-toggle"
              :class="{ on: isLooping }"
              :disabled="!connected"
              :title="
                isLooping
                  ? `自动发送中（发往 ${loopTargetName || activeSession.name}），点击停止`
                  : '按设定的间隔自动发送发送框中的内容（锁定当前会话）'
              "
              @click="requestLoopFor(activeSession)"
            >
              自动发送
            </button>
            <template v-if="isLooping">
              <input
                class="auto-interval"
                :value="sendSettings.loopInterval"
                type="number"
                min="10"
                max="600000"
                title="自动发送间隔（毫秒），手动键入修改"
                @blur="(e) => (sendSettings.loopInterval = Math.min(600000, Math.max(10, Number((e.target as HTMLInputElement).value) || 1000)))"
                @keyup.enter="(e) => (e.target as HTMLInputElement).blur()"
              />
              <span class="toolbar-item">ms</span>
            </template>
            <!-- 标签总开关：只控制时间戳与 RX/TX 前缀的显示，不影响接收/方向过滤 -->
            <button
              class="tb-toggle"
              :class="{ on: showMessageMeta }"
              title="显示/隐藏消息的时间戳与 RX/TX 前缀（纯显示层，不影响接收和方向过滤）"
              @click="showMessageMeta = !showMessageMeta"
            >
              标签
            </button>
            <!-- RX/TX 过滤按钮：左侧会话面板收起后才在这里出现（展开时用卡片上的开关） -->
            <template v-if="sidebarCollapsed">
              <button
                class="tb-toggle"
                :class="{ on: activeSession.filterRx ?? true }"
                title="显示 RX 行（关闭=接收照常但不显示在消息框）"
                @click="activeSession.filterRx = !(activeSession.filterRx ?? true)"
              >
                RX
              </button>
              <button
                class="tb-toggle"
                :class="{ on: activeSession.filterTx ?? true }"
                title="显示 TX 行（关闭=发送照常但不显示在消息框）"
                @click="activeSession.filterTx = !(activeSession.filterTx ?? true)"
              >
                TX
              </button>
            </template>
            <button
              class="tb-toggle"
              :class="{ on: activeSession.sendHexMode ?? false }"
              title="发送框十六进制模式：输入按 HEX 解析以原始字节发送（仅接受 0-9 A-F 与空格）"
              @click="toggleSendHex(activeSession)"
            >
              TX HEX
            </button>
            <button
              class="tb-toggle"
              :class="{ on: activeSession.hexMode ?? false }"
              title="消息显示 HEX（只影响之后的新消息，收发两侧都按字节显示；关闭=按字符串显示）"
              @click="activeSession.hexMode = !(activeSession.hexMode ?? false)"
            >
              RX HEX
            </button>
            <button class="ghost-btn" title="把当前消息框全部内容导出为日志文件（是否含时间戳/方向标签跟随「标签」开关）；保存路径可在设置中配置" @click="exportSessionLog(activeSession)">
              导出
            </button>
            <button class="ghost-btn" @click="clearSessionReceive(activeSession)">清空</button>
            <button
              class="tb-toggle toolbar-end"
              :class="{ on: cmdStripVisible }"
              title="显示/隐藏右侧拓展命令栏"
              @click="cmdStripVisible = !cmdStripVisible"
            >
              拓展命令
            </button>
          </div>

          <!-- 发送栏：输入框（左）+ 发送按钮 -->
          <div class="send-row" :style="{ height: sendHeight + 'px' }">
            <textarea
              v-model="activeSession.sendText"
              class="send-input"
              rows="2"
              :placeholder="activeSession.sendHexMode ? '输入十六进制（如 41 42 43）' : '输入要发送的数据（Ctrl+回车 发送）'"
              @input="filterHexInput(activeSession, $event)"
              @keydown.ctrl.enter.prevent="sendData(activeSession)"
            ></textarea>
            <button class="primary-btn send-btn" :disabled="!connected" @click="sendData(activeSession)">发送</button>
          </div>
        </div>

        <!-- 竖向虚线分隔：兼拖拽手柄（左右拖调整命令栏宽度） -->
        <div v-if="cmdStripVisible" class="panel-divider" title="左右拖动调整命令栏宽度" @pointerdown="onDividerDown"></div>

        <!-- 拓展命令纵栏：点击即发送到当前会话；编辑模式下可改名/改内容/删除 -->
        <div v-if="cmdStripVisible" class="cmd-strip" :style="{ width: cmdStripWidth + 'px' }">
          <div class="cmd-head">
            <span class="cmd-title">拓展命令</span>
            <button class="mini-toggle" :class="{ on: cmdEditing }" @click="cmdEditing = !cmdEditing">
              {{ cmdEditing ? '完成' : '编辑' }}
            </button>
          </div>
          <div class="cmd-list">
            <template v-if="!cmdEditing">
              <button
                v-for="(cmd, index) in quickCommands"
                :key="index"
                class="cmd-btn"
                :disabled="!connected"
                :title="cmd.text"
                @click="sendQuickCommand(cmd)"
              >
                {{ cmd.name || `命令${index + 1}` }}
              </button>
            </template>
            <template v-else>
              <div v-for="(cmd, index) in quickCommands" :key="index" class="cmd-edit">
                <input v-model="cmd.name" placeholder="名称" />
                <input v-model="cmd.text" placeholder="内容" />
                <button class="cmd-del" title="删除命令" @click="removeQuickCommand(index)">删除</button>
              </div>
            </template>
            <button class="cmd-add" title="添加命令" @click="addQuickCommand">＋</button>
          </div>
        </div>
      </div>
    </template>
  </section>
</template>

<style scoped>
.detail-view {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.detail-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

/* 会话标题行紧凑化：把纵向空间留给消息区 */
.detail-header h2 {
  font-size: 14px;
  line-height: 1.3;
}

/* 状态点即连接开关：与连接列表/分屏面板同款（12px，绿=已连接、红=未连接） */
.status-dot {
  position: relative;
  width: 12px;
  height: 12px;
  border-radius: 999px;
  flex-shrink: 0;
  padding: 0;
  cursor: pointer;
  transition: transform 0.15s ease, box-shadow 0.15s ease;
}

/* 视觉仍是 12px 圆点，但把可点击区域扩到 24px，避免和删除 X 误触 */
.status-dot::before {
  content: '';
  position: absolute;
  inset: -6px;
  border-radius: 999px;
}

.status-dot:hover:not(:disabled) {
  transform: scale(1.3);
}

.status-dot.connected {
  background: #3fa35c;
  box-shadow: 0 0 6px rgba(63, 163, 92, 0.55);
}

.status-dot.closed {
  background: #d4534f;
  box-shadow: 0 0 6px rgba(212, 83, 79, 0.45);
}

.status-dot:disabled {
  cursor: wait;
  opacity: 0.55;
}

.button-group {
  display: flex;
  align-items: center;
  gap: 12px;
}

/* 已连接/未连接时标题右侧的删除会话按钮：与连接按钮同款红色样式 */
.x-session {
  width: 32px;
  padding: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border-radius: 6px;
  background: linear-gradient(180deg, #d4534f, #c74541);
  color: #ffffff;
  box-shadow: 0 4px 12px rgba(212, 83, 79, 0.22);
}

.x-session:hover:not(:disabled) {
  background: linear-gradient(180deg, #c74541, #b93b37);
  transform: none;
}

/* 收发合一面板：左主区 + 右拓展命令栏 */
.work-panel {
  flex: 1;
  min-height: 0;
  display: flex;
  gap: 8px;
  background: rgba(243, 244, 246, 0.7);
  border: 1px solid rgba(23, 26, 33, 0.07);
  border-radius: 8px;
  padding: 8px;
}

.work-main {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  /* 行距不统一：接收区↔工具带用工具带 margin-top 控制，
     工具带↔发送框只留工具带自身 padding-bottom（与虚线到按钮上边距等高） */
  gap: 0;
}

/* 工具带：自动滚动/自动换行/自动发送/HEX/导出/清空/拓展命令开关
   （position:relative 让顶部拖拽热区可以绝对定位在虚线上） */
.panel-toolbar {
  position: relative;
  display: flex;
  align-items: center;
  gap: 4px;
  flex-wrap: wrap;
  /* 紧贴接收框下边框：只保留虚线分隔，不再额外留上边距 */
  padding: 2px 2px 3px;
  margin-top: 0;
  border-top: 1px dashed rgba(23, 26, 33, 0.12);
  flex-shrink: 0;
}

/* 工具带按钮紧凑化：只作用于本行，不影响全局其他按钮 */
.panel-toolbar > button {
  padding: 2px 6px;
  font-size: 12px;
  border-radius: 5px;
}

/* 工具带矩形开关：几何尺寸（内边距/字号/圆角）由 .panel-toolbar > button 统一控制，
   此处只管灰/蓝两态配色 */
.tb-toggle {
  background: rgba(23, 26, 33, 0.05);
  color: #6b7280;
  box-shadow: inset 0 0 0 1px rgba(23, 26, 33, 0.1);
}

.tb-toggle.on {
  background: rgba(59, 111, 212, 0.12);
  color: #3563c2;
  box-shadow: inset 0 0 0 1px rgba(59, 111, 212, 0.3);
}

.toolbar-item {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 13px;
  color: #3b414b;
  white-space: nowrap;
}

/* 发送栏：输入框 + 发送按钮 + 拓展命令栏（与发送框等高） */
.send-row {
  display: flex;
  align-items: flex-end;
  min-height: 72px;
  gap: 10px;
  flex-shrink: 0;
}

.send-input {
  flex: 1;
  /* 允许在窄窗口下收缩；高度拉伸填满整行，底边与发送按钮对齐 */
  min-width: 0;
  align-self: stretch;
  resize: none;
  line-height: 1.5;
}

/* 自动发送间隔：与紧凑按钮同高，窄窗口下可收缩（最低 60px）让位发送按钮 */
.panel-toolbar .auto-interval {
  width: 72px;
  padding: 4px 8px;
  font-size: 12px;
  border-radius: 5px;
  min-width: 60px;
  flex-shrink: 1;
}

/* 工具带顶部拖拽热区：透明覆盖在虚线上，按住上下拖调整发送框高度。
   8px 布局像素：zoom 0.85（最小窗口）下视觉 6.8px 仍可点中；原 4px 缩到 3.4px 几乎点不到。
   上方 6px 落在接收框底部内边距里（8px），不压按钮（按钮顶距虚线 ≥2px）。 */
.toolbar-drag {
  position: absolute;
  top: -6px;
  left: 0;
  right: 0;
  height: 8px;
  cursor: ns-resize;
  z-index: 3;
}

.toolbar-end {
  margin-left: auto;
}

.send-btn {
  padding: 10px 26px;
  flex-shrink: 0;
}

/* 拓展命令纵栏：命令按钮纵向排列，点击即发送 */
.panel-divider {
  align-self: stretch;
  width: 0;
  border-left: 1px dashed rgba(23, 26, 33, 0.18);
  margin: 0 9px;
  cursor: col-resize;
}

.theme-dark .panel-divider {
  border-left-color: rgba(255, 255, 255, 0.16);
}

.cmd-strip {

  /* 与左侧发送消息框保持等高（随拖拽手柄同步变化） */
  align-self: stretch;
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
  gap: 10px;
  background: rgba(23, 26, 33, 0.03);
  border: 1px dashed rgba(23, 26, 33, 0.12);
  border-radius: 8px;
  padding: 10px;
}

.cmd-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}

.cmd-title {
  font-size: 12px;
  color: #8a9099;
}

.cmd-list {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 6px;
  scrollbar-width: thin;
  scrollbar-color: rgba(128, 132, 140, 0.45) transparent;
}

.cmd-list::-webkit-scrollbar {
  width: 6px;
}

.cmd-list::-webkit-scrollbar-thumb {
  background: rgba(128, 132, 140, 0.45);
  border-radius: 3px;
}

.cmd-btn {
  padding: 7px 8px;
  font-size: 12px;
  background: rgba(59, 111, 212, 0.08);
  color: #3563c2;
  box-shadow: inset 0 0 0 1px rgba(59, 111, 212, 0.2);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.cmd-btn:hover:not(:disabled) {
  background: rgba(59, 111, 212, 0.16);
}

.cmd-edit {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding-bottom: 6px;
  border-bottom: 1px dashed rgba(23, 26, 33, 0.1);
}

.cmd-edit input {
  padding: 4px 6px;
  font-size: 12px;
}

.cmd-del {
  align-self: flex-start;
  padding: 2px 8px;
  font-size: 12px;
  color: #c74541;
  background: transparent;
  box-shadow: none;
}

.cmd-add {
  padding: 6px 0;
  font-size: 14px;
  background: rgba(23, 26, 33, 0.05);
  color: #6b7280;
  box-shadow: inset 0 0 0 1px rgba(23, 26, 33, 0.1);
}

/* 深色主题 */
.theme-dark .toolbar-item {
  color: #9da0a8;
}

.theme-dark .work-panel {
  background: rgba(255, 255, 255, 0.04);
  border-color: rgba(255, 255, 255, 0.09);
}

.theme-dark .tb-toggle {
  background: rgba(255, 255, 255, 0.06);
  color: #b3b7be;
  box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.1);
}

.theme-dark .tb-toggle.on {
  background: rgba(87, 157, 245, 0.16);
  color: #8fbdf7;
  box-shadow: inset 0 0 0 1px rgba(87, 157, 245, 0.4);
}

.theme-dark .cmd-strip {
  background: rgba(255, 255, 255, 0.04);
  border-color: rgba(255, 255, 255, 0.1);
}

.theme-dark .cmd-title {
  color: #7c828c;
}

.theme-dark .cmd-btn {
  background: rgba(87, 157, 245, 0.12);
  color: #8fbdf7;
  box-shadow: inset 0 0 0 1px rgba(87, 157, 245, 0.25);
}

.theme-dark .cmd-btn:hover:not(:disabled) {
  background: rgba(87, 157, 245, 0.22);
}

.theme-dark .cmd-add {
  background: rgba(255, 255, 255, 0.06);
  color: #b3b7be;
  box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.1);
}
</style>

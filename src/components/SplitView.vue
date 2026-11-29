<script setup lang="ts">
import MessageFlow from './MessageFlow.vue';
import {
  clearSessionReceive,
  closeConnection,
  cycleNewline,
  exportSessionLog,
  filterHexInput,
  loopSessionId,
  loopTargetName,
  newlineLabel,
  openConnection,
  requestLoopFor,
  sendData,
  sendSettings,
  showMessageMeta,
  sidebarCollapsed,
  splitSessions,
  toggleSendHex,
} from '../stores/appStore';

// 分屏视图：勾选的多个连接并排显示，各自独立的接收流、紧凑工具带与发送框。
// 工具带与单屏同序（自动滚动 / 自动换行 / 自动发送+间隔 / 标签 / TX HEX / RX HEX / 导出 / 清空），
// 仅少"拓展命令"开关（拓展命令只在单屏生效）；RX/TX 过滤只在侧栏收起时出现在这里。
// HEX 切换与输入过滤复用 appStore 共享实现（与单屏行为一致）。

// 面板标题右侧状态点即连接开关（与连接列表状态灯同款交互）
const toggleConnection = (session: import('../types').ConnectionSession) => {
  if (session.status === 'connected') closeConnection(session);
  else openConnection(session);
};

// 本面板的自动发送状态：只有 store 锁定的目标就是本会话时才亮起。
// 自动发送是全局单例（后端只有一条定时线程），因此各面板互斥：开启本面板会接管目标。
const isLooping = (session: import('../types').ConnectionSession) =>
  loopSessionId.value === session.id && sendSettings.value.loopSend;
</script>

<template>
  <section class="content-card split-view">
    <div v-if="splitSessions.length === 0" class="empty-box large">请在左侧连接列表勾选要分屏显示的会话。</div>

    <div v-else class="split-grid" :class="`count-${Math.min(splitSessions.length, 4)}`">
      <article v-for="session in splitSessions" :key="session.id" class="split-card">
        <div class="panel-title">
          <div>
            <h3>{{ session.name }}</h3>
            <p>{{ session.status === 'connected' ? '已连接' : '未连接' }}</p>
          </div>
          <!-- 状态点即连接开关：绿=已连接（点击关闭），红=未连接（点击打开），与连接列表同款 -->
          <button
            class="status-dot"
            :class="session.status"
            :title="session.status === 'connected' ? '点击关闭连接' : '点击打开连接'"
            @click="toggleConnection(session)"
          ></button>
        </div>
        <MessageFlow
          :session-id="session.id"
          :messages="session.messages"
          :auto-scroll="session.autoScroll ?? false"
          @follow="session.autoScroll = true"
        />
        <!-- 紧凑工具带：顺序与单屏一致（自动滚动 / 自动换行 / 自动发送+间隔 / 标签 / TX HEX / RX HEX / 导出 / 清空；无拓展命令） -->
        <div class="split-toolbar">
          <button
            class="mini-toggle"
            :class="{ on: session.autoScroll ?? false }"
            title="新消息到达时自动滚动到底部（本面板独立控制）"
            @click="session.autoScroll = !(session.autoScroll ?? false)"
          >
            自动滚动
          </button>
          <button
            class="mini-toggle newline-cycle"
            :class="{ on: sendSettings.newline !== 'none' }"
            title="点击循环切换发送时附加的换行符"
            @click="cycleNewline()"
          >
            自动换行: {{ newlineLabel }}
          </button>
          <!-- 自动发送开关：每面板独立锁定本会话（requestLoopFor），不再直接改全局 loopSend；开启后旁边显示间隔输入 -->
          <button
            class="mini-toggle"
            :class="{ on: isLooping(session) }"
            :disabled="session.status !== 'connected'"
            :title="
              isLooping(session)
                ? `自动发送中（发往 ${loopTargetName || session.name}），点击停止`
                : '按设定的间隔自动发送本面板发送框中的内容（锁定本会话）'
            "
            @click="requestLoopFor(session)"
          >
            自动发送
          </button>
          <input
            v-if="isLooping(session)"
            class="split-interval"
            :value="sendSettings.loopInterval"
            type="number"
            min="10"
            max="600000"
            title="自动发送间隔（毫秒），手动键入修改"
            @blur="(e) => (sendSettings.loopInterval = Math.min(600000, Math.max(10, Number((e.target as HTMLInputElement).value) || 1000)))"
            @keyup.enter="(e) => (e.target as HTMLInputElement).blur()"
          />
          <button
            class="mini-toggle"
            :class="{ on: showMessageMeta }"
            title="显示/隐藏时间戳与 RX/TX 前缀（纯显示层，不影响接收和方向过滤）"
            @click="showMessageMeta = !showMessageMeta"
          >
            标签
          </button>
          <template v-if="sidebarCollapsed">
            <button
              class="mini-toggle"
              :class="{ on: session.filterRx ?? true }"
              title="显示 RX 行（关闭=接收照常但不显示）"
              @click="session.filterRx = !(session.filterRx ?? true)"
            >
              RX
            </button>
            <button
              class="mini-toggle"
              :class="{ on: session.filterTx ?? true }"
              title="显示 TX 行（关闭=发送照常但不显示）"
              @click="session.filterTx = !(session.filterTx ?? true)"
            >
              TX
            </button>
          </template>
          <button
            class="mini-toggle"
            :class="{ on: session.sendHexMode ?? false }"
            title="发送框十六进制模式：输入按 HEX 解析以原始字节发送"
            @click="toggleSendHex(session)"
          >
            TX HEX
          </button>
          <button
            class="mini-toggle"
            :class="{ on: session.hexMode ?? false }"
            title="消息显示 HEX（只影响新收到的数据；关闭=按字符串显示）"
            @click="session.hexMode = !(session.hexMode ?? false)"
          >
            RX HEX
          </button>
          <button class="mini-toggle ghost-btn" title="导出当前消息框内容为日志文件" @click="exportSessionLog(session)">导出</button>
          <button class="mini-toggle ghost-btn" title="清空本面板消息" @click="clearSessionReceive(session)">清空</button>
        </div>
        <div class="split-send">
          <input
            v-model="session.sendText"
            :placeholder="session.sendHexMode ? '十六进制（如 41 42 43）' : '发送数据'"
            @input="filterHexInput(session, $event)"
            @keyup.enter="sendData(session)"
          />
          <button class="primary-btn" :disabled="session.status !== 'connected'" @click="sendData(session)">发送</button>
        </div>
      </article>
    </div>
  </section>
</template>

<style scoped>
.split-view {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.split-grid {
  flex: 1;
  min-height: 0;
  display: grid;
  gap: 12px;
  overflow: auto;
  /* 分屏网格滚动条隐藏，卡片内容各自滚动 */
  scrollbar-width: none;
}

.split-grid::-webkit-scrollbar {
  display: none;
}

.split-grid.count-1 {
  grid-template-columns: 1fr;
}

.split-grid.count-2,
.split-grid.count-3,
.split-grid.count-4 {
  grid-template-columns: repeat(2, minmax(280px, 1fr));
  /* 行高按可视区均分（下限 280px）：卡片高度固定，各自的消息区独立滚动 */
  grid-auto-rows: minmax(280px, 1fr);
}

/* 窄窗口降级为纵向堆叠，卡片占满整行，网格自身纵向滚动。
   断点按**布局 px** 判定（zoom 后的坐标）：窗口 1100 宽时 zoom≈0.86、布局宽 1280，两列各 600px 其实并不窄；
   真正需要堆叠的是布局宽 < 900（两列各 < 420px 放不下工具带）的情况。 */
@media (max-width: 900px) {
  .split-grid.count-2,
  .split-grid.count-3,
  .split-grid.count-4 {
    grid-template-columns: minmax(0, 1fr);
    grid-auto-rows: minmax(280px, 1fr);
  }
}

.split-card {
  min-height: 240px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  background: rgba(243, 244, 246, 0.7);
  border: 1px solid rgba(23, 26, 33, 0.07);
  border-radius: 8px;
  padding: 12px;
}

.panel-title {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.panel-title h3 {
  margin: 0;
  font-size: 14px;
}

.panel-title p {
  margin: 3px 0 0;
  font-size: 13px;
  color: #6b7280;
}

/* 状态点即连接开关：与连接列表状态灯同款（12px、hover 放大、红/绿发光） */
.status-dot {
  width: 12px;
  height: 12px;
  border-radius: 999px;
  flex-shrink: 0;
  padding: 0;
  cursor: pointer;
  transition: transform 0.15s ease, box-shadow 0.15s ease;
}

.status-dot:hover {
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

/* 紧凑工具带：与单屏同序的精简版（自动滚动/自动换行/自动发送/HEX/导出/清空） */
.split-toolbar {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 4px 6px;
}

/* 自动发送间隔输入：随开启内联出现，手动键入（隐藏原生步进按钮），窄宽度不挤压按钮 */
.split-interval {
  width: 64px;
  padding: 3px 6px;
  font-size: 11px;
  text-align: center;
}

.split-toolbar .mini-toggle {
  padding: 3px 8px;
  font-size: 11px;
  border-radius: 999px;
  background: rgba(23, 26, 33, 0.05);
  color: #8a9099;
  box-shadow: inset 0 0 0 1px rgba(23, 26, 33, 0.1);
}

.split-toolbar .mini-toggle.on {
  background: rgba(59, 111, 212, 0.12);
  color: #3563c2;
  box-shadow: inset 0 0 0 1px rgba(59, 111, 212, 0.3);
}

/* 导出/清空：与单屏一致的常亮蓝（不随开关变灰），同款迷你胶囊尺寸 */
.split-toolbar .ghost-btn {
  padding: 3px 8px;
  font-size: 11px;
  border-radius: 999px;
  background: rgba(59, 111, 212, 0.08);
  color: #3563c2;
  box-shadow: inset 0 0 0 1px rgba(59, 111, 212, 0.14);
}

.split-send {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
}

/* 窄卡片里输入框可收缩，发送按钮不换行，避免横向溢出 */
.split-send input {
  flex: 1;
  min-width: 0;
}

/* 深色主题 */
.theme-dark .split-card {
  background: rgba(255, 255, 255, 0.04);
  border-color: rgba(255, 255, 255, 0.09);
}

.theme-dark .panel-title p {
  color: #9da0a8;
}

.theme-dark .split-toolbar .mini-toggle {
  background: rgba(255, 255, 255, 0.06);
  color: #9da0a8;
  box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.1);
}

.theme-dark .split-toolbar .mini-toggle.on {
  background: rgba(87, 157, 245, 0.16);
  color: #8fbdf7;
  box-shadow: inset 0 0 0 1px rgba(87, 157, 245, 0.4);
}

.theme-dark .split-toolbar .ghost-btn {
  background: rgba(87, 157, 245, 0.12);
  color: #8fbdf7;
  box-shadow: inset 0 0 0 1px rgba(87, 157, 245, 0.18);
}
</style>
